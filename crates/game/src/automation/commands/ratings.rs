// Ratings commands: the four ratings and what drives them, recomputed or set by hand, and the
// failure clocks (sim::ratings, crate::ratings, docs/plans/ratings.md); and the mission's goals.

use std::str::FromStr;

use serde::Deserialize;
use serde_json::{Map, Value, json};
use strum::IntoEnumIterator;

use crate::{
    automation::{CommandContext, CommandDef, CommandError, CommandResult, ParamDef, done, parse_params},
    campaign,
    custom_game,
    menu::dialog,
    ratings::{self, FailureReason, MAX_RATING, RatingKind, distinctions},
};

pub(super) const COMMANDS: &[CommandDef] = &[
    CommandDef {
        name: "ratings.state",
        help: "The four ratings: each one's value, name in the game's realm, the mission's goal for it (null without \
               one) and drivers (id, name, value, in the order its breakdown lists them, and by id in \
               `driver_values`); the month they were read in; which \
               failures can end the game, the Legitimacy clock, the failure, and the distinctions out of reach.",
        params: &[],
        run: cmd_state,
    },
    CommandDef {
        name: "ratings.recompute",
        help: "Read the four ratings from the city now, as a month's start does, then report ratings.state.",
        params: &[],
        run: cmd_recompute,
    },
    CommandDef {
        name: "ratings.set",
        help: "Set a rating's value by hand, its drivers left as they were, until the next recompute (a month's \
               start or ratings.recompute); then report ratings.state.",
        params: &[
            ParamDef {
                name: "rating",
                kind: "string",
                required: true,
                help: "prosperity, culture, security or legitimacy.",
            },
            ParamDef { name: "value", kind: "int", required: true, help: "0 to 100." },
        ],
        run: cmd_set,
    },
    CommandDef {
        name: "goals.state",
        help: "The goals of the mission being played (docs/plans/ratings.md, §3), read against the world stats \
               recounted now: each one's `def` (as campaigns.json writes it), its line as the player reads it in the \
               game's realm (`goal`), `target`, `achieved` and `met`; whether they're `all_met` and the mission \
               `completed`; its time limit (`time_limit_months`, `months_elapsed`, `months_left`, null without one), \
               its `distinctions` (docs/plans/ratings.md, §5: each one's `id`, `def`, its line as the player reads it \
               (`distinction`) and `state`: open or spoiled while the mission goes on, earned (in this play or an \
               earlier one) or missed once it's finished) and the game's `failure`. Outside a mission: \
               `in_mission` false; a custom game reports its goal set's goals (`goal_set`, its id, null for \
               the Sandbox) and `completed` once they were met, and has no distinctions; any other game has no \
               goals.",
        params: &[],
        run: cmd_goals_state,
    },
    CommandDef {
        name: "campaign.fail",
        help: "Loses the campaign mission being played now for `reason`, as a month's start would \
               (docs/plans/ratings.md, §4), or a custom game with its Failure switch on (§7): the failure is kept \
               with the game (a save of it loads lost), the simulation pauses and the failure screen \
               (MissionFailed) opens. Fails in any other game, and for one whose goals were met or that's lost \
               already. Reports goals.state.",
        params: &[ParamDef {
            name: "reason",
            kind: "string",
            required: true,
            help: "debt, legitimacy, time or city_fallen.",
        }],
        run: cmd_campaign_fail,
    },
    CommandDef {
        name: "campaign.complete",
        help: "Finishes the campaign mission being played now as if its goals were met: its debrief \
               (MissionComplete) opens and the profile records it, with the distinctions that hold now. Fails \
               outside a mission, and for one finished or lost. Reports goals.state.",
        params: &[],
        run: cmd_campaign_complete,
    },
    CommandDef {
        name: "missions.events",
        help: "The campaign mission being played's events (docs/plans/missions-1-5.md, §5): each one's id, \
               trigger, line and whether it has fired.",
        params: &[],
        run: cmd_mission_events,
    },
    CommandDef {
        name: "missions.fire",
        help: "Sends one of the mission's events now, whatever its trigger, as it would when its trigger holds.",
        params: &[ParamDef { name: "id", kind: "string", required: true, help: "The event's id." }],
        run: cmd_mission_fire,
    },
];

