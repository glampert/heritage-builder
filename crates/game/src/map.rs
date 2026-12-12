// Maps as data files (docs/plans/missions-1-5.md, §1): `assets/maps/<id>.json`, the campaign
// missions' maps and the developer's test maps (the old code presets). A map file holds what a map
// is, not a game: its terrain, heights, objects, the stock its stores start with, the residents its
// houses start with, its settlers' spawn points and the cheats a test map turns on. It's built into
// a fresh session (`build_tile_map`), never loaded as a save, so a save-version bump never touches
// it, and it names every tile and good by name, so neither a tile set's order nor a tile's
// variations' order matter to it.
//
// Compact first: the names sit once each in palettes, and the per-cell grids refer to them by
// index, written as run-length pairs of LEB128 varints in base64 (URL alphabet, no padding). An
// index takes a byte or two where a 32-bit name hash would take four or more, so names aren't
// hashed. A grid's value 0 is "nothing" (no tile, the first variation, flat ground).

use std::collections::BTreeMap;

use common::{Size, coords::Cell};
use engine::{
    file_sys::{self, CollectFlags, paths},
    log,
};
use serde::{Deserialize, Serialize};

use crate::{
    cheats::{self, CheatsLookup},
    config::GameConfigs,
    sim::{Simulation, commands::ImmediateModeSimCmds, resources::ResourceKind},
    tile::{
        TileFlags,
        TileKind,
        TileMap,
        TileMapLayerKind,
        sets::{TileDef, TileSets},
    },
    world::{
        World,
        object::{Spawner, SpawnerResult},
    },
};

// The format's version: a file of another is refused.
pub const MAP_FILE_VERSION: u32 = 1;

// Where map files live, under the assets directory. A map's id is its path below it, without the
// extension: "debug/ring_road", "dragon_legacy/river_gift".
pub const MAPS_DIR: &str = "maps";

// The objects a map file records: every object tile with a footprint of its own, not walkers
// (they come and go) nor a building's blockers (they follow from its footprint).
const MAP_OBJECT_KINDS: TileKind = TileKind::from_bits_retain(
    TileKind::Building.bits()
        | TileKind::Rocks.bits()
        | TileKind::Vegetation.bits()
        | TileKind::Field.bits()
        | TileKind::Wall.bits(),
);

// ----------------------------------------------
// MapFile
// ----------------------------------------------

#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapFile {
    pub version: u32,
    pub size: [i32; 2],
    // What the developer's list shows; a Menu key for a map the player picks (Custom Game).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    // The cheats a test map turns on as it's built, by name (cheats.set's names).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cheats: Vec<String>,

    // Palettes: the tiles and variation names the grids use, each once.
    pub terrain_tiles: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub object_tiles: Vec<String>,
    // A variation's name, or `#N` for an unnamed one by its index.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variations: Vec<String>,

    // Grids, one value a cell in row order (x + y * width), as `encode_grid` writes them:
    // a terrain_tiles index + 1 (0: no tile, the map's margins outside its playable area);
    pub terrain: String,
    // a variations index + 1 for a terrain tile not at its first variation;
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub terrain_variations: String,
    // an object_tiles index + 1 at an object's base cell;
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub objects: String,
    // a variations index + 1 for an object not at its first variation;
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub object_variations: String,
    // each cell's height, its tile::elevation byte. Empty: flat.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub heights: String,

    // Cells whose terrain is the settlers' way in (TileFlags::SettlersSpawnPoint).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spawn_points: Vec<[i32; 2]>,
    // What the stores at these cells start with, goods by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stock: Vec<MapStock>,
    // Houses that start lived in: [x, y, residents].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub residents: Vec<[i32; 3]>,
}

#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapStock {
    pub cell: [i32; 2],
    pub goods: BTreeMap<String, u32>,
}

impl MapFile {
    #[inline]
    pub fn size(&self) -> Size {
        Size::new(self.size[0], self.size[1])
    }

