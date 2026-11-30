// Defence commands: the raids to come, on the map and logged, the walls, and units' health
// (sim::defence, docs/plans/defence.md).

use serde::Deserialize;
use serde_json::{Value, json};

use super::{CellParam, ObjectId, cell_json};
use crate::{
    automation::{CommandContext, CommandDef, CommandError, CommandResult, ParamDef, done, parse_params},
    building::BuildingKind,
    config::GameConfigs,
    defence::{militia, raids, towers},
    session::GameSession,
    sim::{
        defence::{
            Arrow,
            ArrowFrom,
            MapSide,
            MilitiaKind,
            RaidFrom,
            RaidKind,
            RaidLosses,
            RaidRecord,
            RaidUnderWay,
            ScheduledRaid,
            WallCondition,
        },
        resources::ResourceKind,
    },
    tile::wall,
    unit::task::{UnitTaskDefend, UnitTaskRaid, UnitTaskRaidBoat},
};

pub(super) const COMMANDS: &[CommandDef] = &[
    CommandDef {
        name: "defence.state",
        help: "The game's raids: whether they come at random (a custom game's Raids switch) and when the next \
               does (an ordinal month, and months from now); the raids scheduled (id, kind, from: a side or a \
               cell, size, enemy, arrives and warn_from as ordinal months, months_left, warnings_sent), those \
               under way (entry, size, spawned, fallen, left, secs, retreating, each raider: id, cell, state, \
               health, goal, victim, load, gold, retreating) and the log of those that ended (their losses: \
               walkers and militia killed, residents lost, buildings and houses destroyed, goods and gold taken; \
               repelled, palace_lost), how many the city survived and repelled, the walkers held under attack, \
               and the walls: their count, how many are damaged, and each piece (cell, tier, condition, strength, \
               damaged, repaired: the ordinal month a builder last mended it), and the gatehouses (the same, and \
               closed); the towers (cell, tier: the look of its walls, working, reload_secs, loosed, \
               hits, kills, range), the watchtowers \
               (cell, working, side) and the sides watched, the arrows in flight (from: a tower or an archer, \
               target, start and end in cells, secs, flight_secs, progress), how many raiders the minimap \
               tracks, and the garrisons and fortresses (cell, kind, ready, reach, spearmen and archers trained \
               and their caps, at_home, those out: id, kind, cell, health, state, foe; train_secs, rest_secs, \
               weapons in stock, fallen, loosed, hits, kills).",
        params: &[],
        run: cmd_state,
    },
    CommandDef {
        name: "defence.raid_now",
        help: "Brings a raid onto the map now: a scheduled one by its id, or a new one (from a side or a cell, \
               its size and kind, by land or by water). Its raiders come in one at a time from its entry; by \
               water, its boats (4 raiders each) come in at the open water on the map's edge on its side and \
               land them at the shore nearest what it goes for. Reports defence.state.",
        params: &[
            ParamDef { name: "raid", kind: "string", required: false, help: "A scheduled raid's id." },
            ParamDef { name: "from", kind: "string", required: false, help: "north, east, south, west, or [x, y]." },
            ParamDef { name: "size", kind: "int", required: false, help: "How many raiders (default 4)." },
            ParamDef { name: "kind", kind: "string", required: false, help: "raiders (default) or war_party." },
            ParamDef { name: "by_water", kind: "bool", required: false, help: "By water, in boats (default false)." },
        ],
        run: cmd_raid_now,
    },
    CommandDef {
        name: "defence.end_raid",
        help: "Ends the raids under way (or one by its id) at once: their raiders leave the map, and their records \
               go to the log with the losses so far. Reports defence.state.",
        params: &[ParamDef { name: "raid", kind: "string", required: false, help: "A raid under way's id." }],
        run: cmd_end_raid,
    },
    CommandDef {
        name: "defence.set",
        help: "Turn a custom game's random raids on or off (the next drawn afresh), move a scheduled raid to \
               arrive in N months (its warning as far ahead as before), set a unit's health (0 to its max), a \
               wall piece's condition (0 to its strength; 0 breaches it: a gap of bare dirt), or the spearmen \
               and archers a garrison or fortress has trained (up to its numbers; those out stay out). Reports \
               defence.state, with the unit's health and max if one was given.",
        params: &[
            ParamDef { name: "random_raids", kind: "bool", required: false, help: "Whether raids come at random." },
            ParamDef { name: "raid", kind: "string", required: false, help: "A scheduled raid's id. Needs months." },
            ParamDef { name: "months", kind: "int", required: false, help: "Months from now it arrives in, 0 or more." },
            ParamDef { name: "unit", kind: "string", required: false, help: "A unit's id. Needs health." },
            ParamDef { name: "health", kind: "int", required: false, help: "Its health, 0 to its max." },
            ParamDef { name: "cell", kind: "cell", required: false, help: "A wall piece's cell. Needs condition." },
            ParamDef { name: "condition", kind: "number", required: false, help: "Its condition, 0 to its strength." },
            ParamDef {
                name: "garrison",
                kind: "cell",
                required: false,
                help: "A garrison's or fortress's cell (any of its cells). With spearmen and/or archers.",
            },
            ParamDef { name: "spearmen", kind: "int", required: false, help: "Its spearmen trained, 0 to its number." },
            ParamDef { name: "archers", kind: "int", required: false, help: "Its archers trained, 0 to its number." },
        ],
        run: cmd_set,
    },
];

