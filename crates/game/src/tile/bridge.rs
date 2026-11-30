// Wooden bridges (docs/plans/defence.md, §7 and Phase 6): drawn with the road tool across narrow
// water, a canal, a moat or a river up to MAX_BRIDGE_CELLS wide (decision Q19), from land to land in a
// straight line along a grid axis, as in Pharaoh and Caesar.
//
// A bridge is a terrain tile on the water cells it crosses, with a road's path kind, so walkers,
// caravans and raiders cross it as a road and no ship passes under it (Q13: trade ships keep to
// water). Which water lies under it is its def's: `bridge` over open water, `canal_bridge` over a
// canal, `moat_bridge` over a moat, the same pieces (variations_of); clearing it puts that water back.
// The water under it stays water for the shores beside it (water::is_land), the flood (a river
// bridge is part of its river; sim::floods) and irrigation (a canal under a bridge still carries its
// water: water::is_canal), and the renderer draws the water's own sprite under each piece.
//
// Its variation is its axis and its part in the span (the Blender pipeline's `bridges.py`): `ns_*`
// runs along x (north is +x), `ew_*` along y (east is -y); the part is `middle`, `single` (land at
// both ends), or an end, named by the side its land is on (`ns_north`, `ns_south`, `ew_east`,
// `ew_west`). The axis is read from the variation's name, so the pieces of two bridges side by side
// each keep their own; update_pieces picks the parts again after a change.
//
// Raiders cross bridges and never target or break them (a broken bridge could cut them off from the
// city): they're no building nor wall.

use common::{coords::Cell, hash::StrHashPair};

use super::{
    TileFlags,
    TileKind,
    TileMap,
    TileMapLayerKind,
    sets::{TERRAIN_LAND_CATEGORY, TERRAIN_WATER_CATEGORY, TileDef, TileSets},
    wall,
    water,
};
use crate::pathfind::NodeKind as PathNodeKind;

pub const BRIDGE: StrHashPair = StrHashPair::from_str("bridge");
pub const CANAL_BRIDGE: StrHashPair = StrHashPair::from_str("canal_bridge");
pub const MOAT_BRIDGE: StrHashPair = StrHashPair::from_str("moat_bridge");

// The widest water a bridge spans, in cells (decision Q19).
pub const MAX_BRIDGE_CELLS: usize = 4;

// ----------------------------------------------
// The water under a bridge
// ----------------------------------------------

// What a bridge crosses, by its def.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Under {
    River, // Open water: a river, a lake, the sea.
    Canal,
    Moat,
}

impl Under {
    // The bridge def over this water.
    pub fn bridge_name(self) -> StrHashPair {
        match self {
            Under::River => BRIDGE,
            Under::Canal => CANAL_BRIDGE,
            Under::Moat => MOAT_BRIDGE,
        }
    }

    // The water's own def, which clearing the bridge puts back.
    pub fn water_name(self) -> StrHashPair {
        match self {
            Under::River => water::WATER,
            Under::Canal => water::CANAL,
            Under::Moat => water::MOAT,
        }
    }

    pub fn bridge_def(self) -> &'static TileDef {
        TileSets::get()
            .find_tile_def_by_hash(TileMapLayerKind::Terrain, TERRAIN_LAND_CATEGORY.hash, self.bridge_name().hash)
            .unwrap_or_else(|| panic!("Failed to find the '{}' tile!", self.bridge_name().string))
    }

    pub fn water_def(self) -> &'static TileDef {
        TileSets::get()
            .find_tile_def_by_hash(TileMapLayerKind::Terrain, TERRAIN_WATER_CATEGORY.hash, self.water_name().hash)
            .unwrap_or_else(|| panic!("Failed to find the '{}' tile!", self.water_name().string))
    }

    // The water a terrain def is, if a bridge can cross it.
    pub fn of_water(tile_def: &TileDef) -> Option<Under> {
        if !tile_def.is(TileKind::Terrain) || !tile_def.path_kind.is_water() {
            None
        } else if water::is_moat_def(tile_def) {
            Some(Under::Moat)
        } else if water::is_canal_def(tile_def) {
            Some(Under::Canal)
        } else {
            Some(Under::River)
        }
    }

    // The water under a bridge def, None for any other def.
    pub fn of_bridge(tile_def: &TileDef) -> Option<Under> {
        if !tile_def.is(TileKind::Terrain) {
            return None;
        }
        [Under::River, Under::Canal, Under::Moat].into_iter().find(|under| under.bridge_name().hash == tile_def.hash)
    }
}

