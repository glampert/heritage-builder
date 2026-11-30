// Naval raids and the river stakes (docs/plans/defence.md, §7, Phase 6).
//
// A raid by water (ScheduledRaid::by_water) comes in at the open water on the map's edge on its side
// (`boat_entry`). Its boats (UnitConfigKey::RaiderBoat, their task unit::task::UnitTaskRaidBoat) are
// put in one at a time, `boat_capacity` raiders in each; each sails to its landing (`find_landing`:
// the open water beside the shore, reached from where it is, whose land lies nearest what the raid
// goes for), keeping clear of the river stakes where it can, and puts its raiders ashore one at a time.
// They raid as raiders by land do (UnitTaskRaid), their entry the shore they landed on, where they go
// back aboard as the raid turns back (they leave the map there). A boat sails home once the raid has
// no raider left on land and it has none aboard, or the raid has turned back; a raid whose boats are
// all gone is over.
//
// River stakes (BuildingKind::RiverStakes, a 1x1 building on open water, TileDef::on_water) are no
// water a ship sails, so no boat passes them (a trade ship neither: TilePlacement refuses stakes that
// would cut every dock off from the sea, Q13), and each world step a boat beside finished stakes (its
// eight neighbours) takes `stakes_damage_per_sec` of its health a second. At none it sinks with the
// raiders still aboard: they drowned, the raid's fallen, and a message says so. A line of stakes across
// the river makes the boats land their raiders short of it; a gap in it, where they must pass beside
// the stakes, holes them.

use std::collections::VecDeque;

use common::coords::Cell;
use engine::log;

use crate::{
    building::{Building, BuildingKind},
    config::GameConfigs,
    pathfind::{Node, NodeKind as PathNodeKind, Path},
    sim::{
        SimContext,
        SimContextMut,
        defence::{DefenceNotice, MapSide, RaidBoat, RaidFrom, RaidKind},
    },
    tile::minimap::{MINIMAP_ICON_DEFAULT_LIFETIME, MinimapIcon},
    trade::ships,
    unit::{
        UnitId,
        config::UnitConfigKey,
        task::{LOOTED_STORES, PALACE_BUILDINGS, RAIDER_NODE_KINDS, TREASURY_BUILDINGS, UnitTaskRaid, UnitTaskRaidBoat},
    },
    world::object::{GameObject, Spawner},
};

// What a boat's search adds for each cell beside river stakes it enters: more than any shore or
// distance (trade::ships), so it passes them only where there's no other way.
const BESIDE_STAKES_COST: u64 = 1 << 36;

// ----------------------------------------------
// The river stakes
// ----------------------------------------------

#[inline]
fn is_working_stakes(building: &Building) -> bool {
    building.is(BuildingKind::RiverStakes) && !building.is_under_construction()
}

// Whether finished river stakes stand on `cell` or one of its eight neighbours.
pub fn is_beside_stakes(context: &SimContext, cell: Cell) -> bool {
    (-1..=1).any(|dy| {
        (-1..=1).any(|dx| context.find_building_for_cell(Cell::new(cell.x + dx, cell.y + dy)).is_some_and(is_working_stakes))
    })
}

// A boat's way over open water to the first cell `is_goal` accepts, keeping clear of the stakes.
pub fn find_boat_path(context: &SimContext, start: Cell, is_goal: impl FnMut(Cell) -> bool) -> Option<Path> {
    let extra = |cell: Cell| if is_beside_stakes(context, cell) { BESIDE_STAKES_COST } else { 0 };
    ships::find_water_path_with(context, start, &extra, is_goal)
}

// ----------------------------------------------
// Coming in and landing
// ----------------------------------------------