fn now_month(context: &CommandContext) -> u32 {
    context.session.sim().calendar().ordinal_month()
}

fn from_json(from: RaidFrom) -> Value {
    match from {
        RaidFrom::Side(side) => json!(side.name()),
        RaidFrom::Cell([x, y]) => json!([x, y]),
    }
}

fn losses_json(losses: &RaidLosses) -> Value {
    let goods: serde_json::Map<String, Value> = crate::sim::resources::ResourceKind::all()
        .iter()
        .filter(|good| losses.goods_taken[good.index()] != 0)
        .map(|good| (good.name().to_string(), json!(losses.goods_taken[good.index()])))
        .collect();
    json!({
        "walkers_killed": losses.walkers_killed,
        "militia_killed": losses.militia_killed,
        "residents_lost": losses.residents_lost,
        "buildings_destroyed": losses.buildings_destroyed,
        "houses_destroyed": losses.houses_destroyed,
        "goods_taken": goods,
        "gold_taken": losses.gold_taken,
    })
}

fn scheduled_json(raid: &ScheduledRaid, now: u32) -> Value {
    json!({
        "id": raid.id,
        "kind": raid.kind.name(),
        "from": from_json(raid.from),
        "size": raid.size,
        "enemy": raid.enemy,
        "arrives": raid.arrives,
        "warn_from": raid.warn_from,
        "months_left": raid.months_left(now),
        "warnings_sent": raid.warnings_sent,
    })
}

fn under_way_json(session: &GameSession, raid: &RaidUnderWay) -> Value {
    let raiders: Vec<Value> = raid
        .raiders
        .iter()
        .filter_map(|id| {
            let unit = session.world().find_unit(*id)?;
            let task = unit.current_task_as::<UnitTaskRaid>(session.sim().task_manager())?;
            Some(json!({
                "id": ObjectId::Unit(*id).to_json(),
                "cell": cell_json(unit.cell()),
                "health": unit.health(),
                "state": format!("{:?}", task.state),
                "goal": task.goal.map(|goal| format!("{goal:?}")),
                "victim": task.victim.map(|victim| ObjectId::Unit(victim).to_json()),
                "load": task.load,
                "load_kind": task.load_kind.map(|good| good.name().to_string()),
                "gold": task.gold,
                "retreating": task.retreating,
            }))
        })
        .collect();
    json!({
        "id": raid.id,
        "kind": raid.kind.name(),
        "enemy": raid.enemy,
        "entry": cell_json(raid.entry),
        "size": raid.size,
        "arrived": raid.arrived,
        "spawned": raid.spawned,
        "raiders": raiders,
        "fallen": raid.fallen,
        "left": raid.left,
        "secs": raid.secs,
        "retreating": raid.retreating,
        "losses": losses_json(&raid.losses),
        "palace_lost": raid.palace_lost,
        "by_water": raid.by_water,
        "launched": raid.launched,
        "boats_sunk": raid.boats_sunk,
        "boats": raid.boats.iter().map(|boat| boat_json(session, boat)).collect::<Vec<_>>(),
    })
}

