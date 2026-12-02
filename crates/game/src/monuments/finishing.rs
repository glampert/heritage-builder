// Finishing a monument (docs/plans/monuments.md, §5 and §7, Phase 4): what a stage finished and the
// finished monument bring, and what the player is told.
//
// A stage finished is a log line at the monument; the monument finished is an event popup, raises
// its patrons' favour once (its bonuses' `favour`) and is recorded in the profile by GameLoop, which
// carves its stele line and puts it on the world map. Its Culture and Legitimacy points are the
// `monuments` rating driver's (points). Each month's start, a monument whose progress hasn't moved
// since the last one tells, once, what holds it up (holdups): the stage under way's materials short,
// or a guild missing, out of reach or not ready.

use engine::ui::{
    sound::UiSoundKey,
    text::{self, UiTextCategory},
};

use super::{MonumentConfigs, in_transit, monument_building, monument_name, stage_name};
use crate::{
    building::{Building, BuildingKind},
    faith::config::EVERY_PATRON,
    messages::{Message, MessageKind, MessageTarget},
    realm::Realm,
    sim::{
        SimContext,
        SimContextMut,
        calendar::CalendarDate,
        monuments::{CityMonuments, MonumentNotice, MonumentNoticeKind, MonumentState, MonumentWatch},
        resources::ResourceKind,
    },
    tile::{
        TileMapLayerKind,
        sets::{OBJECTS_BUILDINGS_CATEGORY, TileSets},
    },
    unit::task::cells_from_area,
    world::city_stock::{CityStock, FESTIVAL_STOCK_BUILDINGS},
};

// The stores whose runners carry a monument's materials: the storage yards and granaries.
const MATERIAL_STORES: BuildingKind = FESTIVAL_STOCK_BUILDINGS;

// ----------------------------------------------
// Points
// ----------------------------------------------

// Every placed monument's `which` points now (DriverKind::Monuments).
pub fn points(monuments: &CityMonuments, which: super::config::MonumentPoints) -> f32 {
    let configs = MonumentConfigs::get_or_load();
    monuments.placed().iter().filter_map(|monument| Some(monument.points(configs.monument(&monument.id)?, which))).sum()
}

// ----------------------------------------------
// Stages finished
// ----------------------------------------------

// A stage of `monument` (its state with the stage marked finished) was finished: a notice, and once
// its last stage is, its favour.
pub fn on_stage_finished(context: &SimContextMut, monument: &MonumentState, index: usize) {
    let building = monument_building(context, monument).map(Building::kind_and_id);
    let kind = if monument.is_finished() {
        give_favour(context, &monument.id);
        let finished = monument.finished_month().unwrap_or(monument.placed);
        MonumentNoticeKind::Finished { months: finished.saturating_sub(monument.placed) }
    } else {
        MonumentNoticeKind::StageFinished { stage: index }
    };
    context.monuments_mut().push_notice(MonumentNotice { id: monument.id.clone(), cell: monument.cell, building, kind });
}

// The finished monument's one-off favour (decision Q10): its patron's, or every patron's, while
// favour moves in the game.
fn give_favour(context: &SimContextMut, id: &str) {
    let Some(favour) = MonumentConfigs::get_or_load().monument(id).and_then(|def| def.bonuses.favour.clone()) else {
        return;
    };
    let faith = context.faith_mut();
    if !faith.is_favour_enabled() {
        return;
    }
    let patrons: Vec<String> =
        if favour.patron == EVERY_PATRON { faith.patrons().keys().cloned().collect() } else { vec![favour.patron.clone()] };
    for patron in patrons {
        faith.add_favour(&patron, favour.amount);
    }
}

// ----------------------------------------------
// The month's watch
// ----------------------------------------------

// A new month's start: each unfinished monument whose progress (stages, materials delivered, days
// of work) hasn't moved since the last month's start tells once why it waits, until it moves again.
// A monument placed or loaded since then is only looked at.
pub fn on_new_month(context: &SimContextMut, _date: CalendarDate) {
    let placed: Vec<MonumentState> = context.monuments().placed().to_vec();
    let watch = context.monuments().watch().to_vec();
    let mut next = Vec::new();
    for monument in placed.iter().filter(|monument| !monument.is_finished()) {
        let mark = monument.progress_mark();
        let warned = match watch.iter().find(|seen| seen.id == monument.id) {
            Some(seen) if seen.mark == mark => {
                if !seen.warned {
                    let holdup = holdups(context, monument).first().map(Holdup::line);
                    context.monuments_mut().push_notice(MonumentNotice {
                        id: monument.id.clone(),
                        cell: monument.cell,
                        building: monument_building(context, monument).map(Building::kind_and_id),
                        kind: MonumentNoticeKind::Waiting { holdup },
                    });
                }
                true
            }
            _ => false,
        };
        next.push(MonumentWatch { id: monument.id.clone(), mark, warned });
    }
    context.monuments_mut().set_watch(next);
}