// Where a raid by water comes in: the open water at the map's edge nearest the middle of its side's
// edge; or, from a cell, open water within 8 cells of it, else the edge's nearest it. None where the
// map's edge has no open water.
pub fn boat_entry(context: &SimContext, from: RaidFrom) -> Option<Cell> {
    let tile_map = context.tile_map();
    let size = tile_map.size_in_cells();
    let mut edge_water = Vec::new();
    for y in 0..size.height {
        for x in 0..size.width {
            let cell = Cell::new(x, y);
            if ships::is_sailable(context, cell) && ships::is_edge(context, cell) {
                edge_water.push(cell);
            }
        }
    }
    let nearest = |cells: &[Cell], to: Cell| cells.iter().copied().min_by_key(|cell| distance2(*cell, to));
    match from {
        RaidFrom::Cell([x, y]) => {
            let at = Cell::new(x, y);
            let mut near = Vec::new();
            for dy in -8..=8 {
                for dx in -8..=8 {
                    let cell = Cell::new(x + dx, y + dy);
                    if ships::is_sailable(context, cell) {
                        near.push(cell);
                    }
                }
            }
            nearest(&near, at).or_else(|| nearest(&edge_water, at))
        }
        RaidFrom::Side(side) => {
            let (dx, dy) = side_step(side);
            let middle = Cell::new(size.width / 2, size.height / 2);
            let mut edge = middle;
            let mut cell = middle;
            while tile_map.is_cell_within_bounds(cell) {
                if tile_map.is_cell_within_playable_area(cell) {
                    edge = cell;
                }
                cell = Cell::new(cell.x + dx, cell.y + dy);
            }
            // The edge's water on that side of the map's middle, nearest the side's middle.
            let on_side: Vec<Cell> =
                edge_water.iter().copied().filter(|cell| (cell.x - middle.x) * dx + (cell.y - middle.y) * dy > 0).collect();
            nearest(&on_side, edge)
        }
    }
}

fn side_step(side: MapSide) -> (i32, i32) {
    match side {
        MapSide::North => (1, 0),
        MapSide::East => (0, -1),
        MapSide::South => (-1, 0),
        MapSide::West => (0, 1),
    }
}

#[inline]
fn distance2(a: Cell, b: Cell) -> i64 {
    let (dx, dy) = (i64::from(a.x - b.x), i64::from(a.y - b.y));
    dx * dx + dy * dy
}

// Where a boat puts its raiders ashore: the open water it stops on, the land they step onto, and its
// way there.
pub struct Landing {
    pub path: Path,
    pub landing: Cell,
    pub shore: Cell,
}

// The land beside a water cell (four neighbours) that raiders can step onto: open ground or a road,
// nothing built on it, its ground joining the water's.
fn shore_beside(context: &SimContext, water: Cell) -> Option<Cell> {
    let graph = context.graph();
    [(1, 0), (0, -1), (-1, 0), (0, 1)].into_iter().map(|(dx, dy)| Cell::new(water.x + dx, water.y + dy)).find(|&land| {
        context.tile_map().is_cell_within_playable_area(land)
            && graph.node_kind(Node::new(land)).is_some_and(|kind| {
                kind.intersects(RAIDER_NODE_KINDS) && !kind.intersects(PathNodeKind::Building | PathNodeKind::Wall)
            })
            && graph.steps(Node::new(water), Node::new(land))
    })
}

// The cells of what a raid goes for (UnitTaskRaid's targets, decision Q6): stores holding goods, a tax
// office while the treasury has gold, a war party's palace; else the houses; else the map's middle.
fn raid_targets(context: &SimContext, kind: RaidKind) -> Vec<Cell> {
    let mut cells = Vec::new();
    let world = context.world();
    world.for_each_building(LOOTED_STORES, |store| {
        if !store.is_under_construction() && store.stock().iter().any(|item| item.count != 0) {
            cells.push(store.base_cell());
        }
        true
    });
    if context.finance().balance() > 0 {
        world.for_each_building(TREASURY_BUILDINGS, |office| {
            cells.push(office.base_cell());
            true
        });
    }
    if kind == RaidKind::WarParty {
        world.for_each_building(PALACE_BUILDINGS, |palace| {
            cells.push(palace.base_cell());
            true
        });
    }
    if cells.is_empty() {
        world.for_each_building(BuildingKind::House, |house| {
            cells.push(house.base_cell());
            true
        });
    }
    if cells.is_empty() {
        let size = context.map_size_in_cells();
        cells.push(Cell::new(size.width / 2, size.height / 2));
    }
    cells
}

