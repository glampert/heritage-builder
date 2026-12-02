// The guilds and their specialists (docs/plans/monuments.md, §4, Phase 3).
//
// A guild (`BuildingKind::Guild`, a service with a config per tile) is the guild of the specialty
// whose `guild` names its tile in a realm's monuments file. While it's ready (finished, staffed to
// its minimum, not paused and not burning) and a monument within its reach has work of its
// specialty in the stage under way, whose materials are all on site (decision Q2), it sends its
// specialists there one at a time, each once the last has left its door, up to
// `MonumentRules::specialists_per_guild` scaled by its staffing, each to a free spot on the site's edge (`UnitTaskBuildMonument`). A specialist at his
// spot adds a specialist-day each calendar day to his specialty's work on the stage under way, up to
// what it needs, and works his shift (decision Q4) before he walks home. A stage whose materials
// and work are all in is finished, and the monument's tile shows it. Who's out is read from the
// units' tasks, so nothing here is saved.

use common::coords::{Cell, CellRange};
use engine::log;

use super::{MonumentConfigs, SpecialtyDef, monument_building, show_stage};
use crate::{
    building::{Building, BuildingKind, BuildingKindAndId, config::BuildingConfigs},
    config::GameConfigs,
    pathfind::{Node, SearchResult},
    sim::{SimContext, SimContextMut},
    tile::{TileKind, TileMap, TileMapLayerKind},
    unit::{
        UnitId,
        task::{SPECIALIST_NODE_KINDS, UnitTaskBuildMonument, UnitTaskBuildMonumentState, UnitTaskManager, cells_from_area},
    },
    world::{
        World,
        object::{GameObject, Spawner},
    },
};

// ----------------------------------------------
// Who's out
// ----------------------------------------------

// A specialist out of his guild, as his task says.
#[derive(Clone)]
pub struct SpecialistOut {
    pub unit: UnitId,
    pub guild: BuildingKindAndId,
    // The monument he works on (its building's base cell) and his specialty.
    pub monument: Cell,
    pub specialty: String,
    // His spot on the site's edge, and where he is now.
    pub spot: Cell,
    pub cell: Cell,
    // At his spot, working.
    pub working: bool,
    pub state: UnitTaskBuildMonumentState,
}

// Every specialist out, in the world's unit order.
pub fn specialists_out(world: &World, task_manager: &UnitTaskManager) -> Vec<SpecialistOut> {
    let mut out = Vec::new();
    world.for_each_unit(|unit| {
        if let Some(task) = unit.current_task_as::<UnitTaskBuildMonument>(task_manager) {
            out.push(SpecialistOut {
                unit: unit.id(),
                guild: task.origin_building,
                monument: task.monument,
                specialty: task.specialty.clone(),
                spot: task.spot,
                cell: unit.cell(),
                working: task.is_working(),
                state: task.state,
            });
        }
        true
    });
    out
}

// ----------------------------------------------
// Guilds
// ----------------------------------------------

// The specialty whose guild `building` is, if it's a guild's.
pub fn guild_specialty(context: &SimContext, building: &Building) -> Option<&'static SpecialtyDef> {
    guild_specialty_in(context.tile_map(), building)
}

pub fn guild_specialty_in(tile_map: &TileMap, building: &Building) -> Option<&'static SpecialtyDef> {
    if !building.is(BuildingKind::Guild) {
        return None;
    }
    let tile = tile_map
        .try_tile_from_layer(building.base_cell(), TileMapLayerKind::Objects)
        .filter(|tile| tile.is(TileKind::Building))?;
    MonumentConfigs::get_or_load().specialty_of_guild(&tile.tile_def().name)
}

// Whether a guild can send its specialists: finished, staffed to its minimum, not paused and not
// burning.
pub fn guild_is_ready(building: &Building) -> bool {
    !building.is_under_construction()
        && !building.is_burning()
        && !building.is_paused()
        && building.has_min_required_workers()
}

// How many specialists a guild may have out: `specialists_per_guild` times its staffing, rounded,
// at least one while it's ready; none while it isn't.
pub fn specialists_allowed(building: &Building) -> u32 {
    let per_guild = GameConfigs::get().sim.monuments.specialists_per_guild;
    if per_guild == 0 || !guild_is_ready(building) {
        return 0;
    }
    let staffing =
        building.workers().and_then(|workers| workers.as_employer()).map_or(1.0, |employer| employer.work_efficiency());
    ((per_guild as f32 * staffing).round() as u32).clamp(1, per_guild)
}

// A guild's reach: its config's effect radius, from its road link to the monument's footprint.
pub fn guild_reach(context: &SimContext, building: &Building) -> i32 {
    guild_reach_in(context.tile_map(), building)
}