// ----------------------------------------------
// What holds a monument up
// ----------------------------------------------

// Why a guild sends no one.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum GuildHoldup {
    NoneInCity,     // No guild of the specialty stands.
    NoneInReach,    // None stands within its reach of the monument.
    NotBuilt,       // The one in reach is still a construction site.
    Paused,         // Paused by the player.
    ShortOfWorkers, // Below its minimum workers (or burning).
}

// One thing the stage under way waits for.
#[derive(Clone, PartialEq, Debug)]
pub enum Holdup {
    // A material it lacks: how many, how many are on their way and how many the stores hold.
    Material { kind: ResourceKind, short: u32, on_the_way: u32, in_storage: u32 },
    // Its materials in, a specialty's work left that no specialist is out for, and why.
    Guild { realm: Realm, specialty: String, guild: String, why: GuildHoldup },
}

fn hud(key: &str) -> String {
    text::get(UiTextCategory::Hud, key).to_string()
}

impl Holdup {
    // What it's about: "Stone", "Masons' guild".
    pub fn label(&self) -> String {
        match self {
            Self::Material { kind, .. } => kind.display_name().into_owned(),
            Self::Guild { realm, guild, .. } => TileSets::get()
                .find_tile_def_by_name(TileMapLayerKind::Objects, OBJECTS_BUILDINGS_CATEGORY.string, guild)
                .map_or_else(|| guild.clone(), |def| crate::inspect::building_name(*realm, def)),
        }
    }

    // Why: "30 short · none in the stores", "none in reach".
    pub fn reason(&self) -> String {
        match self {
            Self::Material { short, on_the_way, in_storage, .. } => {
                let short = short.to_string();
                if *on_the_way > 0 {
                    text::format(UiTextCategory::Hud, "monument.holdup.on_the_way", &[
                        ("short", &short),
                        ("count", &on_the_way.to_string()),
                    ])
                } else if *in_storage > 0 {
                    text::format(UiTextCategory::Hud, "monument.holdup.in_storage", &[
                        ("short", &short),
                        ("count", &in_storage.to_string()),
                    ])
                } else {
                    text::format(UiTextCategory::Hud, "monument.holdup.none_stored", &[("short", &short)])
                }
            }
            Self::Guild { why, .. } => hud(match why {
                GuildHoldup::NoneInCity => "monument.holdup.no_guild",
                GuildHoldup::NoneInReach => "monument.holdup.out_of_reach",
                GuildHoldup::NotBuilt => "monument.holdup.not_built",
                GuildHoldup::Paused => "monument.holdup.paused",
                GuildHoldup::ShortOfWorkers => "monument.holdup.short_of_workers",
            }),
        }
    }

    // "Stone: 30 short · none in the stores".
    pub fn line(&self) -> String {
        text::format(UiTextCategory::Hud, "monument.holdup.line", &[("label", &self.label()), ("reason", &self.reason())])
    }
}