// Where a boat at `start` lands a raid of `kind`: of the shore it can reach over open water, the
// stretch nearest what the raid goes for, and its way there (keeping clear of the stakes). None where
// its water touches no shore raiders can step onto.
pub fn find_landing(context: &SimContext, start: Cell, kind: RaidKind) -> Option<Landing> {
    let size = context.map_size_in_cells();
    let width = size.width.max(0);
    let index = |cell: Cell| (cell.y * width + cell.x) as usize;
    let mut seen = vec![false; (width * size.height.max(0)) as usize];
    let in_map = |cell: Cell| cell.x >= 0 && cell.y >= 0 && cell.x < size.width && cell.y < size.height;
    if !in_map(start) {
        return None;
    }

    // The water it can reach (four neighbours: a diagonal never joins what they don't). A landing
    // beside the stakes, which would hole it as it waits, only where there's no other.
    let targets = raid_targets(context, kind);
    let mut best: Option<(bool, i64, Cell, Cell)> = None;
    let mut queue = VecDeque::from([start]);
    seen[index(start)] = true;
    while let Some(cell) = queue.pop_front() {
        if let Some(shore) = shore_beside(context, cell) {
            let staked = is_beside_stakes(context, cell);
            let score = targets.iter().map(|target| distance2(shore, *target)).min().unwrap_or(0);
            if best.is_none_or(|(best_staked, best_score, _, _)| (staked, score) < (best_staked, best_score)) {
                best = Some((staked, score, cell, shore));
            }
        }
        for (dx, dy) in [(1, 0), (0, -1), (-1, 0), (0, 1)] {
            let next = Cell::new(cell.x + dx, cell.y + dy);
            if in_map(next) && !seen[index(next)] && ships::is_sailable(context, next) {
                seen[index(next)] = true;
                queue.push_back(next);
            }
        }
    }

    let (_, _, landing, shore) = best?;
    let path =
        if landing == start { vec![Node::new(start)] } else { find_boat_path(context, start, |cell| cell == landing)? };
    Some(Landing { path, landing, shore })
}

// ----------------------------------------------
// Each world step
// ----------------------------------------------

// A raid by water's boats, on a world step after its commands (raids::step, in place of its raiders
// coming in on land): the next boat put in; each boat gone home, holed by the stakes or sunk; its
// raiders put ashore; and its order to sail home.
pub fn step_boats(context: &SimContextMut, raid_index: usize, delta_time_secs: f32) {
    launch(context, raid_index, delta_time_secs);

    let rules = &GameConfigs::get().sim.defence;
    let boats = context.defence().under_way()[raid_index].boats.clone();
    for boat in boats {
        let Some(unit) = context.find_unit_mut(boat.unit) else {
            // It sailed home, with whoever was still aboard.
            let raid = &mut context.defence_mut().under_way_mut()[raid_index];
            raid.boats.retain(|other| other.unit != boat.unit);
            raid.spawned += boat.aboard;
            raid.left += boat.aboard;
            continue;
        };

        // Holed by the stakes beside it.
        if is_beside_stakes(context, unit.cell()) {
            let damage = (rules.stakes_damage_per_sec * delta_time_secs).max(0.0).ceil() as u16;
            unit.set_health(unit.health().saturating_sub(damage));
        }
        if unit.health() == 0 {
            sink(context, raid_index, boat.unit);
            continue;
        }

        let Some(task) = unit.current_task_as_mut::<UnitTaskRaidBoat>(context.task_manager_mut()) else {
            continue;
        };
        let landed = task.is_landed();
        let shore = task.shore;
        let raid = &mut context.defence_mut().under_way_mut()[raid_index];
        let Some(entry) = raid.boats.iter_mut().find(|other| other.unit == boat.unit) else {
            continue;
        };
        entry.landed = landed;

        // Its raiders ashore, one at a time, while the raid goes on.
        if landed && entry.aboard > 0 && !raid.retreating {
            entry.unload_timer += delta_time_secs;
            if entry.unload_timer >= rules.raider_spawn_secs
                && let Some(shore) = shore
            {
                entry.unload_timer = 0.0;
                put_ashore(context, raid_index, boat.unit, shore);
            }
        }

        // Home once the raid has no one left on land, and it has no one aboard or the raid turned back.
        let raid = &context.defence().under_way()[raid_index];
        let aboard = raid.boats.iter().find(|other| other.unit == boat.unit).map_or(0, |entry| entry.aboard);
        if raid.raiders.is_empty() && (raid.retreating || (landed && aboard == 0)) {
            let Some(unit) = context.find_unit_mut(boat.unit) else {
                continue;
            };
            if let Some(task) = unit.current_task_as_mut::<UnitTaskRaidBoat>(context.task_manager_mut()) {
                task.leave = true;
            }
        }
    }
}