fn cmd_state(context: &mut CommandContext, _params: Value) -> CommandResult {
    context.require_map()?;
    done(state_json(context))
}

fn cmd_recompute(context: &mut CommandContext, _params: Value) -> CommandResult {
    context.require_map()?;
    context.session.rate_city();
    done(state_json(context))
}

fn cmd_set(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        rating: String,
        value: u32,
    }

    let params: Params = parse_params(params)?;
    context.require_map()?;
    let kind = parse_rating(&params.rating)?;
    if params.value > MAX_RATING {
        return Err(CommandError::invalid_params(format!("A rating is from 0 to {MAX_RATING}, got {}.", params.value)));
    }
    context.session.sim_mut().ratings_mut().set_value(kind, params.value);
    done(state_json(context))
}

fn cmd_campaign_fail(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        reason: String,
    }

    let params: Params = parse_params(params)?;
    context.require_map()?;
    let reason = FailureReason::from_str(&params.reason).map_err(|_| {
        CommandError::invalid_params(format!(
            "Unknown reason '{}': use debt, legitimacy, time or city_fallen.",
            params.reason
        ))
    })?;
    let completed = match (campaign::active_mission(), custom_game::active()) {
        (Some(active), _) => active.completed,
        (None, Some(game)) if game.record.failure => game.record.completed,
        (None, Some(_)) => {
            return Err(CommandError::invalid_params("The custom game's Failure switch is off: it can't be lost."));
        }
        (None, None) => {
            return Err(CommandError::invalid_params("No campaign mission or custom game is being played."));
        }
    };
    if completed {
        return Err(CommandError::invalid_params("The game's goals were met: it can't be lost."));
    }
    if let Some(failure) = context.session.sim().ratings().failure() {
        return Err(CommandError::invalid_params(format!("The mission is lost already ({failure}).")));
    }
    let sim = context.session.sim_mut();
    sim.ratings_mut().set_failure(Some(reason));
    sim.pause();
    campaign::request_failure_screen();
    cmd_goals_state(context, Value::Null)
}

fn cmd_campaign_complete(context: &mut CommandContext, _params: Value) -> CommandResult {
    context.require_map()?;
    if campaign::active_mission().is_none() {
        return Err(CommandError::invalid_params("No campaign mission is being played."));
    }
    let delta_time_secs = context.engine.frame_clock().delta_time();
    let finished = context.session.with_sim_context(delta_time_secs, |sim_context| campaign::complete_now(sim_context));
    if !finished {
        return Err(CommandError::invalid_params("The mission is finished or lost already."));
    }
    cmd_goals_state(context, Value::Null)
}

fn cmd_mission_events(_context: &mut CommandContext, _params: Value) -> CommandResult {
    if campaign::active_mission().is_none() {
        return Err(CommandError::invalid_params("No campaign mission is being played."));
    }
    let events: Vec<Value> = campaign::events::all()
        .into_iter()
        .map(|(event, fired)| {
            json!({
                "id": event.id,
                "when": serde_json::to_value(&event.when).unwrap_or_default(),
                "text": engine::ui::text::get(engine::ui::text::UiTextCategory::Messages, &event.message),
                "popup": event.popup.is_some(),
                "fired": fired,
            })
        })
        .collect();
    done(json!({ "events": events }))
}

fn cmd_mission_fire(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        id: String,
    }

    let params: Params = parse_params(params)?;
    context.require_map()?;
    let Some((event, _)) = campaign::events::all().into_iter().find(|(event, _)| event.id == params.id) else {
        return Err(CommandError::not_found(format!("The mission has no event '{}'.", params.id)));
    };
    campaign::events::mark_fired(&event.id);
    let message = campaign::events::message(&event, context.session.world(), context.session.tile_map());
    let has_popup = message.popup.is_some();
    let id = crate::messages::post(message, context.session.sim().calendar().ordinal_month());
    if has_popup && context.configs.display.event_popups {
        crate::messages::queue_popup(id);
    }
    cmd_mission_events(context, Value::Null)
}

