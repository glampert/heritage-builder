// Garrisons, fortresses and their militia (docs/plans/defence.md, §5; Phase 4).
//
// A garrison (BuildingKind::Garrison) trains spearmen, a fortress (BuildingKind::Fortress) spearmen
// and archers, up to their numbers (DefenceRules), one every `militia_train_secs` while it's
// finished, staffed and not burning, each taking a weapon from its stock (decision Q2: its runner
// fetches weapons from the storage yards, as a market's fetches its goods). Its militia are a count
// in CityDefence's GarrisonState, at home until a raider stands within its reach (its effect radius
// around its footprint) that they can get at: then all those at home come out at its road link,
// each with unit::task::UnitTaskDefend, which takes them to the nearest raider in reach and home
// again once none is left; they go back in (the count kept) and rest a moment before they'd come
// out again. A militiaman who falls (a raider's strikes: crate::defence::raids) is a resident lost
// and his garrison's worker (decision Q16, as any walker), and one fewer trained: it trains another
// with its next weapon.
//
// The fighting is here, on each world step, after the commands and before the towers and the
// raiders act: a spearman next to his foe strikes it (his unit config's damage, every `strike_secs`;
// decision Q1), an archer with a raider within his bow's range looses an arrow at it (§4a, as a
// tower's: crate::defence::towers). The defenders strike first in a step, so when a spearman and a
// raider strike in the same step the raider struck down doesn't strike back: a settled order, no RNG
// (Q1's "who strikes first" needs none). Raiders turn on militia as on any of the city's walkers,
// and on one who comes up beside them while they loot or break a wall.

use common::coords::{Cell, CellRange};
use engine::log;

use crate::{
    building::{Building, BuildingKind, BuildingKindAndId, config::BuildingConfigs},
    config::{DefenceRules, GameConfigs},
    sim::{
        SimContextMut,
        defence::{ArrowFrom, MilitiaKind, MilitiaOut},
        resources::ResourceKind,
    },
    tile::elevation::LEVEL_STEP_PX,
    unit::{
        UnitId,
        config::UnitConfigKey,
        task::{MILITIA_NODE_KINDS, UnitTaskDefend, UnitTaskDefendState, cells_from_area, in_bow_range, within},
    },
    world::object::{GameObject, Spawner},
};

// The buildings that train militia.
pub const GARRISON_BUILDINGS: BuildingKind = BuildingKind::Garrison.union(BuildingKind::Fortress);

// A garrison standing, as the step reads it.
struct Garrison {
    building: BuildingKindAndId,
    cell: Cell,
    area: CellRange,
    reach: i32,
    // Finished, staffed and not burning: it trains, and its militia come out.
    ready: bool,
    // Where its militia come out and go back in.
    home: Option<Cell>,
    spearmen_cap: u32,
    archers_cap: u32,
}

// The spearmen and archers a garrison or fortress trains at most.
pub fn caps(kind: BuildingKind, rules: &DefenceRules) -> (u32, u32) {
    if kind.intersects(BuildingKind::Fortress) {
        (rules.fortress_spearmen, rules.fortress_archers)
    } else {
        (rules.garrison_spearmen, 0)
    }
}

// The unit config of a militiaman of `kind`.
pub fn unit_config_key(kind: MilitiaKind) -> UnitConfigKey {
    match kind {
        MilitiaKind::Spearman => UnitConfigKey::Militia,
        MilitiaKind::Archer => UnitConfigKey::Archer,
    }
}

// Whether the unit is a militiaman (a spearman or an archer).
#[inline]
// Whether a garrison or fortress can train and send out its militia: finished, staffed, not paused
// and not burning. Unlike Building::is_operational it needs no weapons in stock: the militia it has
// trained defend without them (Security's `defence`, the Defence lens).
pub fn is_ready(building: &Building) -> bool {
    !building.is_under_construction()
        && !building.is_burning()
        && !building.is_paused()
        && building.has_min_required_workers()
}

pub fn is_militia_key(key: UnitConfigKey) -> bool {
    matches!(key, UnitConfigKey::Militia | UnitConfigKey::Archer)
}