#[inline]
pub fn is_bridge_def(tile_def: &TileDef) -> bool {
    Under::of_bridge(tile_def).is_some()
}

// The bridges over a canal or a moat: the bridge's own, placed where it crosses one, never picked
// from a palette.
#[inline]
pub fn is_variant_def(tile_def: &TileDef) -> bool {
    matches!(Under::of_bridge(tile_def), Some(Under::Canal | Under::Moat))
}

// Whether the terrain at `cell` is a bridge.
#[inline]
pub fn is_bridge(tile_map: &TileMap, cell: Cell) -> bool {
    under_at(tile_map, cell).is_some()
}

// The water under the bridge at `cell`, None where there's no bridge.
#[inline]
pub fn under_at(tile_map: &TileMap, cell: Cell) -> Option<Under> {
    tile_map.try_tile_from_layer(cell, TileMapLayerKind::Terrain).and_then(|tile| Under::of_bridge(tile.tile_def()))
}

// ----------------------------------------------
// Pieces
// ----------------------------------------------

// Which way a bridge runs.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Axis {
    NorthSouth, // Along x: north is +x.
    EastWest,   // Along y: east is -y.
}

impl Axis {
    // One step along the axis, towards the north or the east.
    #[inline]
    pub const fn step(self) -> (i32, i32) {
        match self {
            Axis::NorthSouth => (1, 0),
            Axis::EastWest => (0, -1),
        }
    }

    #[inline]
    pub const fn name(self) -> &'static str {
        match self {
            Axis::NorthSouth => "ns",
            Axis::EastWest => "ew",
        }
    }

    #[inline]
    pub const fn across(self) -> Axis {
        match self {
            Axis::NorthSouth => Axis::EastWest,
            Axis::EastWest => Axis::NorthSouth,
        }
    }

    // The cell `n` steps along the axis from `cell` (towards the north or east for a positive n).
    #[inline]
    pub fn offset(self, cell: Cell, n: i32) -> Cell {
        let (dx, dy) = self.step();
        Cell::new(cell.x + dx * n, cell.y + dy * n)
    }
}

// The name of a piece's variation: its axis, and where it stands in its span (more bridge ahead, to
// the north or east, and behind).
pub fn piece_name(axis: Axis, more_ahead: bool, more_behind: bool) -> &'static str {
    match (axis, more_ahead, more_behind) {
        (Axis::NorthSouth, true, true) => "ns_middle",
        (Axis::NorthSouth, true, false) => "ns_south", // Its land behind it, to the south.
        (Axis::NorthSouth, false, true) => "ns_north",
        (Axis::NorthSouth, false, false) => "ns_single",
        (Axis::EastWest, true, true) => "ew_middle",
        (Axis::EastWest, true, false) => "ew_west",
        (Axis::EastWest, false, true) => "ew_east",
        (Axis::EastWest, false, false) => "ew_single",
    }
}

// The axis of the bridge piece at `cell`, from its variation's name.
pub fn axis_at(tile_map: &TileMap, cell: Cell) -> Option<Axis> {
    let tile = tile_map.try_tile_from_layer(cell, TileMapLayerKind::Terrain)?;
    if !is_bridge_def(tile.tile_def()) {
        return None;
    }
    Some(if tile.variation_name().starts_with("ew") { Axis::EastWest } else { Axis::NorthSouth })
}

// Gives the bridge piece at `cell` the axis it runs along (its part is picked by update_pieces).
pub fn set_axis(tile_map: &mut TileMap, cell: Cell, axis: Axis) {
    set_piece(tile_map, cell, piece_name(axis, true, true));
}

fn set_piece(tile_map: &mut TileMap, cell: Cell, name: &str) {
    if let Some(tile) = tile_map.try_tile_from_layer_mut(cell, TileMapLayerKind::Terrain)
        && is_bridge_def(tile.tile_def())
        && let Some(index) = tile.tile_def().find_variation(name)
    {
        tile.set_variation_index(index);
    }
}

// Picks the part of the bridge piece at `cell` and of those beside it, from the pieces of the same
// axis along it: an end where its span ends, the middle between.
pub fn update_pieces(tile_map: &mut TileMap, cell: Cell) {
    for (dx, dy) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
        update_piece(tile_map, Cell::new(cell.x + dx, cell.y + dy));
    }
}

fn update_piece(tile_map: &mut TileMap, cell: Cell) {
    let Some(axis) = axis_at(tile_map, cell) else {
        return;
    };
    let same = |next: Cell| axis_at(tile_map, next) == Some(axis);
    let name = piece_name(axis, same(axis.offset(cell, 1)), same(axis.offset(cell, -1)));
    set_piece(tile_map, cell, name);
}

