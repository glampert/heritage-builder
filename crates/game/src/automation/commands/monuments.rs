// Monuments commands: the monuments the game offers, those placed and each stage's progress
// (sim::monuments, monuments::config, docs/plans/monuments.md).

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{cell_json, refresh_world_stats};
use crate::{
    automation::{CommandContext, CommandDef, CommandError, CommandResult, ParamDef, done, parse_params},
    campaign::config::MonumentSiteDef,
    monuments::{self, MonumentConfigs, MonumentDef, config::MonumentPoints},
    sim::{
        monuments::{MonumentStage, MonumentState},
        resources::ResourceKind,
    },
    tile::TileMapLayerKind,
};

pub(super) const COMMANDS: &[CommandDef] = &[
    CommandDef {
        name: "monuments.state",
        help: "The monuments the game offers (each with its name, the site it must stand in or null, whether it can \
               be placed now, its fee and its stages: their materials and work in specialist-days by specialty), \
               the game's realm's specialties, and the monuments placed: where, the month they were placed, the \
               stages finished, the stage under way, the stage their tile shows (tile_variation), the loads on their way to them by good (on_the_way), whether they're finished \
               the specialists out to them (each one's unit, specialty, guild, state: going, working or returning, \
               cell and spot) and those at work by specialty (at_work), and, per stage, the materials \
               delivered, the work done by specialty, whether its materials are all on site and its work all done, \
               and the month it was finished. Then the guilds: each one's cell, specialty, whether it's ready, its reach, how \
               many specialists it may have out (allowed) and has (out, at_work).",
        params: &[],
        run: cmd_state,
    },
    CommandDef {
        name: "monuments.set",
        help: "Set a placed monument's progress: how many of its stages are finished (the first ones, finished this \
               month, the others not; its tile shows them), and a stage's materials delivered and work done (that \
               stage: the one under way unless `stage` names another). Reports monuments.state.",
        params: &[
            ParamDef { name: "id", kind: "string", required: true, help: "A placed monument's id." },
            ParamDef {
                name: "finished",
                kind: "number",
                required: false,
                help: "How many stages are finished, 0 to its stage count.",
            },
            ParamDef {
                name: "stage",
                kind: "string",
                required: false,
                help: "The stage `delivered` and `work` set, by id. Default: the stage under way (else the last).",
            },
            ParamDef {
                name: "delivered",
                kind: "object",
                required: false,
                help: "Each good's count on site, by name: {\"Wood\": 40}. Goods left out keep theirs.",
            },
            ParamDef {
                name: "work",
                kind: "object",
                required: false,
                help: "Each specialty's work done in specialist-days, by id: {\"masons\": 60}. Specialties left out \
                       keep theirs.",
            },
        ],
        run: cmd_set,
    },
];

// ----------------------------------------------
// monuments.state
// ----------------------------------------------

fn cmd_state(context: &mut CommandContext, _params: Value) -> CommandResult {
    context.require_map()?;
    done(state_json(context))
}

