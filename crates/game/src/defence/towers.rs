// Towers, arrows and the watchtower (docs/plans/defence.md, §4 and §4a; Phase 3).
//
// A tower (BuildingKind::Tower, a service that stands beside a wall, in its tier's look:
// tile::wall) shoots while it works (finished, staffed, not burning: Building::is_operational):
// once DefenceRules::tower_fire_secs have passed since its last arrow it looses one at the nearest
// raider in range, its range a cell more for each level of ground it stands above the raider's
// (`range_to`: high ground, the terrain's defence hook). It leads its mark: it aims where the
// raider will be as the arrow lands if it keeps to its path (Unit::position_after), so an arrow
// misses only one that turned off its way or stopped short (decision Q17), and no RNG is drawn. Its
// reload and tally are kept by its cell (CityDefence::towers). Towers shoot on the world steps of a
// raid under way (`step`, from Simulation::step_world).
//
// Arrows (CityDefence::arrows, saved) fly every frame with the walkers (`fly`, from
// Simulation::update_unit_navigation), so the renderer draws them moving smoothly. One that lands
// hits its target if the target stands within DefenceRules::arrow_hit_radius_cells of its mark, and
// takes `arrow_damage` from its health; a raider brought to 0 falls on the next world step
// (crate::defence::raids::step). It never hits anyone else.
//
// A watchtower (BuildingKind::Watchtower) watches the side of the map it stands nearest (`side_of`):
// while one works, a raid from that side is warned of DefenceRules::watch_months earlier
// (crate::defence::raids::on_new_month), and the minimap shows the raiders on the map and their way
// ahead (`track_approach`, the minimap's tracks).

use common::{
    coords::{Cell, CellF32},
    hash::{self, StrHashPair},
};
use engine::log;

use crate::{
    building::BuildingKind,
    config::{DefenceRules, GameConfigs},
    sim::{
        SimContext,
        SimContextMut,
        defence::{Arrow, ArrowFrom, CityDefence, MapSide, RaidFrom},
    },
    tile::{
        TileMap,
        TileMapLayerKind,
        elevation::LEVEL_STEP_PX,
        minimap::MinimapTrack,
        rendering::MapSprite,
        sets::{OBJECTS_OVERLAYS_CATEGORY, TileSets},
    },
    unit::{Unit, UnitId},
};

// The arrow's sprite (the objects tile set's overlays, from the tile generator: catalog/towers.json),
// a variation per direction it points on screen, counter-clockwise from the screen's right.
const ARROW_TILE: StrHashPair = StrHashPair::from_str("arrow");
const ARROW_DIRECTIONS: [&str; 8] = ["e", "ne", "n", "nw", "w", "sw", "s", "se"];

// ----------------------------------------------
// Towers
// ----------------------------------------------

// A world step of a raid under way: each working tower that's reloaded looses an arrow at the
// nearest raider in range. The towers' states follow the towers standing.
pub fn step(context: &SimContextMut, delta_time_secs: f32) {
    let rules = &GameConfigs::get().sim.defence;

    let mut towers: Vec<(Cell, bool)> = Vec::new();
    context.world().for_each_building(BuildingKind::Tower, |tower| {
        towers.push((tower.base_cell(), tower.is_operational()));
        true
    });
    let cells: Vec<Cell> = towers.iter().map(|(cell, _)| *cell).collect();
    context.defence_mut().retain_towers(&cells);

    for (cell, working) in towers {
        if !working {
            continue;
        }
        let ready = {
            let tower = context.defence_mut().tower_mut(cell, rules);
            tower.reload_secs = (tower.reload_secs + delta_time_secs).min(rules.tower_fire_secs);
            tower.reload_secs >= rules.tower_fire_secs
        };
        if !ready {
            continue;
        }
        let Some(target) = nearest_raider_in_range(context, cell, rules) else {
            continue; // Ready, and waiting for one to come in range.
        };
        if loose_from_tower(context, cell, target, rules) {
            let tower = context.defence_mut().tower_mut(cell, rules);
            tower.reload_secs = 0.0;
            tower.loosed += 1;
        }
    }
}

// A tower's reach towards `target` (a cell), in cells: its range, and a cell more for each level of
// ground it stands above the target's.
pub fn range_to(tile_map: &TileMap, tower: Cell, target: Cell, rules: &DefenceRules) -> f32 {
    let elevation = tile_map.elevation();
    let above = i32::from(elevation.level(tower)) - i32::from(elevation.level(target));
    rules.tower_range_cells + above.max(0) as f32
}

#[inline]
fn distance(a: CellF32, b: CellF32) -> f32 {
    (a.0 - b.0).length()
}

#[inline]
fn nearest_cell(at: CellF32) -> Cell {
    Cell::new(at.0.x.round() as i32, at.0.y.round() as i32)
}