    // The grids decoded and the names looked up: what `build_tile_map` places, or what's wrong.
    pub fn resolve(&self) -> Result<ResolvedMap, String> {
        if self.version != MAP_FILE_VERSION {
            return Err(format!("its format is version {}, not {MAP_FILE_VERSION}", self.version));
        }
        let size = self.size();
        if !size.is_valid() || size.width > 1024 || size.height > 1024 {
            return Err(format!("its size {}x{} isn't a map's", size.width, size.height));
        }
        let cells = (size.width * size.height) as usize;

        let terrain_defs = self
            .terrain_tiles
            .iter()
            .map(|name| find_tile_def(TileMapLayerKind::Terrain, name))
            .collect::<Result<Vec<_>, _>>()?;
        let object_defs = self
            .object_tiles
            .iter()
            .map(|name| find_tile_def(TileMapLayerKind::Objects, name))
            .collect::<Result<Vec<_>, _>>()?;

        let grid = |name: &str, text: &str| decode_grid(text, cells).map_err(|err| format!("its {name} grid: {err}"));
        let terrain = grid("terrain", &self.terrain)?;
        let terrain_variations = grid("terrain variations", &self.terrain_variations)?;
        let objects = grid("objects", &self.objects)?;
        let object_variations = grid("object variations", &self.object_variations)?;
        let heights = grid("heights", &self.heights)?;

        let palette_entry = |what: &str, value: u32, len: usize| -> Result<Option<usize>, String> {
            match value {
                0 => Ok(None),
                v if (v as usize) <= len => Ok(Some(v as usize - 1)),
                v => Err(format!("its {what} grid names entry {v} of {len}")),
            }
        };

        let mut resolved = ResolvedMap { size, terrain: Vec::new(), objects: Vec::new(), heights: Vec::new() };
        for index in 0..cells {
            let cell = Cell::new(index as i32 % size.width, index as i32 / size.width);
            if let Some(entry) = palette_entry("terrain", terrain[index], terrain_defs.len())? {
                let tile_def = terrain_defs[entry];
                let variation = self.variation_of(tile_def, terrain_variations[index])?;
                resolved.terrain.push(PlacedTile { cell, tile_def, variation });
            }
            if let Some(entry) = palette_entry("objects", objects[index], object_defs.len())? {
                let tile_def = object_defs[entry];
                let variation = self.variation_of(tile_def, object_variations[index])?;
                resolved.objects.push(PlacedTile { cell, tile_def, variation });
            }
            if heights[index] != 0 {
                let byte = u8::try_from(heights[index]).map_err(|_| format!("a height of {} at {cell}", heights[index]))?;
                resolved.heights.push((cell, byte));
            }
        }
        Ok(resolved)
    }

    // The variation index a grid value names for `tile_def`.
    fn variation_of(&self, tile_def: &TileDef, value: u32) -> Result<usize, String> {
        if value == 0 {
            return Ok(0);
        }
        let name = self
            .variations
            .get(value as usize - 1)
            .ok_or_else(|| format!("a variations grid names entry {value} of {}", self.variations.len()))?;
        let index = match name.strip_prefix('#') {
            Some(index) => index.parse::<usize>().ok().filter(|index| *index < tile_def.variations.len()),
            None => tile_def.find_variation(name),
        };
        index.ok_or_else(|| format!("'{}' has no variation '{name}'", tile_def.name))
    }

    // The file of the map `map_id` names: assets/maps/debug/ring_road.json for "debug/ring_road".
    pub fn file_path(map_id: &str) -> String {
        format!("{}/{MAPS_DIR}/{map_id}.json", paths::assets_path())
    }
}

// A map file's contents, its names looked up.
pub struct ResolvedMap {
    pub size: Size,
    pub terrain: Vec<PlacedTile>,
    pub objects: Vec<PlacedTile>,
    pub heights: Vec<(Cell, u8)>,
}

#[derive(Copy, Clone)]
pub struct PlacedTile {
    pub cell: Cell,
    pub tile_def: &'static TileDef,
    pub variation: usize,
}

// The tile def named `name` in a layer, whatever its category.
fn find_tile_def(layer: TileMapLayerKind, name: &str) -> Result<&'static TileDef, String> {
    TileSets::get()
        .find_tile_def_in_layer(layer, name)
        .ok_or_else(|| format!("it names the {layer} tile '{name}', which the tile sets don't have"))
}

// ----------------------------------------------
// Loading and listing
// ----------------------------------------------

// Reads assets/maps/<map_id>.json; the error says what went wrong.
pub fn load(map_id: &str) -> Result<MapFile, String> {
    if map_id.is_empty() || map_id.contains("..") || map_id.starts_with('/') {
        return Err(format!("'{map_id}' isn't a map's id"));
    }
    let text = read_text(map_id)?;
    serde_json::from_str(&text).map_err(|err| format!("the map '{map_id}' isn't a map file: {err}"))
}