pub(super) fn state_json(context: &mut CommandContext) -> Value {
    // What each placed monument's stage under way waits for (monuments::holdups).
    let holdups: BTreeMap<String, Vec<String>> = context.session.with_sim_context(0.0, |sim_context| {
        sim_context
            .monuments()
            .placed()
            .iter()
            .map(|monument| {
                let lines = monuments::holdups(sim_context, monument).iter().map(monuments::Holdup::line).collect();
                (monument.id.clone(), lines)
            })
            .collect()
    });
    let sim = context.session.sim();
    let configs = MonumentConfigs::get_or_load();
    let state = sim.monuments();
    let realm = sim.realm();

    let offered: Vec<Value> = state
        .offered()
        .iter()
        .map(|offer| {
            let def = configs.monument(&offer.id);
            json!({
                "id": offer.id,
                "name": monuments::monument_name(&offer.id),
                "site": offer.site.map(site_json),
                "can_place": state.can_place(&offer.id),
                "fee": def.map(MonumentDef::fee),
                "stages": def.map_or_else(Vec::new, |def| def.stages.iter().map(|stage| json!({
                    "id": stage.id,
                    "name": monuments::stage_name(&def.id, &stage.id),
                    "materials": stage.materials,
                    "work": stage.work,
                })).collect()),
            })
        })
        .collect();

    let specialties: Vec<Value> = configs
        .for_realm(realm)
        .map_or(&[][..], |def| &def.specialties)
        .iter()
        .map(|specialty| json!({ "id": specialty.id, "name": monuments::specialty_name(realm, &specialty.id) }))
        .collect();

    let tile_map = context.session.tile_map();
    let specialists = monuments::specialists_out(context.session.world(), sim.task_manager());
    let placed: Vec<Value> = state
        .placed()
        .iter()
        .map(|monument| {
            let mut value = placed_json(monument, configs.monument(&monument.id));
            // The loads runners carry to it now, by good.
            let building = context
                .session
                .world()
                .find_building_for_cell(monument.cell, tile_map)
                .filter(|building| building.kind() == crate::building::BuildingKind::Monument);
            let mut on_the_way = Map::new();
            if let Some(building) = building {
                for kind in ResourceKind::all().iter() {
                    let count = monuments::in_transit_in(
                        context.session.world(),
                        context.session.sim().task_manager(),
                        building.kind_and_id(),
                        kind,
                    );
                    if count != 0 {
                        on_the_way.insert(kind.name().to_string(), json!(count));
                    }
                }
            }
            value["on_the_way"] = Value::Object(on_the_way);
            // The specialists out to it: each one's state, and those at work by specialty.
            let mut at_work = Map::new();
            let mine: Vec<Value> = specialists
                .iter()
                .filter(|specialist| specialist.monument == monument.cell)
                .map(|specialist| {
                    if specialist.working {
                        let count = at_work.get(&specialist.specialty).and_then(Value::as_u64).unwrap_or(0);
                        at_work.insert(specialist.specialty.clone(), json!(count + 1));
                    }
                    specialist_json(context, specialist)
                })
                .collect();
            value["specialists"] = json!(mine);
            value["at_work"] = Value::Object(at_work);
            // What its stage under way waits for, and the points it gives the ratings now.
            value["holdups"] = json!(holdups.get(&monument.id).cloned().unwrap_or_default());
            if let Some(def) = configs.monument(&monument.id) {
                value["points"] = json!({
                    "culture": monument.points(def, MonumentPoints::Culture),
                    "legitimacy": monument.points(def, MonumentPoints::Legitimacy),
                });
            }
            // The stage its tile shows (its variation's name).
            value["tile_variation"] = tile_map
                .try_tile_from_layer(monument.cell, TileMapLayerKind::Objects)
                .and_then(|tile| tile.tile_def().variations.get(tile.variation_index()))
                .map_or(Value::Null, |variation| json!(variation.name.to_string()));
            value
        })
        .collect();

    // The guilds: each one's specialty, whether it's ready, how many it may have out and has.
    let mut guilds: Vec<Value> = Vec::new();
    context.session.world().for_each_building(crate::building::BuildingKind::Guild, |building| {
        let mine = || specialists.iter().filter(|specialist| specialist.guild == building.kind_and_id());
        guilds.push(json!({
            "cell": cell_json(building.base_cell()),
            "specialty": monuments::guild_specialty_in(tile_map, building).map(|specialty| specialty.id.clone()),
            "ready": monuments::guild_is_ready(building),
            "reach": monuments::guild_reach_in(tile_map, building),
            "allowed": monuments::specialists_allowed(building),
            "out": mine().count(),
            "at_work": mine().filter(|specialist| specialist.working).count(),
        }));
        true
    });

    json!({
        "realm": realm.to_string(),
        "offered": offered,
        "specialties": specialties,
        "placed": placed,
        "guilds": guilds,
    })
}

fn specialist_json(context: &CommandContext, specialist: &monuments::SpecialistOut) -> Value {
    let guild = context
        .session
        .world()
        .find_building(specialist.guild.kind, specialist.guild.id)
        .map(|building| cell_json(building.base_cell()));
    let state = match specialist.state {
        crate::unit::task::UnitTaskBuildMonumentState::Going => "going",
        crate::unit::task::UnitTaskBuildMonumentState::Working => "working",
        crate::unit::task::UnitTaskBuildMonumentState::Returning => "returning",
    };
    json!({
        "unit": super::ObjectId::Unit(specialist.unit).to_json(),
        "specialty": specialist.specialty,
        "guild": guild,
        "state": state,
        "cell": cell_json(specialist.cell),
        "spot": cell_json(specialist.spot),
    })
}

fn site_json(site: MonumentSiteDef) -> Value {
    json!({ "from": site.from, "to": site.to })
}