// The raiders on the map that can still be shot (not fallen), each with where it stands.
fn raiders_standing(context: &SimContext) -> Vec<(UnitId, CellF32)> {
    let mut raiders = Vec::new();
    for raid in context.defence().under_way() {
        for &id in &raid.raiders {
            if let Some(raider) = context.find_unit(id).filter(|unit| unit.health() > 0) {
                raiders.push((id, raider.position(context)));
            }
        }
    }
    raiders
}

// The nearest raider in the tower at `cell`'s range, the first of equals in the raids' order.
fn nearest_raider_in_range(context: &SimContext, cell: Cell, rules: &DefenceRules) -> Option<UnitId> {
    let from = CellF32::from_integer_cell(cell);
    let mut best: Option<(UnitId, f32)> = None;
    for (id, at) in raiders_standing(context) {
        let d = distance(from, at);
        if d > range_to(context.tile_map(), cell, nearest_cell(at), rules) {
            continue;
        }
        if best.is_none_or(|(_, nearest)| d < nearest) {
            best = Some((id, d));
        }
    }
    best.map(|(id, _)| id)
}

// The tower at `cell` looses an arrow at `target`, from over its deck. False if the target is gone.
fn loose_from_tower(context: &SimContextMut, cell: Cell, target: UnitId, rules: &DefenceRules) -> bool {
    let start = CellF32::from_integer_cell(cell);
    let start_px = context.tile_map().elevation().centre_height(cell) * LEVEL_STEP_PX + rules.tower_top_px;
    loose(context, ArrowFrom::Tower(cell), start, start_px, target, rules.arrow_damage, rules)
}

// Looses an arrow from `start` (`start_px` high) at `target`, taking `damage` if it hits, aimed where
// the target will be as the arrow lands. False if the target is gone or fallen.
pub fn loose(
    context: &SimContextMut,
    from: ArrowFrom,
    start: CellF32,
    start_px: f32,
    target: UnitId,
    damage: u16,
    rules: &DefenceRules,
) -> bool {
    let Some(unit) = context.find_unit(target).filter(|unit| unit.health() > 0) else {
        return false;
    };
    let speed = rules.arrow_speed_cells.max(0.1);
    let mut aim = unit.position(context);
    // Two passes settle where it'll be as the arrow gets there.
    for _ in 0..2 {
        aim = unit.position_after(context, distance(start, aim) / speed);
    }
    let end_px = context.tile_map().elevation().surface_height(aim) * LEVEL_STEP_PX + rules.target_px;
    context.defence_mut().arrows_mut().push(Arrow {
        from,
        target,
        start: [start.0.x, start.0.y],
        start_px,
        end: [aim.0.x, aim.0.y],
        end_px,
        flight_secs: distance(start, aim) / speed,
        secs: 0.0,
        damage,
    });
    true
}

// ----------------------------------------------
// Arrows
// ----------------------------------------------

// Every frame: the arrows in flight move on, and those that land hit or miss.
pub fn fly(context: &SimContextMut, delta_time_secs: f32) {
    let rules = &GameConfigs::get().sim.defence;
    let mut landed = Vec::new();
    context.defence_mut().arrows_mut().retain_mut(|arrow| {
        arrow.secs += delta_time_secs;
        if arrow.has_landed() {
            landed.push(arrow.clone());
            false
        } else {
            true
        }
    });
    for arrow in landed {
        land(context, &arrow, rules);
    }
}

// An arrow lands: it hits its target if the target still stands near its mark.
fn land(context: &SimContextMut, arrow: &Arrow, rules: &DefenceRules) {
    let Some(target) = context.find_unit_mut(arrow.target).filter(|unit| unit.health() > 0) else {
        return; // Fallen or gone already.
    };
    let mark = CellF32(common::Vec2::new(arrow.end[0], arrow.end[1]));
    if distance(target.position(context), mark) > rules.arrow_hit_radius_cells {
        return; // It moved off its way: the arrow falls and is gone.
    }
    let health = target.health().saturating_sub(arrow.damage);
    target.set_health(health);

    match arrow.from {
        ArrowFrom::Tower(cell) => {
            let tower = context.defence_mut().tower_mut(cell, rules);
            tower.hits += 1;
            if health == 0 {
                tower.kills += 1;
                log::info!(log::channel!("defence"), "The tower at {cell} brought down a raider.");
            }
        }
        // A militia archer's: his fortress's tally, while it stands.
        ArrowFrom::Archer { garrison, .. } => {
            if let Some(state) = context.defence_mut().garrison_at_mut(garrison) {
                state.hits += 1;
                if health == 0 {
                    state.kills += 1;
                    log::info!(log::channel!("defence"), "An archer of {garrison} brought down a raider.");
                }
            }
        }
    }
}