// The span of the bridge at `cell`: its pieces along its axis, from its south or west end.
pub fn span_at(tile_map: &TileMap, cell: Cell) -> Vec<Cell> {
    let Some(axis) = axis_at(tile_map, cell) else {
        return Vec::new();
    };
    let same = |next: Cell| axis_at(tile_map, next) == Some(axis);
    let mut start = cell;
    while same(axis.offset(start, -1)) {
        start = axis.offset(start, -1);
    }
    let mut span = vec![start];
    while same(axis.offset(*span.last().unwrap(), 1)) {
        span.push(axis.offset(*span.last().unwrap(), 1));
    }
    span
}

// ----------------------------------------------
// Drawing a bridge
// ----------------------------------------------

// Why a bridge can't be drawn where the player drags it.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum BridgeRefusal {
    // The drag covers no water.
    NoWater,
    // Land, or something that isn't water a bridge crosses, between its ends.
    NotAcross,
    // A dock, river stakes, a ship or another bridge stands in the way.
    Occupied,
    // Wider than MAX_BRIDGE_CELLS.
    TooWide,
    // No land a road can reach at one of its ends (more water, raised ground, a building).
    NoLanding,
    // Ships can't pass under a wooden bridge (Q13): this one would cut every dock off from the sea.
    CutsOffDocks,
}

impl BridgeRefusal {
    pub fn message(self) -> String {
        match self {
            Self::NoWater => "A bridge is built over water.".into(),
            Self::NotAcross => "A bridge crosses water in a straight line, from land to land.".into(),
            Self::Occupied => "Something on the water stands in the bridge's way.".into(),
            Self::TooWide => format!("The water is too wide: a bridge spans at most {MAX_BRIDGE_CELLS} cells."),
            Self::NoLanding => "A bridge needs open land or a road at both ends, level with the water.".into(),
            Self::CutsOffDocks => {
                "Ships can't pass under a wooden bridge: this one would cut the dock off from the sea.".into()
            }
        }
    }
}

impl std::fmt::Display for BridgeRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

// A bridge the player drags from `start` to `end`: the water cells it would cover, along the axis
// the drag runs most (the end brought onto that line), with the land cells at the drag's ends left
// off; or why it can't be built, with the cells to mark.
pub struct BridgeSpan {
    pub axis: Axis,
    pub cells: Vec<Cell>,
    pub refusal: Option<BridgeRefusal>,
}

// Whether a cell is water a bridge may cover: water (open, a canal or a moat) with nothing on it.
fn is_bridgeable(tile_map: &TileMap, cell: Cell) -> Result<(), BridgeRefusal> {
    let Some(terrain) = tile_map.try_tile_from_layer(cell, TileMapLayerKind::Terrain) else {
        return Err(BridgeRefusal::NotAcross);
    };
    if is_bridge_def(terrain.tile_def()) {
        return Err(BridgeRefusal::Occupied);
    }
    if Under::of_water(terrain.tile_def()).is_none() {
        return Err(BridgeRefusal::NotAcross);
    }
    if tile_map.try_tile_from_layer(cell, TileMapLayerKind::Objects).is_some() {
        return Err(BridgeRefusal::Occupied);
    }
    Ok(())
}

// Whether a bridge's end may rest on `land` from the water cell `from` beside it: open land or a road
// (a gatehouse's included), nothing standing there, its ground joining the water's.
pub fn is_landing(tile_map: &TileMap, land: Cell, from: Cell) -> bool {
    let Some(terrain) = tile_map.try_tile_from_layer(land, TileMapLayerKind::Terrain) else {
        return false;
    };
    if is_bridge_def(terrain.tile_def()) || !terrain.path_kind().intersects(PathNodeKind::EmptyLand | PathNodeKind::Road) {
        return false;
    }
    if tile_map.try_tile_from_layer(land, TileMapLayerKind::Objects).is_some() && !wall::is_gatehouse(tile_map, land) {
        return false;
    }
    tile_map.elevation().joins(from, land)
}

// The axis a bridge piece placed on its own at `cell` runs along (undo and redo, automation): the
// bridge's beside it along an axis, else across the water.
pub fn axis_for_cell(tile_map: &TileMap, cell: Cell) -> Axis {
    for axis in [Axis::NorthSouth, Axis::EastWest] {
        if axis_at(tile_map, axis.offset(cell, 1)) == Some(axis) || axis_at(tile_map, axis.offset(cell, -1)) == Some(axis) {
            return axis;
        }
    }
    drag_axis(tile_map, cell, cell)
}