// A naval raid's boat: its unit, where it is, its health, the raiders aboard, and its landing.
fn boat_json(session: &GameSession, boat: &crate::sim::defence::RaidBoat) -> Value {
    let unit = session.world().find_unit(boat.unit);
    let task = unit.and_then(|unit| unit.current_task_as::<UnitTaskRaidBoat>(session.sim().task_manager()));
    json!({
        "id": ObjectId::Unit(boat.unit).to_json(),
        "cell": unit.map(|unit| cell_json(unit.cell())),
        "health": unit.map(|unit| unit.health()),
        "aboard": boat.aboard,
        "landed": boat.landed,
        "state": task.map(|task| format!("{:?}", task.state)),
        "landing": task.and_then(|task| task.landing).map(cell_json),
        "shore": task.and_then(|task| task.shore).map(cell_json),
    })
}

fn record_json(raid: &RaidRecord) -> Value {
    json!({
        "id": raid.id,
        "kind": raid.kind.name(),
        "by_water": raid.by_water,
        "boats_sunk": raid.boats_sunk,
        "size": raid.size,
        "arrived": raid.arrived,
        "ended": raid.ended,
        "fallen": raid.fallen,
        "losses": losses_json(&raid.losses),
        "repelled": raid.repelled(),
        "palace_lost": raid.palace_lost,
    })
}

fn wall_json(wall: &WallCondition) -> Value {
    let rules = &GameConfigs::get().sim.defence;
    json!({
        "cell": cell_json(wall.cell),
        "tier": wall.tier.name(),
        "condition": wall.condition,
        "strength": wall.strength(rules),
        "damaged": wall.is_damaged(rules),
        "repaired": wall.repaired,
    })
}

fn gate_json(session: &GameSession, wall: &WallCondition) -> Value {
    let mut value = wall_json(wall);
    value["closed"] = json!(
        session
            .tile_map()
            .try_tile_from_layer(wall.cell, crate::tile::TileMapLayerKind::Objects)
            .is_some_and(|tile| tile.has_flags(crate::tile::TileFlags::GateClosed))
    );
    value
}

fn state_json(context: &CommandContext) -> Value {
    let now = now_month(context);
    let session = &*context.session;
    let defence = session.sim().defence();
    let rules = &GameConfigs::get().sim.defence;
    let (gates, pieces): (Vec<&WallCondition>, Vec<&WallCondition>) =
        defence.walls().iter().partition(|wall| wall::is_gatehouse(session.tile_map(), wall.cell));
    json!({
        "now": now,
        "random_raids": defence.random_raids(),
        "next_random_raid": defence.next_random_raid(),
        "months_to_next_random_raid": defence.next_random_raid().map(|month| month.saturating_sub(now)),
        "scheduled": defence.scheduled().iter().map(|raid| scheduled_json(raid, now)).collect::<Vec<_>>(),
        "under_way": defence.under_way().iter().map(|raid| under_way_json(session, raid)).collect::<Vec<_>>(),
        "held": defence.held().iter().map(|id| ObjectId::Unit(*id).to_json()).collect::<Vec<_>>(),
        "log": defence.log().iter().map(record_json).collect::<Vec<_>>(),
        "survived": defence.survived(),
        "repelled": defence.repelled(),
        "walls": {
            "count": pieces.len(),
            "damaged": pieces.iter().filter(|wall| wall.is_damaged(rules)).count(),
            "pieces": pieces.iter().map(|wall| wall_json(wall)).collect::<Vec<_>>(),
        },
        "gates": gates.iter().map(|wall| gate_json(session, wall)).collect::<Vec<_>>(),
        "towers": towers_json(session),
        "watchtowers": watchtowers_json(session),
        "watched": watched_json(session),
        "arrows": defence.arrows().iter().map(arrow_json).collect::<Vec<_>>(),
        "tracks": defence.tracks().len(),
        "garrisons": garrisons_json(session),
    })
}