fn cmd_goals_state(context: &mut CommandContext, _params: Value) -> CommandResult {
    context.require_map()?;
    context.session.refresh_world_stats();
    let sim = context.session.sim();
    let realm = sim.realm();
    let stats = context.session.world().stats();
    let months_elapsed = sim.calendar().months_elapsed();
    let active = campaign::active_mission();
    let custom = custom_game::active().filter(|_| active.is_none());
    let requirements = campaign::game_requirements();
    let earned = active
        .as_ref()
        .map(|active| campaign::earned_distinctions(active.campaign_id, active.mission_index))
        .unwrap_or_default();
    let completed =
        active.as_ref().map_or_else(|| custom.is_some_and(|game| game.record.completed), |active| active.completed);
    let distinctions: Vec<Value> = campaign::active_distinctions()
        .unwrap_or_default()
        .iter()
        .map(|distinction| {
            json!({
                "id": distinction.id,
                "def": distinction.condition,
                "distinction": dialog::distinction_line(&distinction.condition, realm),
                "state": distinctions::state(distinction, sim.ratings(), completed, &earned).to_string(),
            })
        })
        .collect();
    let goals: Vec<Value> = requirements
        .map(|requirements| {
            requirements
                .goals
                .iter()
                .map(|goal| {
                    let (text, target, achieved) = dialog::goal_line(goal, stats, realm);
                    json!({
                        "def": goal,
                        "goal": text,
                        "target": target,
                        "achieved": achieved,
                        "met": goal.is_met(stats),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    done(json!({
        "in_mission": active.is_some(),
        "custom_game": custom.is_some(),
        "goal_set": custom.and_then(|game| game.record.goal_set.clone()),
        "campaign": active.as_ref().map(|active| active.campaign_id),
        "mission": active.as_ref().map(|active| active.mission_index),
        "goals": goals,
        "all_met": requirements.is_some_and(|requirements| requirements.all_met(stats)),
        "completed": completed,
        "time_limit_months": requirements.and_then(|requirements| requirements.time_limit_months),
        "months_elapsed": months_elapsed,
        "months_left": requirements.and_then(|requirements| requirements.months_left(months_elapsed)),
        "distinctions": distinctions,
        "failure": sim.ratings().failure().map(|reason| reason.to_string()),
    }))
}

pub(super) fn parse_rating(name: &str) -> Result<RatingKind, CommandError> {
    RatingKind::from_str(name).map_err(|_| {
        let names: Vec<String> = RatingKind::iter().map(|kind| kind.to_string()).collect();
        CommandError::invalid_params(format!("Unknown rating '{name}': use one of {}.", names.join(", ")))
    })
}

fn state_json(context: &CommandContext) -> Value {
    let sim = context.session.sim();
    let realm = sim.realm();
    let state = sim.ratings();

    let mut ratings_json = Map::new();
    for kind in RatingKind::iter() {
        let rating = state.get(kind);
        let drivers: Vec<Value> = rating
            .drivers
            .iter()
            .map(|driver| json!({ "id": driver.id, "name": ratings::driver_name(realm, &driver.id), "value": driver.value }))
            .collect();
        let driver_values: Map<String, Value> =
            rating.drivers.iter().map(|driver| (driver.id.clone(), json!(driver.value))).collect();
        ratings_json.insert(
            kind.to_string(),
            json!({
                "value": rating.value,
                "name": ratings::rating_name(realm, kind),
                "goal": ratings::mission_goal(kind),
                "drivers": drivers,
                "driver_values": driver_values,
            }),
        );
    }

    let fails_on = state.fails_on();
    json!({
        "realm": realm.to_string(),
        "rated_month": state.rated_month(),
        "ratings": ratings_json,
        "fails_on": { "debt": fails_on.debt, "legitimacy": fails_on.legitimacy, "city_falls": fails_on.city_falls },
        "legitimacy_low_months": state.legitimacy_low_months(),
        "failure": state.failure().map(|reason| reason.to_string()),
        "spoiled": state.spoiled().iter().collect::<Vec<_>>(),
    })
}