// A world step: the garrisons' records follow the garrisons standing, their militia come home,
// train, come out to raiders in reach, and fight.
pub fn step(context: &SimContextMut, delta_time_secs: f32) {
    let rules = &GameConfigs::get().sim.defence;
    let mut garrisons: Vec<Garrison> = Vec::new();
    context.world().for_each_building(GARRISON_BUILDINGS, |building| {
        let config = BuildingConfigs::get().find_service_config(building.kind());
        let (spearmen_cap, archers_cap) = caps(building.kind(), rules);
        garrisons.push(Garrison {
            building: building.kind_and_id(),
            cell: building.base_cell(),
            area: building.cell_range(),
            reach: config.effect_radius,
            ready: is_ready(building),
            home: building.road_link(),
            spearmen_cap,
            archers_cap,
        });
        true
    });
    if garrisons.is_empty() && context.defence().garrisons().is_empty() {
        return;
    }
    let cells: Vec<Cell> = garrisons.iter().map(|garrison| garrison.cell).collect();
    context.defence_mut().retain_garrisons(&cells);

    for garrison in &garrisons {
        come_home(context, garrison.cell, delta_time_secs, rules);
        train(context, garrison, delta_time_secs, rules);
    }
    if !context.defence().under_way().is_empty() {
        for garrison in &garrisons {
            sally(context, garrison);
        }
    }
    fight(context, delta_time_secs, rules);
}

// Its militia who went back in leave the list of those out (still counted), and it rests a moment
// before they'd come out again.
fn come_home(context: &SimContextMut, cell: Cell, delta_time_secs: f32, rules: &DefenceRules) {
    let Some(state) = context.defence().garrison_at(cell) else {
        return;
    };
    let back: Vec<UnitId> =
        state.out.iter().map(|militia| militia.unit).filter(|unit| context.find_unit(*unit).is_none()).collect();
    let state = context.defence_mut().garrison_mut(cell);
    state.rest_secs = (state.rest_secs - delta_time_secs).max(0.0);
    if !back.is_empty() {
        state.out.retain(|militia| !back.contains(&militia.unit));
        state.rest_secs = rules.militia_rest_secs;
    }
}

// One more trained every `militia_train_secs` while it's ready, up to its numbers, each taking a
// weapon from its stock (it waits, its time full, while it has none).
fn train(context: &SimContextMut, garrison: &Garrison, delta_time_secs: f32, rules: &DefenceRules) {
    let state = context.defence_mut().garrison_mut(garrison.cell);
    let full = state.spearmen >= garrison.spearmen_cap && state.archers >= garrison.archers_cap;
    if !garrison.ready || full {
        state.train_secs = 0.0;
        return;
    }
    state.train_secs = (state.train_secs + delta_time_secs).min(rules.militia_train_secs);
    if state.train_secs < rules.militia_train_secs {
        return;
    }
    let Some(building) = context.find_building_mut(garrison.building.kind, garrison.building.id) else {
        return;
    };
    if building.remove_resources(ResourceKind::Weapons, 1) == 0 {
        return;
    }
    // Spearmen and archers in turn, spearmen first, until each is full.
    let kind = if state.spearmen < garrison.spearmen_cap
        && (state.archers >= garrison.archers_cap || state.spearmen <= state.archers)
    {
        MilitiaKind::Spearman
    } else {
        MilitiaKind::Archer
    };
    *state.trained_mut(kind) += 1;
    state.train_secs = 0.0;
    log::info!(
        log::channel!("defence"),
        "The {} at {} trained a {} ({} spearmen, {} archers).",
        building.notice_name().to_lowercase(),
        garrison.cell,
        kind.name(),
        state.spearmen,
        state.archers
    );
}

// Its militia at home come out to a raider in its reach they can get at: one they find a way to
// from its road link, or (archers) one within a bow's range of it.
fn sally(context: &SimContextMut, garrison: &Garrison) {
    let Some(home) = garrison.home.filter(|_| garrison.ready) else {
        return;
    };
    let Some(state) = context.defence().garrison_at(garrison.cell) else {
        return;
    };
    let (spearmen, archers) = (state.at_home(MilitiaKind::Spearman), state.at_home(MilitiaKind::Archer));
    if spearmen + archers == 0 || state.rest_secs > 0.0 {
        return;
    }
    let mut foes: Vec<Cell> = Vec::new();
    for raid in context.defence().under_way() {
        for &id in &raid.raiders {
            if let Some(raider) = context.find_unit(id).filter(|unit| unit.health() > 0)
                && cells_from_area(raider.cell(), garrison.area) <= garrison.reach
            {
                foes.push(raider.cell());
            }
        }
    }
    if foes.is_empty() {
        return;
    }
    let max = garrison.reach * 2 + 4;
    let way = matches!(
        context.find_path_next_to(MILITIA_NODE_KINDS, home, Some(max), |cell| foes.contains(&cell)),
        crate::pathfind::SearchResult::PathFound(_)
    );
    let in_range = archers != 0 && foes.iter().any(|foe| in_bow_range(home, *foe));
    if !way && !in_range {
        return;
    }

    let mut came_out = 0;
    for (kind, count) in [(MilitiaKind::Spearman, spearmen), (MilitiaKind::Archer, archers)] {
        for _ in 0..count {
            match Spawner::new(context).try_spawn_unit_with_config(home, unit_config_key(kind)) {
                Ok(unit) => {
                    let task =
                        UnitTaskDefend::new(garrison.building, garrison.cell, garrison.area, garrison.reach, home, kind);
                    let task_id = context.task_manager_mut().new_task(task);
                    unit.assign_task(context.task_manager_mut(), task_id);
                    let id = unit.id();
                    context.defence_mut().garrison_mut(garrison.cell).out.push(MilitiaOut { unit: id, kind });
                    came_out += 1;
                }
                Err(err) => {
                    log::warning!(log::channel!("defence"), "A militiaman couldn't come out at {home}: {}", err.message);
                    break;
                }
            }
        }
    }
    if came_out != 0 {
        log::info!(log::channel!("defence"), "The militia of {} come out at {home}: {came_out}.", garrison.cell);
    }
}