pub fn guild_reach_in(tile_map: &TileMap, building: &Building) -> i32 {
    let tile = tile_map
        .try_tile_from_layer(building.base_cell(), TileMapLayerKind::Objects)
        .filter(|tile| tile.is(TileKind::Building));
    let configs = BuildingConfigs::get();
    tile.and_then(|tile| configs.find_service_config_for_tile(tile.tile_def()))
        .unwrap_or_else(|| configs.find_service_config(building.kind()))
        .effect_radius
}

// ----------------------------------------------
// Work
// ----------------------------------------------

// Whether `specialty` has work on the monument at `monument_cell` now: its stage under way's
// materials are all on site (decision Q2) and its work of that specialty isn't done.
pub fn has_work_for(context: &SimContext, monument_cell: Cell, specialty: &str) -> bool {
    let Some(monument) = context.monuments().at(monument_cell) else {
        return false;
    };
    let Some(def) = MonumentConfigs::get_or_load().monument(&monument.id) else {
        return false;
    };
    let Some(index) = monument.stage_under_way() else {
        return false;
    };
    let (Some(stage_def), Some(stage)) = (def.stages.get(index), monument.stages.get(index)) else {
        return false;
    };
    let needed = stage_def.work.get(specialty).map_or(0.0, |days| *days as f32);
    stage.has_materials(stage_def) && stage.work_done(specialty) < needed
}

// The simulated seconds of a calendar day.
pub fn seconds_per_day() -> f32 {
    secs_per_day() as f32
}

fn secs_per_day() -> f64 {
    let sim = &GameConfigs::get().sim;
    f64::from(sim.seconds_per_month) / f64::from(sim.days_per_month.max(1))
}

// The cell of the footprint `area` nearest `cell`: what a specialist at `cell` faces.
fn nearest_in(area: CellRange, cell: Cell) -> Cell {
    Cell::new(cell.x.clamp(area.start.x, area.end.x), cell.y.clamp(area.start.y, area.end.y))
}

// ----------------------------------------------
// The step
// ----------------------------------------------

// A world step, after the commands: the specialists at their spots work (and play their work),
// stages whose materials and work are in are finished, and each ready guild sends one more
// specialist to a monument in its reach that has work of its specialty.
pub fn step(context: &SimContextMut, delta_time_secs: f32) {
    if context.monuments().placed().is_empty() {
        return; // Any specialist still out finds no work and walks home by his task.
    }
    let out = specialists_out(context.world(), context.task_manager());
    work(context, &out, delta_time_secs);
    finish_stages(context);
    send(context, &out);
}

// Each specialist at his spot adds the step's share of a specialist-day to his specialty's work on
// the stage under way, up to what it needs, and plays his work facing the site.
fn work(context: &SimContextMut, out: &[SpecialistOut], delta_time_secs: f32) {
    let configs = MonumentConfigs::get_or_load();
    let days = (f64::from(delta_time_secs) / secs_per_day()) as f32;
    for specialist in out.iter().filter(|specialist| specialist.working) {
        let Some(monument) = context.monuments().at(specialist.monument).cloned() else {
            continue;
        };
        let Some(area) = monument_building(context, &monument).map(Building::cell_range) else {
            continue;
        };
        if let Some(unit) = context.find_unit_mut(specialist.unit) {
            unit.work_toward(context, nearest_in(area, specialist.cell));
        }
        if !has_work_for(context, specialist.monument, &specialist.specialty) {
            continue;
        }
        let (Some(def), Some(index)) = (configs.monument(&monument.id), monument.stage_under_way()) else {
            continue;
        };
        let needed = def.stages[index].work.get(&specialist.specialty).map_or(0.0, |days| *days as f32);
        if let Some(state) = context.monuments_mut().get_mut(&monument.id) {
            let done = state.stages[index].work.entry(specialist.specialty.clone()).or_insert(0.0);
            *done = (*done + days).min(needed);
        }
    }
}

// A monument whose stage under way has its materials and work all in finishes it this month, its
// tile shows it and the player is told (on_stage_finished: the last brings its favour); the next
// stage, if any, is under way. The `instant_construction` cheat finishes it once its materials are
// on site (decision Q15).
fn finish_stages(context: &SimContextMut) {
    let configs = MonumentConfigs::get_or_load();
    let instant = crate::cheats::get().instant_construction;
    let now = context.calendar().ordinal_month();
    let ids: Vec<String> = context.monuments().placed().iter().map(|monument| monument.id.clone()).collect();
    for id in ids {
        let Some(def) = configs.monument(&id) else {
            continue;
        };
        let (finished, index) = {
            let monuments = context.monuments_mut();
            let Some(monument) = monuments.get_mut(&id) else {
                continue;
            };
            let Some(index) = monument.stage_under_way() else {
                continue;
            };
            let (Some(stage_def), Some(stage)) = (def.stages.get(index), monument.stages.get_mut(index)) else {
                continue;
            };
            if !stage.has_materials(stage_def) || !(instant || stage.has_work(stage_def)) {
                continue;
            }
            stage.finished = Some(now);
            log::info!(log::channel!("monuments"), "{id}: stage '{}' finished.", stage_def.id);
            (monument.clone(), index)
        };
        show_stage(context.tile_map_mut(), &finished);
        super::on_stage_finished(context, &finished, index);
    }
}