// The axis a drag from `start` to `end` runs along: the one it moves most along; for a single cell,
// across the water: along x where land lies to its north or south, else along y.
fn drag_axis(tile_map: &TileMap, start: Cell, end: Cell) -> Axis {
    let (dx, dy) = ((end.x - start.x).abs(), (end.y - start.y).abs());
    if dx == 0 && dy == 0 {
        let land = |cell: Cell| water::is_land(tile_map, cell);
        if land(Axis::NorthSouth.offset(start, 1)) || land(Axis::NorthSouth.offset(start, -1)) {
            return Axis::NorthSouth;
        }
        if land(Axis::EastWest.offset(start, 1)) || land(Axis::EastWest.offset(start, -1)) {
            return Axis::EastWest;
        }
        return Axis::NorthSouth;
    }
    if dx >= dy { Axis::NorthSouth } else { Axis::EastWest }
}

pub fn build_span(tile_map: &TileMap, start: Cell, end: Cell) -> BridgeSpan {
    let axis = drag_axis(tile_map, start, end);
    let end = match axis {
        Axis::NorthSouth => Cell::new(end.x, start.y),
        Axis::EastWest => Cell::new(start.x, end.y),
    };
    let (dx, dy) = (end.x - start.x, end.y - start.y);
    let steps = dx.abs().max(dy.abs());
    let (sx, sy) = (dx.signum(), dy.signum());
    let dragged: Vec<Cell> = (0..=steps).map(|k| Cell::new(start.x + sx * k, start.y + sy * k)).collect();

    let refused = |refusal: BridgeRefusal, cells: Vec<Cell>| BridgeSpan { axis, cells, refusal: Some(refusal) };

    // The land at the drag's ends is left off.
    let is_water = |cell: &Cell| !water::is_land(tile_map, *cell) && tile_map.is_cell_within_bounds(*cell);
    let Some(first) = dragged.iter().position(is_water) else {
        return refused(BridgeRefusal::NoWater, dragged);
    };
    let last = dragged.iter().rposition(is_water).expect("a water cell was found");
    let cells: Vec<Cell> = dragged[first..=last].to_vec();

    for &cell in &cells {
        if let Err(refusal) = is_bridgeable(tile_map, cell) {
            return refused(refusal, cells);
        }
    }
    if cells.len() > MAX_BRIDGE_CELLS {
        return refused(BridgeRefusal::TooWide, cells);
    }

    // Land at both ends, whichever way it was dragged.
    let (low, high) = {
        let (a, b) = (cells[0], *cells.last().unwrap());
        let ahead = |cell: Cell| axis.offset(cell, 1);
        if ahead(a) == b || (cells.len() > 1 && ahead(a) == cells[1]) { (a, b) } else { (b, a) }
    };
    let (before, after) = (axis.offset(low, -1), axis.offset(high, 1));
    if !is_landing(tile_map, before, low) || !is_landing(tile_map, after, high) {
        return refused(BridgeRefusal::NoLanding, cells);
    }

    BridgeSpan { axis, cells, refusal: None }
}

// The flag a bridge segment's preview sets on its cells (tile::road).
pub const BRIDGE_PREVIEW_FLAG: TileFlags = TileFlags::BridgePlacement;

// The variation a bridge segment's preview draws at `cell`: its piece, from the axis it runs along
// and the cells beside it being laid.
pub fn preview_variation(tile_map: &TileMap, tile_def: &TileDef, cell: Cell, axis: Axis) -> usize {
    let laid = |next: Cell| {
        tile_map
            .try_tile_from_layer(next, TileMapLayerKind::Terrain)
            .is_some_and(|tile| tile.has_flags(TileFlags::BridgePlacement))
    };
    let name = piece_name(axis, laid(axis.offset(cell, 1)), laid(axis.offset(cell, -1)));
    tile_def.find_variation(name).unwrap_or(0)
}

// The axis a preview's cells run along: where its neighbours along an axis are being laid too, else
// across the water from the land beside it.
pub fn preview_axis(tile_map: &TileMap, cell: Cell) -> Axis {
    let laid = |next: Cell| {
        tile_map
            .try_tile_from_layer(next, TileMapLayerKind::Terrain)
            .is_some_and(|tile| tile.has_flags(TileFlags::BridgePlacement))
    };
    for axis in [Axis::NorthSouth, Axis::EastWest] {
        if laid(axis.offset(cell, 1)) || laid(axis.offset(cell, -1)) {
            return axis;
        }
    }
    drag_axis(tile_map, cell, cell)
}