// A map file's text. The desktop reads it afresh each time, so an exported map copied over it
// shows without a restart.
#[cfg(not(feature = "web"))]
fn read_text(map_id: &str) -> Result<String, String> {
    file_sys::load_string(MapFile::file_path(map_id)).map_err(|err| format!("the map '{map_id}' can't be read: {err}"))
}

// The web build hands out an asset once, and a map is read more than once (a load checks it
// before building it; Custom Game and the bootstrap check read it too), so its text is kept.
#[cfg(feature = "web")]
fn read_text(map_id: &str) -> Result<String, String> {
    static TEXTS: common::mem::SingleThreadStatic<BTreeMap<String, String>> =
        common::mem::SingleThreadStatic::new(BTreeMap::new());
    let texts = TEXTS.as_mut();
    if let Some(text) = texts.get(map_id) {
        return Ok(text.clone());
    }
    let text = file_sys::load_string(MapFile::file_path(map_id))
        .map_err(|err| format!("the map '{map_id}' can't be read: {err}"))?;
    texts.insert(map_id.to_string(), text.clone());
    Ok(text)
}

// Every map's id under assets/maps, sorted: the files there and in its folders, one level down.
pub fn list() -> Vec<String> {
    let dir = format!("{}/{MAPS_DIR}", paths::assets_path());
    let mut ids = Vec::new();
    let mut add_files = |dir: &str, prefix: &str| {
        for file in file_sys::collect_files(dir, CollectFlags::FilenamesOnly, Some("json")).unwrap_or_default() {
            if let Some(stem) = file.file_stem().and_then(|stem| stem.to_str()) {
                ids.push(format!("{prefix}{stem}"));
            }
        }
    };
    add_files(&dir, "");
    for sub_dir in file_sys::collect_sub_dirs(&dir, CollectFlags::FilenamesOnly).unwrap_or_default() {
        if let Some(name) = sub_dir.file_name().and_then(|name| name.to_str()) {
            add_files(&format!("{dir}/{name}"), &format!("{name}/"));
        }
    }
    ids.sort();
    ids.dedup();
    ids
}

// ----------------------------------------------
// Building a map
// ----------------------------------------------