// A guild standing, as the send reads it.
struct Guild {
    building: BuildingKindAndId,
    home: Cell,
    reach: i32,
    allowed: u32,
    specialty: &'static SpecialtyDef,
}

// Each ready guild with fewer specialists out than it may have, none of them setting out from its
// door (so they go one at a time, as walkers leave a building), sends one more to the first monument in its reach
// (in the order they were placed) that has work of its specialty, to the free spot on its site's
// edge nearest the guild that he has a way to.
fn send(context: &SimContextMut, out: &[SpecialistOut]) {
    let mut guilds: Vec<Guild> = Vec::new();
    context.world().for_each_building(BuildingKind::Guild, |building| {
        if let (Some(specialty), Some(home)) = (guild_specialty(context, building), building.road_link()) {
            guilds.push(Guild {
                building: building.kind_and_id(),
                home,
                reach: guild_reach(context, building),
                allowed: specialists_allowed(building),
                specialty,
            });
        }
        true
    });
    let mut sent: Vec<(Cell, Cell)> = Vec::new(); // (monument, spot) this step.
    for guild in &guilds {
        let mine = || out.iter().filter(|specialist| specialist.guild == guild.building);
        let at_door = |specialist: &&SpecialistOut| {
            specialist.state == UnitTaskBuildMonumentState::Going && specialist.cell == guild.home
        };
        if mine().count() as u32 >= guild.allowed || mine().any(|specialist| at_door(&specialist)) {
            continue;
        }
        let Some(unit_key) = guild.specialty.unit_key() else {
            continue;
        };
        let monuments: Vec<_> = context.monuments().placed().to_vec();
        for monument in &monuments {
            if !has_work_for(context, monument.cell, &guild.specialty.id) {
                continue;
            }
            let Some(area) = monument_building(context, monument).map(Building::cell_range) else {
                continue;
            };
            if cells_from_area(guild.home, area) > guild.reach {
                continue;
            }
            let taken: Vec<Cell> = out
                .iter()
                .filter(|specialist| specialist.monument == monument.cell)
                .map(|specialist| specialist.spot)
                .chain(sent.iter().filter(|(cell, _)| *cell == monument.cell).map(|(_, spot)| *spot))
                .collect();
            let Some(spot) = free_spot(context, area, guild.home, &taken) else {
                continue;
            };
            match Spawner::new(context).try_spawn_unit_with_config(guild.home, unit_key) {
                Ok(unit) => {
                    let shift_secs = GameConfigs::get().sim.monuments.shift_days * secs_per_day() as f32;
                    let task = UnitTaskBuildMonument::new(
                        guild.building,
                        guild.home,
                        monument.cell,
                        &guild.specialty.id,
                        spot,
                        shift_secs,
                    );
                    let task_id = context.task_manager_mut().new_task(task);
                    unit.assign_task(context.task_manager_mut(), task_id);
                    sent.push((monument.cell, spot));
                    log::info!(
                        log::channel!("monuments"),
                        "A specialist of {} ({}) goes to {} at {spot}.",
                        guild.home,
                        guild.specialty.id,
                        monument.id
                    );
                }
                Err(err) => {
                    log::warning!(
                        log::channel!("monuments"),
                        "A specialist couldn't come out at {}: {}",
                        guild.home,
                        err.message
                    );
                }
            }
            break;
        }
    }
}

// The free spot on the edge of the footprint `area` (the ring of cells round it) nearest `home`
// that a specialist can stand on and has a way to from `home`; the ring's order breaks ties.
fn free_spot(context: &SimContext, area: CellRange, home: Cell, taken: &[Cell]) -> Option<Cell> {
    let ring =
        CellRange { start: Cell::new(area.start.x - 1, area.start.y - 1), end: Cell::new(area.end.x + 1, area.end.y + 1) };
    let mut spots: Vec<Cell> = ring
        .iter()
        .filter(|cell| !area.contains(*cell) && !taken.contains(cell))
        .filter(|cell| {
            context.graph().node_kind(Node::new(*cell)).is_some_and(|kind| kind.intersects(SPECIALIST_NODE_KINDS))
        })
        .collect();
    spots.sort_by_key(|cell| cell.manhattan_distance(home));
    spots.into_iter().find(|spot| {
        *spot == home || matches!(context.find_path(SPECIALIST_NODE_KINDS, home, *spot), SearchResult::PathFound(_))
    })
}
