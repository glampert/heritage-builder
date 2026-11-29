// Defence commands: the raids to come, on the map and logged, the walls, and units' health
// (sim::defence, docs/plans/defence.md).

use serde::Deserialize;
use serde_json::{Value, json};

use super::{CellParam, ObjectId, cell_json};
use crate::{
    automation::{CommandContext, CommandDef, CommandError, CommandResult, ParamDef, done, parse_params},
    building::BuildingKind,
    config::GameConfigs,
    defence::{raids, towers},
    session::GameSession,
    sim::defence::{
        Arrow,
        ArrowFrom,
        MapSide,
        RaidFrom,
        RaidKind,
        RaidLosses,
        RaidRecord,
        RaidUnderWay,
        ScheduledRaid,
        WallCondition,
    },
    tile::wall,
    unit::task::UnitTaskRaid,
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
               (cell, working, side) and the sides watched, the arrows in flight (from, target, start and end \
               in cells, secs, flight_secs, progress) and how many raiders the minimap tracks.",
        params: &[],
        run: cmd_state,
    },
    CommandDef {
        name: "defence.raid_now",
        help: "Brings a raid onto the map now: a scheduled one by its id, or a new one (from a side or a cell, \
               its size and kind). Its raiders come in one at a time from its entry. Reports defence.state.",
        params: &[
            ParamDef { name: "raid", kind: "string", required: false, help: "A scheduled raid's id." },
            ParamDef { name: "from", kind: "string", required: false, help: "north, east, south, west, or [x, y]." },
            ParamDef { name: "size", kind: "int", required: false, help: "How many raiders (default 4)." },
            ParamDef { name: "kind", kind: "string", required: false, help: "raiders (default) or war_party." },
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
               arrive in N months (its warning as far ahead as before), set a unit's health (0 to its max), or a \
               wall piece's condition (0 to its strength; 0 breaches it: a gap of bare dirt). Reports \
               defence.state, with the unit's health and max if one was given.",
        params: &[
            ParamDef { name: "random_raids", kind: "bool", required: false, help: "Whether raids come at random." },
            ParamDef { name: "raid", kind: "string", required: false, help: "A scheduled raid's id. Needs months." },
            ParamDef { name: "months", kind: "int", required: false, help: "Months from now it arrives in, 0 or more." },
            ParamDef { name: "unit", kind: "string", required: false, help: "A unit's id. Needs health." },
            ParamDef { name: "health", kind: "int", required: false, help: "Its health, 0 to its max." },
            ParamDef { name: "cell", kind: "cell", required: false, help: "A wall piece's cell. Needs condition." },
            ParamDef { name: "condition", kind: "number", required: false, help: "Its condition, 0 to its strength." },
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
    })
}

fn record_json(raid: &RaidRecord) -> Value {
    json!({
        "id": raid.id,
        "kind": raid.kind.name(),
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
    })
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
    let ArrowFrom::Tower(cell) = arrow.from;
    json!({
        "from": {"tower": cell_json(cell)},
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

    let now = now_month(context);
    let rules = &GameConfigs::get().sim.defence;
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
        if health == 0 {
            // It falls: a raider lies where it fell; one of the city's walkers is a resident lost.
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
    }

    let params: Params = parse_params(params)?;
    context.require_map()?;
    let now = now_month(context);
    let raid = match &params.raid {
        Some(id) => {
            if params.from.is_some() || params.size.is_some() || params.kind.is_some() {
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