// Builds the tile map of `map`, spawning its objects into `world`, finished and free, as the old
// presets did, and turns its cheats on. Nothing comes from the RNG, so a map builds the same way
// every time. Pieces that fail to place are logged and left out.
pub fn build_tile_map(world: &mut World, map: &MapFile) -> Result<TileMap, String> {
    let resolved = map.resolve()?;
    let size = resolved.size;

    for cheat in &map.cheats {
        if cheats::get_mut().try_set_by_name(cheat, true).is_err() {
            log::error!(log::channel!("session"), "Map: there's no cheat named '{cheat}'.");
        }
    }

    let configs = GameConfigs::get();
    let mut tile_map = TileMap::new(size, None);

    // A simulation of its own, for a context to place through; the session makes its own after.
    let mut sim = Simulation::new(size, configs);
    {
        let context = sim.new_sim_context(0.0, &mut tile_map, world);
        let mut spawner = Spawner::new(&context);
        spawner.set_subtract_tile_cost(false);

        for placed in &resolved.terrain {
            match spawner.try_spawn_tile_with_def(placed.cell, placed.tile_def) {
                SpawnerResult::Tile(tile) => tile.set_variation_index(placed.variation),
                SpawnerResult::Err(err) => log_failed("terrain", placed, &err.message),
                _ => {}
            }
        }
    }

    // Heights before the objects, which must stand on even ground.
    for &(cell, byte) in &resolved.heights {
        tile_map.set_elevation_byte(cell, byte);
    }

    {
        let context = sim.new_sim_context(0.0, &mut tile_map, world);
        let mut spawner = Spawner::new(&context);
        spawner.set_subtract_tile_cost(false);

        // What isn't a building first: a gatehouse or a tower stands on a wall, a sluice gate by a dyke.
        let (buildings, others): (Vec<&PlacedTile>, Vec<&PlacedTile>) =
            resolved.objects.iter().partition(|placed| placed.tile_def.is(TileKind::Building));
        for placed in others.iter().chain(buildings.iter()) {
            let is_building = placed.tile_def.is(TileKind::Building);
            spawner.set_variation(is_building.then_some(placed.variation));
            let result = spawner.try_spawn_tile_with_def(placed.cell, placed.tile_def);
            if let SpawnerResult::Err(err) = &result {
                log_failed("object", placed, &err.message);
                continue;
            }
            drop(result);
            if !is_building
                && placed.variation != 0
                && let Some(tile) = context.tile_map_mut().try_tile_from_layer_mut(placed.cell, TileMapLayerKind::Objects)
            {
                tile.set_variation_index(placed.variation);
            }
        }
        spawner.set_variation(None);

        // Houses that start lived in.
        for &[x, y, count] in &map.residents {
            let cell = Cell::new(x, y);
            let handle = context.world().find_building_for_cell(cell, context.tile_map()).map(|b| b.kind_and_id());
            let Some(handle) = handle else {
                log::error!(log::channel!("session"), "Map: no house at {cell} for its residents.");
                continue;
            };
            if let Some(building) = context.find_building_mut(handle.kind, handle.id) {
                let mut cmds = ImmediateModeSimCmds::new(&context);
                building.add_population(&mut cmds, &context, count.max(0) as u32);
            }
        }
    }

    // What the stores start with.
    for stock in &map.stock {
        let cell = Cell::new(stock.cell[0], stock.cell[1]);
        let Some(building) = world.find_building_for_cell_mut(cell, &tile_map) else {
            log::error!(log::channel!("session"), "Map: no store at {cell} for its stock.");
            continue;
        };
        if !building.is(crate::building::BuildingKind::storage()) {
            log::error!(log::channel!("session"), "Map: the building at {cell} isn't a store, for its stock.");
            continue;
        }
        // Straight into its slots: a store takes deliveries only once it's staffed.
        let slots = &mut building.as_storage_mut().storage_slots;
        for (name, count) in &stock.goods {
            match ResourceKind::from_name(name) {
                Some(kind) if kind.is_single_resource() => {
                    let received = slots.receive_resources(kind, *count);
                    if received < *count {
                        log::error!(
                            log::channel!("session"),
                            "Map: the store at {cell} takes {received} {name}, not {count}."
                        );
                    }
                }
                _ => log::error!(log::channel!("session"), "Map: no good named '{name}' (the store at {cell})."),
            }
        }
    }

    for &[x, y] in &map.spawn_points {
        tile_map.set_tile_flags(Cell::new(x, y), TileKind::Terrain, TileFlags::SettlersSpawnPoint, true);
    }

    crate::debug::utils::refresh_cached_tile_visuals(&mut tile_map);
    Ok(tile_map)
}

fn log_failed(what: &str, placed: &PlacedTile, message: &str) {
    log::error!(
        log::channel!("session"),
        "Map: the {what} '{}' at {} can't be placed: {message}",
        placed.tile_def.name,
        placed.cell
    );
}

// ----------------------------------------------
// Exporting a map
// ----------------------------------------------