// The garrisons and fortresses: their militia trained and at home, those out on the map, their
// numbers, training, weapons in stock and tally.
fn garrisons_json(session: &GameSession) -> Vec<Value> {
    let rules = &GameConfigs::get().sim.defence;
    let defence = session.sim().defence();
    let tasks = session.sim().task_manager();
    let mut garrisons = Vec::new();
    session.world().for_each_building(militia::GARRISON_BUILDINGS, |building| {
        let cell = building.base_cell();
        let state = defence.garrison_at(cell);
        let (spearmen_cap, archers_cap) = militia::caps(building.kind(), rules);
        let out: Vec<Value> = state
            .map(|state| state.out.as_slice())
            .unwrap_or_default()
            .iter()
            .map(|militia| {
                let unit = session.world().find_unit(militia.unit);
                let task = unit.and_then(|unit| unit.current_task_as::<UnitTaskDefend>(tasks));
                json!({
                    "id": ObjectId::Unit(militia.unit).to_json(),
                    "kind": militia.kind.name(),
                    "cell": unit.map(|unit| cell_json(unit.cell())),
                    "health": unit.map(|unit| unit.health()),
                    "state": task.map(|task| format!("{:?}", task.state)),
                    "foe": task.and_then(|task| task.foe).map(|foe| ObjectId::Unit(foe).to_json()),
                })
            })
            .collect();
        garrisons.push(json!({
            "cell": cell_json(cell),
            "kind": if building.is(BuildingKind::Fortress) { "fortress" } else { "garrison" },
            "ready": !building.is_under_construction()
                && !building.is_burning()
                && !building.is_paused()
                && building.has_min_required_workers(),
            "reach": crate::building::config::BuildingConfigs::get().find_service_config(building.kind()).effect_radius,
            "spearmen": state.map_or(0, |state| state.spearmen),
            "archers": state.map_or(0, |state| state.archers),
            "spearmen_cap": spearmen_cap,
            "archers_cap": archers_cap,
            "at_home": state.map_or(0, |state| state.at_home(MilitiaKind::Spearman) + state.at_home(MilitiaKind::Archer)),
            "out": out,
            "train_secs": state.map_or(0.0, |state| state.train_secs),
            "rest_secs": state.map_or(0.0, |state| state.rest_secs),
            "weapons": building.available_resources(ResourceKind::Weapons),
            "fallen": state.map_or(0, |state| state.fallen),
            "loosed": state.map_or(0, |state| state.loosed),
            "hits": state.map_or(0, |state| state.hits),
            "kills": state.map_or(0, |state| state.kills),
        }));
        true
    });
    garrisons
}

fn towers_json(session: &GameSession) -> Vec<Value> {
    let rules = &GameConfigs::get().sim.defence;
    let defence = session.sim().defence();
    let mut towers = Vec::new();
    session.world().for_each_building(BuildingKind::Tower, |tower| {
        let cell = tower.base_cell();
        let state = defence.tower_at(cell);
        towers.push(json!({
            "cell": cell_json(cell),
            "tier": wall::tower_tier(session.tile_map(), cell).map(|tier| tier.name()),
            "working": tower.is_operational(),
            "reload_secs": state.map(|state| state.reload_secs),
            "loosed": state.map_or(0, |state| state.loosed),
            "hits": state.map_or(0, |state| state.hits),
            "kills": state.map_or(0, |state| state.kills),
            "range": rules.tower_range_cells,
        }));
        true
    });
    towers
}

fn watchtowers_json(session: &GameSession) -> Vec<Value> {
    let mut watchtowers = Vec::new();
    session.world().for_each_building(BuildingKind::Watchtower, |watchtower| {
        let cell = watchtower.base_cell();
        watchtowers.push(json!({
            "cell": cell_json(cell),
            "working": watchtower.is_operational(),
            "side": towers::side_of(session.tile_map(), cell).name(),
        }));
        true
    });
    watchtowers
}

// The sides a working watchtower watches, in the order north, east, south, west.
fn watched_json(session: &GameSession) -> Vec<&'static str> {
    let mut sides = Vec::new();
    session.world().for_each_building(BuildingKind::Watchtower, |watchtower| {
        if watchtower.is_operational() {
            sides.push(towers::side_of(session.tile_map(), watchtower.base_cell()));
        }
        true
    });
    MapSide::ALL.into_iter().filter(|side| sides.contains(side)).map(MapSide::name).collect()
}

fn arrow_json(arrow: &Arrow) -> Value {
    let from = match arrow.from {
        ArrowFrom::Tower(cell) => json!({"tower": cell_json(cell)}),
        ArrowFrom::Archer { garrison, unit } => {
            json!({"archer": ObjectId::Unit(unit).to_json(), "garrison": cell_json(garrison)})
        }
    };
    json!({
        "from": from,
        "target": ObjectId::Unit(arrow.target).to_json(),
        "start": arrow.start,
        "end": arrow.end,
        "start_px": arrow.start_px,
        "end_px": arrow.end_px,
        "secs": arrow.secs,
        "flight_secs": arrow.flight_secs,
        "progress": arrow.progress(),
        "damage": arrow.damage,
    })
}