// The next boat put in at the raid's entry, while raiders are left to put in (one each
// `raider_spawn_secs`, `boat_capacity` aboard).
fn launch(context: &SimContextMut, raid_index: usize, delta_time_secs: f32) {
    let rules = &GameConfigs::get().sim.defence;
    let raid = &mut context.defence_mut().under_way_mut()[raid_index];
    raid.secs += delta_time_secs;
    if raid.launched >= raid.size || raid.retreating {
        if raid.retreating && raid.launched < raid.size {
            // Those not yet put in never come.
            raid.spawned += raid.size - raid.launched;
            raid.left += raid.size - raid.launched;
            raid.launched = raid.size;
        }
        return;
    }
    raid.spawn_timer += delta_time_secs;
    if raid.spawn_timer < rules.raider_spawn_secs {
        return;
    }
    raid.spawn_timer = 0.0;
    let aboard = rules.boat_capacity.max(1).min(raid.size - raid.launched);
    let (id, kind, entry) = (raid.id.clone(), raid.kind, raid.entry);
    match Spawner::new(context).try_spawn_unit_with_config(entry, UnitConfigKey::RaiderBoat) {
        Ok(unit) => {
            let task_id = context.task_manager_mut().new_task(UnitTaskRaidBoat::new(&id, kind, entry));
            unit.assign_task(context.task_manager_mut(), task_id);
            let raid = &mut context.defence_mut().under_way_mut()[raid_index];
            raid.boats.push(RaidBoat { unit: unit.id(), aboard, landed: false, unload_timer: 0.0 });
            raid.launched += aboard;
        }
        Err(err) => {
            log::warning!(log::channel!("defence"), "A boat of '{id}' couldn't come in at {entry}: {}", err.message);
            let raid = &mut context.defence_mut().under_way_mut()[raid_index];
            if raid.secs >= rules.raid_secs {
                // Past the raid's time, the rest stop coming.
                raid.spawned += raid.size - raid.launched;
                raid.left += raid.size - raid.launched;
                raid.launched = raid.size;
            }
        }
    }
}

// One raider from the boat ashore at `shore`, a raider of the raid like any other, its entry the
// shore it landed on.
fn put_ashore(context: &SimContextMut, raid_index: usize, boat: UnitId, shore: Cell) {
    let (id, kind) = {
        let raid = &context.defence().under_way()[raid_index];
        (raid.id.clone(), raid.kind)
    };
    match Spawner::new(context).try_spawn_unit_with_config(shore, UnitConfigKey::Raider) {
        Ok(unit) => {
            let task_id = context.task_manager_mut().new_task(UnitTaskRaid::new(&id, kind, shore));
            unit.assign_task(context.task_manager_mut(), task_id);
            let raid = &mut context.defence_mut().under_way_mut()[raid_index];
            raid.raiders.push(unit.id());
            raid.spawned += 1;
            if let Some(entry) = raid.boats.iter_mut().find(|other| other.unit == boat) {
                entry.aboard -= 1;
            }
        }
        Err(err) => {
            log::warning!(log::channel!("defence"), "A raider of '{id}' couldn't go ashore at {shore}: {}", err.message);
        }
    }
}

// The boat goes down: those still aboard drowned (the raid's fallen), and its message.
fn sink(context: &SimContextMut, raid_index: usize, boat: UnitId) {
    let cell = context.find_unit(boat).map(|unit| unit.cell());
    if let Some(unit) = context.find_unit_mut(boat) {
        Spawner::new(context).despawn_unit(unit);
    }
    let raid = &mut context.defence_mut().under_way_mut()[raid_index];
    let drowned = raid.boats.iter().find(|other| other.unit == boat).map_or(0, |entry| entry.aboard);
    raid.boats.retain(|other| other.unit != boat);
    raid.spawned += drowned;
    raid.fallen += drowned;
    raid.boats_sunk += 1;
    let (id, enemy) = (raid.id.clone(), raid.enemy.clone());
    let cell = cell.unwrap_or(raid.entry);
    log::info!(log::channel!("defence"), "A boat of raid '{id}' sank on the river stakes at {cell}: {drowned} drowned.");
    context.minimap_mut().push_icon(MinimapIcon::Alert, cell, super::raids::RAID_ALERT_TINT, MINIMAP_ICON_DEFAULT_LIFETIME);
    context.defence_mut().push_notice(DefenceNotice::BoatSunk { raid: id, enemy, cell, drowned });
}