// The map file of a session's map as it stands: its tiles and heights, its stores' stock, its
// houses' residents and its spawn points. Walkers and the game's state (money, the calendar, the
// buildings' work under way) aren't part of a map.
pub fn export(world: &World, tile_map: &TileMap, name: &str) -> MapFile {
    let size = tile_map.size_in_cells();
    let cells = (size.width * size.height) as usize;

    let mut palettes = Palettes::default();
    let mut terrain = vec![0u32; cells];
    let mut terrain_variations = vec![0u32; cells];
    let mut objects = vec![0u32; cells];
    let mut object_variations = vec![0u32; cells];
    let mut heights = vec![0u32; cells];
    let mut spawn_points = Vec::new();

    let index_of = |cell: Cell| (cell.x + cell.y * size.width) as usize;

    for y in 0..size.height {
        for x in 0..size.width {
            let cell = Cell::new(x, y);
            let index = index_of(cell);
            if let Some(tile) = tile_map.try_tile_from_layer(cell, TileMapLayerKind::Terrain) {
                terrain[index] = Palettes::entry(&mut palettes.terrain, &tile.tile_def().name);
                terrain_variations[index] = palettes.variation(tile.tile_def(), tile.variation_index());
                if tile.has_flags(TileFlags::SettlersSpawnPoint) {
                    spawn_points.push([x, y]);
                }
            }
            heights[index] = tile_map.elevation().byte(cell) as u32;
        }
    }

    // In row order, so the palette's order follows the map, not the tile pool's.
    let mut placed: Vec<(usize, &'static TileDef, usize)> = Vec::new();
    tile_map.for_each_tile(MAP_OBJECT_KINDS, |_, tile| {
        if !tile.is(TileKind::Blocker | TileKind::Unit) {
            placed.push((index_of(tile.base_cell()), tile.tile_def(), tile.variation_index()));
        }
    });
    placed.sort_by_key(|(index, ..)| *index);
    for (index, tile_def, variation) in placed {
        objects[index] = Palettes::entry(&mut palettes.objects, &tile_def.name);
        object_variations[index] = palettes.variation(tile_def, variation);
    }

    let mut stock = Vec::new();
    let mut residents = Vec::new();
    world.for_each_building_of_any_kind(|building| {
        let cell = building.base_cell();
        if building.is(crate::building::BuildingKind::storage()) {
            let goods: BTreeMap<String, u32> = building
                .stock()
                .iter()
                .filter(|item| item.count != 0)
                .map(|item| (item.kind.name().to_string(), item.count))
                .collect();
            if !goods.is_empty() {
                stock.push(MapStock { cell: [cell.x, cell.y], goods });
            }
        }
        if building.population().is_some() && building.population_count() > 0 {
            residents.push([cell.x, cell.y, building.population_count() as i32]);
        }
        true
    });
    stock.sort_by_key(|stock| (stock.cell[1], stock.cell[0]));
    residents.sort_by_key(|[x, y, _]| (*y, *x));

    let all_zero = |grid: &[u32]| grid.iter().all(|value| *value == 0);
    let optional = |grid: &[u32]| if all_zero(grid) { String::new() } else { encode_grid(grid) };

    MapFile {
        version: MAP_FILE_VERSION,
        size: [size.width, size.height],
        name: name.to_string(),
        cheats: Vec::new(),
        terrain_tiles: palettes.terrain,
        object_tiles: palettes.objects,
        variations: palettes.variations,
        terrain: encode_grid(&terrain),
        terrain_variations: optional(&terrain_variations),
        objects: optional(&objects),
        object_variations: optional(&object_variations),
        heights: optional(&heights),
        spawn_points,
        stock,
        residents,
    }
}

#[derive(Default)]
struct Palettes {
    terrain: Vec<String>,
    objects: Vec<String>,
    variations: Vec<String>,
}

impl Palettes {
    // The grid value of `name` in `palette` (its index + 1), adding it if it's new.
    fn entry(palette: &mut Vec<String>, name: &str) -> u32 {
        let index = palette.iter().position(|entry| entry == name).unwrap_or_else(|| {
            palette.push(name.to_string());
            palette.len() - 1
        });
        index as u32 + 1
    }

    // The grid value of a tile's variation: 0 for its first.
    fn variation(&mut self, tile_def: &TileDef, index: usize) -> u32 {
        if index == 0 {
            return 0;
        }
        let name = tile_def.variation_name(index);
        let name = if name.is_empty() { format!("#{index}") } else { name.to_string() };
        Self::entry(&mut self.variations, &name)
    }
}

// Where the developer editor and map.export write a map named `name`: out/maps/<name>.json, from
// the directory the game was started from. It's copied into assets/maps by hand.
pub fn export_path(name: &str) -> String {
    format!("out/{MAPS_DIR}/{name}.json")
}

// Writes a map file to `path` (a path from the directory the game was started from, or absolute),
// as compact JSON with a line per field.
pub fn write(map: &MapFile, path: &str) -> Result<(), String> {
    let text = to_json(map);
    file_sys::create_path(path).map_err(|err| format!("can't make the folder for {path}: {err}"))?;
    file_sys::write_file(path, text.as_bytes()).map_err(|err| format!("can't write {path}: {err}"))
}

// The file's text: one top-level field a line, each value on one line, so a change shows as a
// changed line in a diff.
pub fn to_json(map: &MapFile) -> String {
    // The struct's order, which serde_json's map (sorted by key) doesn't keep.
    const FIELDS: [&str; 15] = [
        "version",
        "size",
        "name",
        "cheats",
        "terrain_tiles",
        "object_tiles",
        "variations",
        "terrain",
        "terrain_variations",
        "objects",
        "object_variations",
        "heights",
        "spawn_points",
        "stock",
        "residents",
    ];
    let value = serde_json::to_value(map).expect("A map file serializes");
    let serde_json::Value::Object(fields) = value else { unreachable!() };
    let lines: Vec<String> =
        FIELDS.iter().filter_map(|key| fields.get(*key).map(|value| format!("  \"{key}\": {value}"))).collect();
    debug_assert_eq!(lines.len(), fields.len(), "every field of MapFile is in FIELDS");
    format!("{{\n{}\n}}\n", lines.join(",\n"))
}

// ----------------------------------------------
// Grids: run-length varints in base64
// ----------------------------------------------

// `values` as runs of [value, count], each a LEB128 varint, in base64 (URL alphabet, no padding).
pub fn encode_grid(values: &[u32]) -> String {
    let mut bytes = Vec::new();
    let mut runs = values.iter().peekable();
    while let Some(&value) = runs.next() {
        let mut count = 1u32;
        while runs.peek() == Some(&&value) {
            runs.next();
            count += 1;
        }
        push_varint(&mut bytes, value);
        push_varint(&mut bytes, count);
    }
    base64_encode(&bytes)
}

// The `cells` values `text` holds; an empty text is a grid of zeros.
pub fn decode_grid(text: &str, cells: usize) -> Result<Vec<u32>, String> {
    if text.is_empty() {
        return Ok(vec![0; cells]);
    }
    let bytes = base64_decode(text)?;
    let mut values = Vec::with_capacity(cells);
    let mut at = 0;
    while at < bytes.len() {
        let value = read_varint(&bytes, &mut at)?;
        let count = read_varint(&bytes, &mut at)? as usize;
        if values.len() + count > cells {
            return Err(format!("it holds more than {cells} cells"));
        }
        values.extend(std::iter::repeat_n(value, count));
    }
    if values.len() != cells {
        return Err(format!("it holds {} cells, not {cells}", values.len()));
    }
    Ok(values)
}

fn push_varint(bytes: &mut Vec<u8>, mut value: u32) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            bytes.push(byte);
            return;
        }
        bytes.push(byte | 0x80);
    }
}