// The arrows in flight as the renderer draws them (tile::rendering::MapSprite): each at its point on
// its arc, its sprite the one pointing the way it's flying on screen there (decision Q18).
pub fn arrow_sprites(defence: &CityDefence) -> Vec<MapSprite> {
    if defence.arrows().is_empty() {
        return Vec::new();
    }
    let Some(def) = TileSets::get().try_find_tile_def_by_hash(
        TileMapLayerKind::Objects,
        OBJECTS_OVERLAYS_CATEGORY.hash,
        ARROW_TILE.hash,
    ) else {
        return Vec::new();
    };
    let arc = GameConfigs::get().sim.defence.arrow_arc_px_per_cell;
    // A point and height on screen, in logical px from the map's origin (iso, y down, lifted).
    let on_screen = |(at, lift): ([f32; 2], f32)| {
        common::Vec2::new(
            (at[0] - at[1]) * common::constants::HALF_BASE_TILE_WIDTH_F32,
            -(at[0] + at[1]) * common::constants::HALF_BASE_TILE_HEIGHT_F32 - lift,
        )
    };
    defence
        .arrows()
        .iter()
        .map(|arrow| {
            let t = arrow.progress();
            let (at, lift_px) = arrow.point_at(t, arc);
            let (before, after) = ((t - 0.05).max(0.0), (t + 0.05).min(1.0));
            let heading = on_screen(arrow.point_at(after, arc)) - on_screen(arrow.point_at(before, arc));
            let degrees = (-heading.y).atan2(heading.x).to_degrees();
            let direction = ARROW_DIRECTIONS[((degrees / 45.0).round() as i32).rem_euclid(8) as usize];
            let name_hash = hash::fnv1a_from_str(direction);
            let variation = def.variations.iter().position(|variation| variation.hash == name_hash).unwrap_or(0);
            MapSprite { at: CellF32(common::Vec2::new(at[0], at[1])), lift_px, def, variation }
        })
        .collect()
}

// ----------------------------------------------
// The watchtower
// ----------------------------------------------

// The side of the map `cell` is nearest (from the map's middle, along the grid's axes: north is +x,
// east is -y): the side a watchtower there watches, or a raid coming in there comes from.
pub fn side_of(tile_map: &TileMap, cell: Cell) -> MapSide {
    let size = tile_map.size_in_cells();
    let (dx, dy) = (cell.x - size.width / 2, cell.y - size.height / 2);
    if dx.abs() >= dy.abs() {
        if dx >= 0 { MapSide::North } else { MapSide::South }
    } else if dy < 0 {
        MapSide::East
    } else {
        MapSide::West
    }
}

// The side a raid from `from` comes from.
pub fn side_of_raid(tile_map: &TileMap, from: RaidFrom) -> MapSide {
    match from {
        RaidFrom::Side(side) => side,
        RaidFrom::Cell([x, y]) => side_of(tile_map, Cell::new(x, y)),
    }
}

// The sides a working watchtower watches.
pub fn watched_sides(context: &SimContext) -> Vec<MapSide> {
    let mut sides = Vec::new();
    context.world().for_each_building(BuildingKind::Watchtower, |watchtower| {
        if watchtower.is_operational() {
            let side = side_of(context.tile_map(), watchtower.base_cell());
            if !sides.contains(&side) {
                sides.push(side);
            }
        }
        true
    });
    sides
}

// Whether a working watchtower watches the side a raid from `from` comes from.
pub fn is_watched(context: &SimContext, from: RaidFrom) -> bool {
    watched_sides(context).contains(&side_of_raid(context.tile_map(), from))
}

// Whether a watchtower works anywhere in the city.
pub fn has_working_watchtower(context: &SimContext) -> bool {
    !watched_sides(context).is_empty()
}

// Every frame while a raid is under way: the raiders' tracks for the minimap while a watchtower
// works (each raider where it stands and its way ahead), or where they stand while the minimap's
// Defence lens is open (Phase 5); none otherwise. Runtime only: no RNG, nothing saved.
pub fn track_approach(context: &SimContextMut) {
    let watched = has_working_watchtower(context);
    let lens_open = context.tile_map().minimap().lens() == crate::tile::minimap::MinimapLens::Defence;
    let tracks = if !context.defence().under_way().is_empty() && (watched || lens_open) {
        let mut tracks = Vec::new();
        for raid in context.defence().under_way() {
            // Its raiders, and its boats on the water (crate::defence::naval).
            let boats = raid.boats.iter().map(|boat| boat.unit);
            for id in raid.raiders.iter().copied().chain(boats) {
                if let Some(raider) = context.find_unit(id).filter(|unit| unit.health() > 0) {
                    tracks.push(track_of(context, raider, watched));
                }
            }
        }
        tracks
    } else {
        Vec::new()
    };
    if tracks.as_slice() != context.defence().tracks() {
        context.defence_mut().set_tracks(tracks);
    }
}

fn track_of(context: &SimContext, raider: &Unit, with_way: bool) -> MinimapTrack {
    let at = raider.position(context);
    let navigation = raider.navigation();
    let mut way = Vec::new();
    if with_way && navigation.is_following_path() {
        way.push((at.0.x, at.0.y));
        for node in navigation.path().iter().skip(navigation.path_index() + 1) {
            way.push((node.cell.x as f32, node.cell.y as f32));
        }
    }
    MinimapTrack { at: (at.0.x, at.0.y), way }
}