fn placed_json(monument: &MonumentState, def: Option<&MonumentDef>) -> Value {
    let stage_id = |index: usize| def.and_then(|def| def.stages.get(index)).map(|stage| stage.id.clone());
    let stages: Vec<Value> = monument
        .stages
        .iter()
        .enumerate()
        .map(|(index, stage)| {
            let stage_def = def.and_then(|def| def.stages.get(index));
            json!({
                "id": stage_id(index),
                "delivered": delivered_json(stage),
                "work": stage.work,
                "has_materials": stage_def.is_some_and(|stage_def| stage.has_materials(stage_def)),
                "has_work": stage_def.is_some_and(|stage_def| stage.has_work(stage_def)),
                "finished": stage.finished,
            })
        })
        .collect();
    json!({
        "id": monument.id,
        "name": monuments::monument_name(&monument.id),
        "cell": cell_json(monument.cell),
        "placed": monument.placed,
        "stages_finished": monument.stages_finished(),
        "stage_count": monument.stages.len(),
        "stage_under_way": monument.stage_under_way().and_then(stage_id),
        "finished": monument.is_finished(),
        "finished_month": monument.finished_month(),
        "stages": stages,
    })
}

fn delivered_json(stage: &MonumentStage) -> Value {
    let mut map = Map::new();
    for kind in ResourceKind::all().iter() {
        let count = stage.delivered(kind);
        if count > 0 {
            map.insert(kind.name().to_string(), json!(count));
        }
    }
    Value::Object(map)
}

// ----------------------------------------------
// monuments.set
// ----------------------------------------------

fn cmd_set(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        id: String,
        finished: Option<usize>,
        stage: Option<String>,
        delivered: Option<BTreeMap<String, u32>>,
        work: Option<BTreeMap<String, f32>>,
    }

    let params: Params = parse_params(params)?;
    context.require_map()?;

    // Validate everything before changing anything.
    let configs = MonumentConfigs::get_or_load();
    let Some(monument) = context.session.sim().monuments().get(&params.id) else {
        let placed: Vec<&str> =
            context.session.sim().monuments().placed().iter().map(|monument| monument.id.as_str()).collect();
        return Err(CommandError::invalid_params(format!(
            "No monument '{}' is placed. Placed: {}.",
            params.id,
            if placed.is_empty() { "none".to_string() } else { placed.join(", ") }
        )));
    };
    let Some(def) = configs.monument(&params.id) else {
        return Err(CommandError::invalid_params(format!("No realm's file has monument '{}'.", params.id)));
    };
    let stage_count = monument.stages.len();
    if let Some(finished) = params.finished
        && finished > stage_count
    {
        return Err(CommandError::invalid_params(format!(
            "finished must be 0 to {stage_count}, the monument's stages; got {finished}."
        )));
    }
    let stage_index = match &params.stage {
        Some(id) => def.stage_index(id).ok_or_else(|| {
            let ids: Vec<&str> = def.stages.iter().map(|stage| stage.id.as_str()).collect();
            CommandError::invalid_params(format!("Monument '{}' has no stage '{id}'. Stages: {}.", def.id, ids.join(", ")))
        })?,
        None => {
            // The stage under way once `finished` is applied, else the last.
            let finished = params.finished.unwrap_or(monument.stages_finished() as usize);
            finished.min(stage_count.saturating_sub(1))
        }
    };
    let mut delivered = Vec::new();
    for (name, count) in params.delivered.iter().flatten() {
        match ResourceKind::from_name(name) {
            Some(kind) if kind.is_single_resource() => delivered.push((kind, *count)),
            _ => return Err(CommandError::invalid_params(format!("'{name}' isn't a good."))),
        }
    }
    let realm_def = configs.realm_of(&def.id).and_then(|realm| configs.for_realm(realm));
    for (specialty, days) in params.work.iter().flatten() {
        if realm_def.is_none_or(|realm_def| realm_def.specialty(specialty).is_none()) {
            return Err(CommandError::invalid_params(format!("No specialty '{specialty}' builds '{}'.", def.id)));
        }
        if !days.is_finite() || *days < 0.0 {
            return Err(CommandError::invalid_params(format!("{specialty}'s work must be 0 or more, got {days}.")));
        }
    }

    let now = context.session.sim().calendar().ordinal_month();
    let monument = context.session.sim_mut().monuments_mut().get_mut(&params.id).unwrap();
    if let Some(finished) = params.finished {
        monument.set_stages_finished(finished, now);
    }
    if let Some(stage) = monument.stages.get_mut(stage_index) {
        for (kind, count) in delivered {
            stage.delivered[kind.index()] = count;
        }
        for (specialty, days) in params.work.into_iter().flatten() {
            stage.work.insert(specialty, days);
        }
    }
    // Its tile shows its stages finished.
    context.session.with_sim_context(0.0, monuments::show_stages);
    refresh_world_stats(context);
    done(state_json(context))
}