// What the stage under way of `monument` waits for now: the materials it lacks, else the
// specialties whose work is left with no specialist out for it and why their guilds send no one.
// Nothing once it's finished, or while every trade with work left has someone out (or a guild
// ready in reach, about to send).
pub fn holdups(context: &SimContext, monument: &MonumentState) -> Vec<Holdup> {
    let configs = MonumentConfigs::get_or_load();
    let (Some(def), Some(index)) = (configs.monument(&monument.id), monument.stage_under_way()) else {
        return Vec::new();
    };
    let (stage_def, stage) = (&def.stages[index], &monument.stages[index]);
    let building = monument_building(context, monument);

    if !stage.has_materials(stage_def) {
        let target = building.map(Building::kind_and_id);
        return stage_def
            .materials()
            .into_iter()
            .filter_map(|(kind, need)| {
                let short = need.saturating_sub(stage.delivered(kind));
                (short > 0).then(|| Holdup::Material {
                    kind,
                    short,
                    on_the_way: target.map_or(0, |target| in_transit(context, target, kind)),
                    in_storage: CityStock::available_in(context.world(), MATERIAL_STORES, kind),
                })
            })
            .collect();
    }

    let Some(area) = building.map(Building::cell_range) else {
        return Vec::new();
    };
    let out = super::specialists_out(context.world(), context.task_manager());
    let mut holdups = Vec::new();
    for (specialty_id, need) in &stage_def.work {
        if stage.work_done(specialty_id) >= *need as f32
            || out.iter().any(|specialist| specialist.monument == monument.cell && specialist.specialty == *specialty_id)
        {
            continue;
        }
        let Some(realm) = configs.realm_of_specialty(specialty_id) else {
            continue;
        };
        let Some(specialty) = configs.for_realm(realm).and_then(|def| def.specialty(specialty_id)) else {
            continue;
        };
        // Its guilds: whether any stands, whether one in reach of the site is ready (then it's about to
        // send someone), and why each one in reach isn't.
        let mut any = false;
        let mut in_reach: Vec<GuildHoldup> = Vec::new();
        let mut ready = false;
        context.world().for_each_building(BuildingKind::Guild, |guild| {
            if super::guild_specialty(context, guild).is_none_or(|of| of.id != *specialty_id) {
                return true;
            }
            any = true;
            let reach = super::guild_reach(context, guild);
            if guild.road_link().is_some_and(|home| cells_from_area(home, area) <= reach) {
                if super::guild_is_ready(guild) {
                    ready = true;
                } else {
                    in_reach.push(guild_holdup(guild));
                }
            }
            true
        });
        if ready {
            continue;
        }
        // For those in reach, the first of: still being built, paused, short of workers.
        let why = if !any {
            GuildHoldup::NoneInCity
        } else {
            in_reach.into_iter().min_by_key(|why| *why as u8).unwrap_or(GuildHoldup::NoneInReach)
        };
        holdups.push(Holdup::Guild { realm, specialty: specialty.id.clone(), guild: specialty.guild.clone(), why });
    }
    holdups
}

// Why a guild in reach isn't ready.
fn guild_holdup(guild: &Building) -> GuildHoldup {
    if guild.is_under_construction() {
        GuildHoldup::NotBuilt
    } else if guild.is_paused() {
        GuildHoldup::Paused
    } else {
        GuildHoldup::ShortOfWorkers
    }
}

// ----------------------------------------------
// Messages
// ----------------------------------------------

fn format(key: &str, args: &[(&str, &str)]) -> String {
    text::format(UiTextCategory::Messages, key, args)
}

// A notice's message and sound: a stage finished is a Construction line at the monument (the
// construction sound), the monument finished an event (its popup is messages::popups::monument's),
// and a month's wait a Warning (Alert).
pub fn notice_message(notice: &MonumentNotice) -> (Message, UiSoundKey) {
    let monument = monument_name(&notice.id);
    let target = match notice.building {
        Some(building) => MessageTarget::Building(building, notice.cell),
        None => MessageTarget::Cell(notice.cell),
    };
    let count = super::stage_count(&notice.id).to_string();
    match &notice.kind {
        MonumentNoticeKind::StageFinished { stage } => {
            let configs = MonumentConfigs::get_or_load();
            let stage_id = configs.monument(&notice.id).and_then(|def| def.stages.get(*stage)).map(|s| s.id.clone());
            let text = format("monuments.stage_finished", &[
                ("stage", &stage_id.map_or_else(String::new, |id| stage_name(&notice.id, &id))),
                ("monument", &monument),
                ("number", &(stage + 1).to_string()),
                ("count", &count),
            ]);
            (Message::new(MessageKind::Construction, text).with_target(target), UiSoundKey::ConstructionCompleted)
        }
        MonumentNoticeKind::Finished { .. } => {
            let text = format("monuments.finished", &[("monument", &monument), ("count", &count)]);
            (Message::new(MessageKind::Construction, text).with_target(target), UiSoundKey::Notification)
        }
        MonumentNoticeKind::Waiting { holdup } => {
            let text = match holdup {
                Some(holdup) => format("monuments.waiting", &[("monument", &monument), ("holdup", holdup)]),
                None => format("monuments.waiting_plain", &[("monument", &monument)]),
            };
            (Message::new(MessageKind::Warning, text).with_target(target), UiSoundKey::Alert)
        }
    }
}

// Whether a notice is the monument finished (GameLoop records it in the profile).
pub fn is_finished_notice(notice: &MonumentNotice) -> bool {
    matches!(notice.kind, MonumentNoticeKind::Finished { .. })
}