fn read_varint(bytes: &[u8], at: &mut usize) -> Result<u32, String> {
    let mut value = 0u32;
    for shift in (0..35).step_by(7) {
        let byte = *bytes.get(*at).ok_or("it ends inside a number")?;
        *at += 1;
        value |= ((byte & 0x7f) as u32).checked_shl(shift).unwrap_or(0);
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err("a number in it is too long".into())
}

const BASE64_URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn base64_encode(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        let chars = chunk.len() + 1;
        for i in 0..chars {
            text.push(BASE64_URL[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    text
}

fn base64_decode(text: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity(text.len() * 3 / 4);
    let mut bits = 0u32;
    let mut bit_count = 0;
    for c in text.bytes() {
        let value = BASE64_URL.iter().position(|&b| b == c).ok_or_else(|| format!("'{}' isn't base64", c as char))?;
        bits = bits << 6 | value as u32;
        bit_count += 6;
        if bit_count >= 8 {
            bit_count -= 8;
            bytes.push((bits >> bit_count) as u8);
            bits &= (1 << bit_count) - 1;
        }
    }
    Ok(bytes)
}

// ----------------------------------------------
// Tests
// ----------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grids_round_trip() {
        let grids: [Vec<u32>; 4] = [vec![0; 81], (0..300).collect(), vec![5, 5, 5, 0, 0, 1, 70_000, 70_000, 1], vec![]];
        for grid in grids {
            let text = encode_grid(&grid);
            assert!(text.bytes().all(|b| BASE64_URL.contains(&b)), "{text}");
            assert_eq!(decode_grid(&text, grid.len()).unwrap(), grid);
        }
        assert_eq!(decode_grid("", 4).unwrap(), vec![0; 4]);
    }

    #[test]
    fn a_grid_of_one_value_is_short() {
        // [0, 9216]: one run, three bytes, four characters.
        assert_eq!(encode_grid(&vec![0; 96 * 96]).len(), 4);
    }

    #[test]
    fn bad_grids_are_refused() {
        let text = encode_grid(&[1, 2, 3]);
        assert!(decode_grid(&text, 2).is_err());
        assert!(decode_grid(&text, 4).is_err());
        assert!(decode_grid("!!", 1).is_err());
    }

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64_encode(b"fo"), "Zm8");
        assert_eq!(base64_decode("Zm8").unwrap(), b"fo");
        assert_eq!(base64_encode(&[0xfb, 0xff]), "-_8");
    }
}