// The militia out on the map strike and shoot: a spearman his foe next to him (else the nearest
// raider next to him), an archer his foe within his bow's range (else the nearest raider in it),
// while they're engaged with it, or held where they stand by a raider attacking them.
fn fight(context: &SimContextMut, delta_time_secs: f32, rules: &DefenceRules) {
    let out: Vec<(Cell, MilitiaOut)> = context
        .defence()
        .garrisons()
        .iter()
        .flat_map(|garrison| garrison.out.iter().map(move |militia| (garrison.cell, *militia)))
        .collect();
    if out.is_empty() {
        return;
    }
    // The raiders standing, where they stand; one struck down is taken off.
    let mut raiders: Vec<(UnitId, Cell)> = Vec::new();
    for raid in context.defence().under_way() {
        for &id in &raid.raiders {
            if let Some(raider) = context.find_unit(id).filter(|unit| unit.health() > 0) {
                raiders.push((id, raider.cell()));
            }
        }
    }

    for (garrison, militia) in out {
        let Some(unit) = context.find_unit_mut(militia.unit).filter(|unit| unit.health() > 0) else {
            continue;
        };
        let held = context.defence().is_held(militia.unit);
        let here = unit.cell();
        let Some(task) = unit.current_task_as_mut::<UnitTaskDefend>(context.task_manager_mut()) else {
            continue;
        };
        let engaged = held || matches!(task.state, UnitTaskDefendState::Fighting | UnitTaskDefendState::Shooting);
        let close_enough = |at: Cell| match militia.kind {
            MilitiaKind::Spearman => within(here, at, 1),
            MilitiaKind::Archer => in_bow_range(here, at),
        };
        // His foe if he's close enough to it, else the nearest raider he is.
        let foe = task.foe.and_then(|foe| raiders.iter().copied().find(|(id, at)| *id == foe && close_enough(*at))).or_else(
            || {
                raiders
                    .iter()
                    .copied()
                    .filter(|(_, at)| close_enough(*at))
                    .min_by_key(|(_, at)| (at.x - here.x).abs().max((at.y - here.y).abs()))
            },
        );

        match militia.kind {
            MilitiaKind::Spearman => {
                let Some((foe, foe_cell)) = foe.filter(|_| engaged) else {
                    task.strike_timer = 0.0;
                    continue;
                };
                let every = unit.config().strike_secs.max(0.1);
                task.strike_timer += delta_time_secs;
                if task.strike_timer < every {
                    continue;
                }
                task.strike_timer -= every;
                task.foe = Some(foe);
                let damage = unit.config().damage.max(1);
                unit.strike_toward(context, foe_cell);
                let Some(raider) = context.find_unit_mut(foe) else {
                    continue;
                };
                let health = raider.health().saturating_sub(damage);
                raider.set_health(health);
                let state = context.defence_mut().garrison_mut(garrison);
                state.hits += 1;
                if health == 0 {
                    state.kills += 1;
                    raiders.retain(|(id, _)| *id != foe);
                    log::info!(log::channel!("defence"), "A spearman of {garrison} brought down a raider at {foe_cell}.");
                }
            }
            MilitiaKind::Archer => {
                task.strike_timer = (task.strike_timer + delta_time_secs).min(rules.archer_fire_secs);
                if !engaged || task.strike_timer < rules.archer_fire_secs {
                    continue;
                }
                let Some((foe, foe_cell)) = foe else {
                    continue;
                };
                let start = unit.position(context);
                let start_px = context.tile_map().elevation().surface_height(start) * LEVEL_STEP_PX + rules.archer_top_px;
                let from = ArrowFrom::Archer { garrison, unit: militia.unit };
                if super::towers::loose(context, from, start, start_px, foe, rules.archer_damage, rules) {
                    task.strike_timer = 0.0;
                    task.foe = Some(foe);
                    unit.shoot_toward(context, foe_cell);
                    context.defence_mut().garrison_mut(garrison).loosed += 1;
                }
            }
        }
    }
}