fn cmd_state(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {}

    let _: Params = parse_params(params)?;
    context.require_map()?;
    done(state_json(context))
}

fn cmd_set(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        random_raids: Option<bool>,
        raid: Option<String>,
        months: Option<u32>,
        unit: Option<String>,
        health: Option<u16>,
        cell: Option<CellParam>,
        condition: Option<f32>,
        garrison: Option<CellParam>,
        spearmen: Option<u32>,
        archers: Option<u32>,
    }

    let params: Params = parse_params(params)?;
    context.require_map()?;

    // Validate everything before changing anything.
    if params.raid.is_some() != params.months.is_some() {
        return Err(CommandError::invalid_params("raid and months go together."));
    }
    if let Some(id) = &params.raid
        && !context.session.sim().defence().scheduled().iter().any(|raid| raid.id == *id)
    {
        return Err(CommandError::not_found(format!("No raid '{id}' is scheduled.")));
    }
    if params.unit.is_some() != params.health.is_some() {
        return Err(CommandError::invalid_params("unit and health go together."));
    }
    let unit = match &params.unit {
        Some(id) => {
            let ObjectId::Unit(unit_id) = ObjectId::parse(id)? else {
                return Err(CommandError::invalid_params(format!("'{id}' isn't a unit's id.")));
            };
            let Some(unit) = context.session.world().find_unit(unit_id) else {
                return Err(CommandError::not_found(format!("No unit with id '{id}'.")));
            };
            let health = params.health.unwrap_or_default();
            if health > unit.max_health() {
                return Err(CommandError::invalid_params(format!(
                    "health must be from 0 to {}, got {health}.",
                    unit.max_health()
                )));
            }
            Some((unit_id, health))
        }
        None => None,
    };
    if params.cell.is_some() != params.condition.is_some() {
        return Err(CommandError::invalid_params("cell and condition go together."));
    }
    let wall = match (&params.cell, params.condition) {
        (Some(cell), Some(condition)) => {
            let cell = cell.0;
            context.require_cell_in_map(cell)?;
            let Some(wall) = context.session.sim().defence().wall_at(cell) else {
                return Err(CommandError::not_found(format!("No wall piece at {cell}.")));
            };
            let strength = wall.strength(&GameConfigs::get().sim.defence);
            if !(0.0..=strength).contains(&condition) {
                return Err(CommandError::invalid_params(format!(
                    "condition must be from 0 to {strength}, got {condition}."
                )));
            }
            Some((cell, condition))
        }
        _ => None,
    };

    if params.garrison.is_some() != (params.spearmen.is_some() || params.archers.is_some()) {
        return Err(CommandError::invalid_params("garrison goes with spearmen and/or archers."));
    }
    let garrison = match &params.garrison {
        Some(cell) => {
            let cell = cell.0;
            context.require_cell_in_map(cell)?;
            let Some(building) = context
                .session
                .world()
                .find_building_for_cell(cell, context.session.tile_map())
                .filter(|building| building.is(militia::GARRISON_BUILDINGS))
            else {
                return Err(CommandError::not_found(format!("No garrison or fortress at {cell}.")));
            };
            let (spearmen_cap, archers_cap) = militia::caps(building.kind(), &GameConfigs::get().sim.defence);
            for (name, count, cap) in [("spearmen", params.spearmen, spearmen_cap), ("archers", params.archers, archers_cap)]
            {
                if let Some(count) = count
                    && count > cap
                {
                    return Err(CommandError::invalid_params(format!("{name} must be from 0 to {cap}, got {count}.")));
                }
            }
            Some(building.base_cell())
        }
        None => None,
    };

    let now = now_month(context);
    let rules = &GameConfigs::get().sim.defence;
    if let Some(cell) = garrison {
        let state = context.session.sim_mut().defence_mut().garrison_mut(cell);
        if let Some(count) = params.spearmen {
            state.spearmen = count;
        }
        if let Some(count) = params.archers {
            state.archers = count;
        }
    }
    if let Some(on) = params.random_raids {
        context.session.sim_mut().set_random_raids(on, now, rules);
    }
    if let (Some(id), Some(months)) = (&params.raid, params.months) {
        context.session.sim_mut().defence_mut().set_raid_arrival(id, now + months);
    }
    if let Some((cell, condition)) = wall {
        let delta_time_secs = context.engine.frame_clock().delta_time();
        context.session.with_sim_context(delta_time_secs, |sim_context| {
            crate::defence::set_wall_condition(sim_context, cell, condition);
        });
    }
    let mut unit_json = None;
    if let Some((unit_id, health)) = unit {
        let unit = context.session.world_mut().find_unit_mut(unit_id).expect("found above");
        unit.set_health(health);
        unit_json = Some(json!({ "health": unit.health(), "max_health": unit.max_health() }));
        let is_boat = unit.is(crate::unit::config::UnitConfigKey::RaiderBoat);
        if health == 0 && !is_boat {
            // It falls: a raider lies where it fell; one of the city's walkers is a resident lost. (A
            // raiders' boat sinks on the next world step: crate::defence::naval.)
            let delta_time_secs = context.engine.frame_clock().delta_time();
            context.session.with_sim_context(delta_time_secs, |sim_context| raids::fall(sim_context, unit_id, None));
        }
    }
    let mut reply = state_json(context);
    if let Some(unit) = unit_json {
        reply["unit"] = unit;
    }
    done(reply)
}

fn cmd_raid_now(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        raid: Option<String>,
        from: Option<RaidFrom>,
        size: Option<u32>,
        kind: Option<RaidKind>,
        by_water: Option<bool>,
    }

    let params: Params = parse_params(params)?;
    context.require_map()?;
    let now = now_month(context);
    let raid = match &params.raid {
        Some(id) => {
            if params.from.is_some() || params.size.is_some() || params.kind.is_some() || params.by_water.is_some() {
                return Err(CommandError::invalid_params("A scheduled raid comes as it is: no from, size or kind."));
            }
            let defence = context.session.sim_mut().defence_mut();
            let Some(index) = defence.scheduled().iter().position(|raid| raid.id == *id) else {
                return Err(CommandError::not_found(format!("No raid '{id}' is scheduled.")));
            };
            defence.scheduled_mut().remove(index)
        }
        None => {
            let size = params.size.unwrap_or(4);
            if size == 0 {
                return Err(CommandError::invalid_params("size must be 1 or more."));
            }
            if let Some(RaidFrom::Cell([x, y])) = params.from {
                context.require_cell_in_map(common::coords::Cell::new(x, y))?;
            }
            let count = context.session.sim().defence().log().len() + context.session.sim().defence().under_way().len();
            ScheduledRaid {
                id: format!("raid_now_{}", count + 1),
                kind: params.kind.unwrap_or_default(),
                from: params.from.unwrap_or(RaidFrom::Side(MapSide::North)),
                by_water: params.by_water.unwrap_or(false),
                size,
                enemy: None,
                arrives: now,
                warn_from: now,
                warnings_sent: 0,
            }
        }
    };
    if raids::entry_cell(context.session.tile_map(), raid.from).is_none() {
        return Err(CommandError::failed(format!("Raid '{}' has nowhere to come in.", raid.id)));
    }
    if raid.by_water {
        let delta_time_secs = context.engine.frame_clock().delta_time();
        let entry = context
            .session
            .with_sim_context(delta_time_secs, |sim_context| crate::defence::naval::boat_entry(sim_context, raid.from));
        if entry.is_none() {
            return Err(CommandError::failed(format!(
                "Raid '{}' finds no open water at the map's edge to come in by.",
                raid.id
            )));
        }
    }
    let delta_time_secs = context.engine.frame_clock().delta_time();
    context.session.with_sim_context(delta_time_secs, |sim_context| raids::arrive(sim_context, &raid, now));
    done(state_json(context))
}

fn cmd_end_raid(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        raid: Option<String>,
    }

    let params: Params = parse_params(params)?;
    context.require_map()?;
    if let Some(id) = &params.raid
        && !context.session.sim().defence().under_way().iter().any(|raid| raid.id == *id)
    {
        return Err(CommandError::not_found(format!("No raid '{id}' is under way.")));
    }
    let now = now_month(context);
    let delta_time_secs = context.engine.frame_clock().delta_time();
    context.session.with_sim_context(delta_time_secs, |sim_context| {
        raids::end_raids_now(sim_context, params.raid.as_deref(), now);
    });
    done(state_json(context))
}
