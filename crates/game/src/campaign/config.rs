use common::hash;
use engine::{
    log,
    ui::text::{self, UiTextCategory},
};
use serde::{Deserialize, Serialize};

pub use crate::world_map::config::{CityKind, LabelSide};
use crate::{
    building::HouseLevel,
    realm::Realm,
    sim::{
        calendar::EraDef,
        finance::TaxLevel,
        ratings::{FailureSwitches, MAX_RATING, RatingKind},
        resources::ResourceKind,
    },
    world::stats::WorldStats,
};

// ----------------------------------------------
// Campaign / Mission Definitions (data-driven)
// ----------------------------------------------

// Top-level campaign configs, loaded from `assets/configs/game/campaigns.json`.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CampaignConfigs {
    pub campaigns: Vec<CampaignDef>,
}

// A single campaign: an ordered sequence of missions.
#[derive(Serialize, Deserialize)]
pub struct CampaignDef {
    // Names the campaign in the player's profile, so their progress survives reordering this
    // file. One left out becomes "campaign_<index>" when the configs load.
    #[serde(default)]
    pub id: String,
    pub name: String,
    // The realm whose look the UI takes while the campaign is played, and in the menus once the
    // campaign is the latest reached (see realm::ui_realm).
    #[serde(default)]
    pub realm: Realm,
    pub missions: Vec<MissionDef>,
    // The realm's eras, in the order they start: the calendar counts years from the latest.
    #[serde(default)]
    pub eras: Vec<EraDef>,
    // A test campaign that only automation reaches (profile.set): never listed by the home menu,
    // the campaign picker or Custom Game, never the home menu's realm, never reached by finishing
    // another campaign, and left out of the campaigns' numbering ("Campaign II"). Keep hidden
    // campaigns after the others: session saves name a campaign by its index in this file.
    #[serde(default)]
    pub hidden: bool,
    // The world map it shows (assets/configs/game/world/<name>.json, crate::world_map). None: the
    // one named by its id.
    #[serde(default)]
    pub world_map: Option<String>,
    // The title carved at the head of its stele (the debrief's and the campaign-complete screen's:
    // crate::campaign::stele), a Story key, e.g. "stele.dragon_legacy.title". Required once it has
    // missions (validate).
    #[serde(default)]
    pub stele_title: Option<String>,
    // The closing line the campaign-complete screen shows under its name, a Story key. Required
    // once it has missions.
    #[serde(default)]
    pub stele_closing: Option<String>,
}

impl CampaignDef {
    // The tiles the mission at `mission_index` offers: its own unlocks and those of every step
    // before its step (each with its sites' missions, whichever was played). None: every tile, in
    // a campaign none of whose missions lists unlocks.
    pub fn offered_tiles(&self, mission_index: usize) -> Option<Vec<&str>> {
        if self.missions.iter().all(|mission| mission.unlocks.is_empty()) {
            return None;
        }
        let step = self.step_of(mission_index);
        let mut tiles: Vec<&str> = Vec::new();
        let mut add = |index: usize| {
            if let Some(mission) = self.missions.get(index) {
                tiles.extend(mission.unlocks.iter().map(String::as_str));
            }
        };
        for earlier in self.steps().into_iter().filter(|earlier| *earlier < step) {
            add(earlier);
            for target in self.choice_targets(earlier) {
                if target != earlier {
                    add(target);
                }
            }
        }
        if mission_index != step {
            add(step);
        }
        add(mission_index);
        tiles.sort_unstable();
        tiles.dedup();
        Some(tiles)
    }

    // Its stele's title as the player reads it (a Story key's text), else its name.
    pub fn stele_title_text(&self) -> &str {
        self.stele_title.as_deref().map_or_else(|| self.display_name(), |key| text::get(UiTextCategory::Story, key))
    }

    // Its name as the player reads it: the Realm string `campaign.<id>` (en.json), else its `name`.
    pub fn display_name(&self) -> &str {
        let key = format!("campaign.{}", self.id);
        text::find_str(UiTextCategory::Realm, hash::fnv1a_from_str(&key)).unwrap_or(&self.name)
    }

    // The name of its mission at `mission_index` as the player reads it: the Realm string
    // `mission.<id>.<number>` (numbered from 1), else the mission's `name`. None if it has no such
    // mission.
    pub fn mission_display_name(&self, mission_index: usize) -> Option<&str> {
        let mission = self.missions.get(mission_index)?;
        let key = format!("mission.{}.{}", self.id, mission_index + 1);
        Some(text::find_str(UiTextCategory::Realm, hash::fnv1a_from_str(&key)).unwrap_or(&mission.name))
    }

    // The world map file it shows: `world_map`, else its id.
    pub fn world_map_name(&self) -> &str {
        self.world_map.as_deref().unwrap_or(&self.id)
    }

    // ----------------------
    // Missions and choices:
    // ----------------------
    //
    // A mission with `choices` is a choice point: the world map offers its sites, and each starts
    // the mission it names, the choice point itself or a variant (a mission only another's choice
    // starts). A step is a mission that isn't a variant; the campaign plays its steps in order, and
    // a step is finished once it or one of the missions its sites start is.

    // The index of the mission `mission` names: its index, or its id. None if there's no such mission.
    pub fn resolve_mission(&self, mission: &MissionRef) -> Option<usize> {
        match mission {
            MissionRef::Index(index) => (*index < self.missions.len()).then_some(*index),
            MissionRef::Id(id) => self.missions.iter().position(|mission| !mission.id.is_empty() && mission.id == *id),
        }
    }

    // The missions the choice point at `mission_index` starts, by index (the ones that resolve).
    pub fn choice_targets(&self, mission_index: usize) -> Vec<usize> {
        self.missions.get(mission_index).map_or_else(Vec::new, |mission| {
            mission.choices.iter().filter_map(|choice| self.resolve_mission(&choice.mission)).collect()
        })
    }

    // The mission the site `site` of the choice point at `step` starts. None for a site the step
    // doesn't offer, or one that names no mission.
    pub fn site_mission(&self, step: usize, site: ChoiceSite) -> Option<usize> {
        let choice = self.missions.get(step)?.choices.iter().find(|choice| choice.site == site)?;
        self.resolve_mission(&choice.mission)
    }

    // The site of the choice point at `step` that starts the mission at `mission_index`, if one does.
    pub fn site_starting(&self, step: usize, mission_index: usize) -> Option<ChoiceSite> {
        self.missions
            .get(step)?
            .choices
            .iter()
            .find(|choice| self.resolve_mission(&choice.mission) == Some(mission_index))
            .map(|choice| choice.site)
    }

    // The mission to play at the step `step`: the mission of the site picked there (`picked`), else
    // the step itself, which one of a choice point's sites starts (validate checks it).
    pub fn step_mission(&self, step: usize, picked: Option<ChoiceSite>) -> usize {
        picked.and_then(|site| self.site_mission(step, site)).unwrap_or(step)
    }

    // The step a mission belongs to: the choice point whose site starts it, for a variant; else
    // the mission itself.
    pub fn step_of(&self, mission_index: usize) -> usize {
        (0..self.missions.len())
            .find(|&step| step != mission_index && self.choice_targets(step).contains(&mission_index))
            .unwrap_or(mission_index)
    }

    // Whether the mission is a variant: only another mission's choice starts it.
    pub fn is_variant(&self, mission_index: usize) -> bool {
        self.step_of(mission_index) != mission_index
    }

    // The campaign's steps (its missions that aren't variants), by index, in order.
    pub fn steps(&self) -> Vec<usize> {
        (0..self.missions.len()).filter(|&index| !self.is_variant(index)).collect()
    }

    // Whether the step at `step` is finished, given the missions finished: it, or a mission one of
    // its sites starts.
    pub fn is_step_finished(&self, step: usize, missions_finished: &[usize]) -> bool {
        missions_finished.contains(&step)
            || self.choice_targets(step).iter().any(|target| missions_finished.contains(target))
    }

    // The first step after the step of `mission_index`. None after the last.
    pub fn next_step_after(&self, mission_index: usize) -> Option<usize> {
        let step = self.step_of(mission_index);
        self.steps().into_iter().find(|&index| index > step)
    }

    // The mission's number as the player reads it, from 1: its step's place among the steps (a
    // variant takes its choice point's).
    pub fn mission_number(&self, mission_index: usize) -> usize {
        let step = self.step_of(mission_index);
        self.steps().iter().position(|&index| index == step).map_or(mission_index + 1, |position| position + 1)
    }

    // How many missions the player plays through: the steps.
    pub fn mission_count(&self) -> usize {
        self.steps().len()
    }

    // Whether finishing the mission at `mission_index` finishes the campaign: it belongs to the
    // last step.
    pub fn is_last_step(&self, mission_index: usize) -> bool {
        self.steps().last().is_some_and(|&last| last == self.step_of(mission_index))
    }
}

// A single mission: a starting map plus the requirements to complete it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MissionDef {
    // Names the mission for another's choices (MissionRef::Id). Optional.
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub map: MissionMap,
    #[serde(default)]
    pub requirements: MissionRequirements,
    // When the mission starts, and its seasons. None: the defaults from SimConfigs::calendar.
    #[serde(default)]
    pub calendar: Option<MissionCalendarDef>,
    // The treasury, tax level and wage the mission starts with. None: the map's own.
    #[serde(default)]
    pub finance: Option<MissionFinanceDef>,
    // Whether fire and collapse risks build up. None: RiskConfigs::enabled.
    #[serde(default)]
    pub risks: Option<MissionRisksDef>,
    // Which failures can end the mission (docs/plans/ratings.md, §4). None: both.
    #[serde(default)]
    pub failure: Option<MissionFailureDef>,
    // Whether patrons' favour moves and festivals can be planned. None: both on.
    #[serde(default)]
    pub faith: Option<MissionFaithDef>,
    // The river's yearly flood (docs/plans/seasons-floods.md). None: no floods.
    #[serde(default)]
    pub floods: Option<MissionFloodsDef>,
    // The partners the city trades with and their terms (docs/plans/trade.md). None: no trade.
    #[serde(default)]
    pub trade: Option<MissionTradeDef>,
    // The raids sent against the city (docs/plans/defence.md, §2). None: no raids.
    #[serde(default)]
    pub defence: Option<MissionDefenceDef>,
    // The monuments the player may build, each once, and where (docs/plans/monuments.md, §2,
    // decision Q12): monuments::MonumentConfigs checks them. Empty: none.
    #[serde(default)]
    pub monuments: Vec<MissionMonumentDef>,
    // The tiles the mission brings to the build palette, by tile name: buildings, fields, walls,
    // roads, dykes, canals (docs/plans/missions-1-5.md, §2). A mission offers its own and every
    // earlier step's (CampaignDef::offered_tiles); a campaign none of whose missions lists any offers
    // every tile.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unlocks: Vec<String>,
    // What the mission tells the player as it goes (docs/plans/missions-1-5.md, §5): a message on a
    // trigger, each once (CampaignProgress::events_fired), run by GameLoop::run_mission_events.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<MissionEventDef>,
    // The city the mission founds, on its campaign's world map: the player's once the mission is
    // finished, and while it's played. None: it founds none.
    #[serde(default)]
    pub city: Option<MissionCityDef>,
    // The sites the world map offers when this mission is next (see CampaignDef: Missions and
    // choices). Empty: no choice.
    #[serde(default)]
    pub choices: Vec<MissionChoiceDef>,
    // The world map's choice box's second line for those sites: a Menu key, its {a} and {b} the
    // sites' names (their `phrase`). None: world_map.choice.subtitle ("Choose {a} or {b}").
    #[serde(default)]
    pub choice_text: Option<String>,
    // The line carved on the campaign's stele once it's finished (crate::campaign::stele), a Story
    // key, e.g. "mission.dragon_legacy.1.stele". Required in a campaign (validate); a variant may
    // leave it out and take its choice point's.
    #[serde(default)]
    pub stele_line: Option<String>,
    // The briefing's lead-in, quoted above its text (its own line, not the stele's), a Story key.
    // Required of every mission, variants included.
    #[serde(default)]
    pub lead_in: Option<String>,
    // The briefing's text, a Story key (paragraphs apart by an empty line). Required of every
    // mission, variants included; `description` is the developers' note.
    #[serde(default)]
    pub briefing: Option<String>,
    // The briefing's "New in this mission" list (what the mission brings: buildings, goods, rules)
    // and its "Threats" line, Story keys. Optional: the briefing leaves out a section it lacks.
    #[serde(default)]
    pub briefing_new: Vec<String>,
    #[serde(default)]
    pub briefing_threats: Option<String>,
    // The distinctions the mission can earn (docs/plans/ratings.md, §5; GDD 7: one or two optional
    // goals, at most MAX_DISTINCTIONS) and the line each adds to the stele once earned: the ones met
    // when its goals are met (ratings::distinctions), recorded in the profile by id
    // (CampaignRecord::distinctions).
    #[serde(default)]
    pub distinctions: Vec<MissionDistinctionDef>,
}

impl MissionDef {
    // The name of the city it founds, as the player reads it. None if it founds none.
    pub fn city_display_name(&self) -> Option<&str> {
        self.city.as_ref().map(|city| text::get(UiTextCategory::Realm, &city.name))
    }

    // The briefing's text as the player reads it: `briefing`'s, else the developers' `description`.
    pub fn briefing_text(&self) -> &str {
        self.briefing.as_deref().map_or(&self.description, |key| text::get(UiTextCategory::Story, key))
    }

    // The briefing's lead-in as the player reads it, if it has one.
    pub fn lead_in_text(&self) -> Option<&str> {
        self.lead_in.as_deref().map(|key| text::get(UiTextCategory::Story, key))
    }

    // The Story keys it names: its stele line, lead-in, briefing (its text, what's new and its
    // threats) and distinctions' lines.
    pub fn story_keys(&self) -> impl Iterator<Item = &str> {
        [&self.stele_line, &self.lead_in, &self.briefing, &self.briefing_threats]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .chain(self.briefing_new.iter().map(String::as_str))
            .chain(self.distinctions.iter().map(|distinction| distinction.stele_line.as_str()))
    }
}

// The most distinctions a mission can have (GDD 7: "one or two optional goals").
pub const MAX_DISTINCTIONS: usize = 2;

// A message a mission sends once, when its trigger holds (docs/plans/missions-1-5.md, §5): a line in
// the HUD's log (MessageKind::Advice), and an event popup if it has one.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MissionEventDef {
    // Unique in the mission, [a-z0-9_]: names it in the save and automation.
    pub id: String,
    pub when: MissionEventTrigger,
    // The log line, a Messages key.
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub popup: Option<MissionEventPopupDef>,
    // Where the line and the popup's button take the player.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<MissionEventTarget>,
}

// When a mission event fires: `"start"`, `{"month": 3}` (months since the mission's start),
// `{"built": "small_well"}` (a finished building of that tile, or any tile of it on the map),
// `{"population": 50}`, `{"goal_met": 0}` (the mission's goal at that index).
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissionEventTrigger {
    Start,
    Month(u32),
    Built(String),
    Population(u32),
    GoalMet(usize),
}

// A mission event's popup: its title and paragraph, Messages keys.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MissionEventPopupDef {
    pub title: String,
    pub text: String,
}

// Where a mission event takes the player: `{"cell": [x, y]}`, `{"page": "food"}` (a City book page),
// `"world_map"`, or `{"building": "granary"}` (the first finished building of that tile, when it fires).
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissionEventTarget {
    Cell([i32; 2]),
    Page(String),
    WorldMap,
    Building(String),
}

// A distinction a mission can earn (docs/plans/ratings.md, §5): an optional goal, earned if it holds
// when the mission's goals are met, and the stele line it adds once earned.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MissionDistinctionDef {
    // Names it in the profile (CampaignRecord::distinctions): unique in its campaign.
    pub id: String,
    // What earns it.
    pub condition: DistinctionCondition,
    // The line it adds to the stele, after its mission's: a Story key.
    pub stele_line: String,
}

// What earns a distinction (ratings::distinctions checks them). A goal is read when the mission's
// goals are met; the others are kept month by month from the mission's start and spoiled for good
// once broken (CityRatings::spoiled), and checked once more then.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum DistinctionCondition {
    // A goal met when the mission's goals are: "Culture 60 or higher", "The Mandate 50 or higher".
    Goal(MissionGoal),
    // Never in debt at a month's end (Finance::months_in_debt).
    NoDebt,
    // No flood breached a dyke (the floods' log).
    NeverBreached,
    // No house burned down or collapsed (the risks' disasters).
    NoHouseLost,
    // Never without the good in the storage yards and granaries at a month's start while people
    // lived in the city: "Never run short of rice".
    NeverShortOf { good: ResourceKind },
    // The goals met within this many months of the calendar from the mission's start.
    Within { months: u32 },
}

impl DistinctionCondition {
    // Whether it's kept month by month from the mission's start, and spoiled once broken: every form
    // but a goal.
    pub fn can_spoil(&self) -> bool {
        !matches!(self, Self::Goal(_))
    }

    // What's wrong with it, for CampaignConfigs::validate.
    pub fn problem(&self) -> Option<String> {
        match self {
            Self::Goal(goal) => goal.problem(),
            Self::Within { months: 0 } => Some("a distinction within 0 months; it needs 1 or more".to_string()),
            _ => None,
        }
    }
}

// The city a mission founds, on its campaign's world map (crate::world_map).
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MissionCityDef {
    pub id: String,
    // Its name: a Realm string key (en.json), e.g. "city.phu_sa".
    pub name: String,
    // In the world map's coordinates (WorldMapDef::extent).
    pub position: [f32; 2],
    // Where its name goes beside its mark.
    #[serde(default)]
    pub label: LabelSide,
    #[serde(default = "default_city_kind")]
    pub kind: CityKind,
}

fn default_city_kind() -> CityKind {
    CityKind::City
}

// One of a choice point's sites.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MissionChoiceDef {
    pub site: ChoiceSite,
    // The site's name: a Realm string key, e.g. "city.hoi_thuy".
    pub name: String,
    // Its name as the choice box's line words it ("royal port" in "The royal port or the upriver
    // town"): a Realm key. None: `name`.
    #[serde(default)]
    pub phrase: Option<String>,
    // In the world map's coordinates.
    pub position: [f32; 2],
    // Where its name goes beside its mark, as MissionCityDef::label.
    #[serde(default)]
    pub label: LabelSide,
    // The mission picking it starts: the choice point itself or a variant.
    pub mission: MissionRef,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug, Serialize, Deserialize, strum::Display)]
pub enum ChoiceSite {
    A,
    B,
}

// A mission by its index in the campaign or by its id.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MissionRef {
    Index(usize),
    Id(String),
}

// The calendar a mission starts with. Fields left out keep SimConfigs::calendar's.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MissionCalendarDef {
    // World Year and month (1 to 12) of the mission's first day.
    pub start_year: Option<u32>,
    pub start_month: Option<u32>,
    // Months (1 to 12) of the wet season.
    pub wet_months: Option<Vec<u32>>,
}

// The finances a mission starts with: a new treasury with fresh accounts and no debt. Fields
// left out take FinanceConfigs' defaults, and the map's balance if `starting_gold` is.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MissionFinanceDef {
    pub starting_gold: Option<u32>,
    pub tax_level: Option<TaxLevel>,
    // Gold per employed worker per year.
    pub wage: Option<u32>,
}

// City risks in a mission (docs/plans/city-risks.md). Missions that come before the fire watch
// and the builders' guild turn them off; `disease` (on unless set) leaves houses falling sick out
// while keeping fires and collapses.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MissionRisksDef {
    pub enabled: Option<bool>,
    pub disease: Option<bool>,
}

// Which failures can end a mission (docs/plans/ratings.md, §4): its debt running out its months
// (`debt`) and Legitimacy staying near zero for a year (`legitimacy`), each on unless set false, and
// raiders destroying its palace or citadel (`city_falls`, docs/plans/defence.md §6: off unless set
// true, decision Q10). Its time limit, if it has one (MissionRequirements::time_limit_months), always
// can.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MissionFailureDef {
    pub debt: Option<bool>,
    pub legitimacy: Option<bool>,
    pub city_falls: Option<bool>,
}

impl MissionFailureDef {
    pub fn switches(&self) -> FailureSwitches {
        FailureSwitches {
            debt: self.debt.unwrap_or(true),
            legitimacy: self.legitimacy.unwrap_or(true),
            city_falls: self.city_falls.unwrap_or(false),
        }
    }
}

// A mission's faith switches (docs/plans/faith.md, decision Q13). None: on.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MissionFaithDef {
    pub favour: Option<bool>,
    pub festivals: Option<bool>,
}

// A mission's flood (docs/plans/seasons-floods.md, §1). Fields left out take FloodRules' defaults;
// `enabled` is off unless set, since missions before I-4 have no floods.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MissionFloodsDef {
    pub enabled: Option<bool>,
    // The flood's month, 1 to 12: a wet month.
    pub month: Option<u32>,
    // The least and most cells the year's flood reaches from its water.
    pub reach: Option<[u32; 2]>,
    // How many months the water stays.
    pub months: Option<u32>,
    // A cell of each water body that floods. None: every water body of at least
    // FloodRules::min_source_cells.
    pub sources: Option<Vec<[i32; 2]>>,
    // A Realm text key naming the river in the messages. None: "the river".
    pub river: Option<String>,
    // The land's starting fertility within the flood's usual reach and beyond it.
    pub fertility: Option<[u32; 2]>,
    // The highest ground the water rises over, in levels (docs/plans/terrain-height.md, §9, Q11).
    // None: FloodRules::flood_level (0, only level-0 land floods).
    pub flood_level: Option<u8>,
}

impl MissionFloodsDef {
    // What's wrong with it, if anything, against the mission's wet months.
    pub fn problems(&self, wet_months: &[u32]) -> Vec<String> {
        let mut problems = Vec::new();
        if let Some(month) = self.month
            && !wet_months.contains(&month)
        {
            problems.push(format!("floods.month {month} isn't a wet month ({wet_months:?})"));
        }
        if let Some([min, max]) = self.reach
            && (min == 0 || min > max)
        {
            problems.push(format!("floods.reach [{min}, {max}] must be at least 1 and in order"));
        }
        if self.months == Some(0) {
            problems.push("floods.months must be at least 1".into());
        }
        if let Some(level) = self.flood_level
            && level > crate::tile::elevation::MAX_LEVEL
        {
            problems.push(format!(
                "floods.flood_level {level} is above the highest level, {}",
                crate::tile::elevation::MAX_LEVEL
            ));
        }
        if let Some([within, beyond]) = self.fertility
            && (within > 100 || beyond > 100)
        {
            problems.push(format!("floods.fertility [{within}, {beyond}] must be 0 to 100"));
        }
        problems
    }
}

// A monument a mission offers (docs/plans/monuments.md, §2): its id (a monument of the campaign's
// realm, monuments::MonumentConfigs) and the favourable site it must stand in, if the mission marks
// one (decision Q7).
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MissionMonumentDef {
    pub id: String,
    #[serde(default)]
    pub site: Option<MonumentSiteDef>,
}

// A rectangle of cells, its corners included: a monument's footprint must lie within it.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonumentSiteDef {
    pub from: [i32; 2],
    pub to: [i32; 2],
}

impl MonumentSiteDef {
    // On the map's side of 0, its `from` corner no further than its `to`.
    pub fn is_valid(&self) -> bool {
        self.from[0] >= 0 && self.from[1] >= 0 && self.from[0] <= self.to[0] && self.from[1] <= self.to[1]
    }

    pub fn contains(&self, cell: common::coords::Cell) -> bool {
        (self.from[0]..=self.to[0]).contains(&cell.x) && (self.from[1]..=self.to[1]).contains(&cell.y)
    }
}

// A mission's raids (docs/plans/defence.md, §2): each arrives `month` months after the mission's
// start, from a side of the map or a cell, with `warning_months` of warning (DefenceRules'
// `warning_months` when left out).
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MissionDefenceDef {
    pub raids: Vec<MissionRaidDef>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MissionRaidDef {
    // Unique in the mission, [a-z0-9_]: names the raid in its messages, the log and automation.
    pub id: String,
    // Months after the mission's start, 1 or more.
    pub month: u32,
    pub from: crate::sim::defence::RaidFrom,
    // It comes by water from that side (docs/plans/defence.md, §7): its boats sail in from the open
    // water at the map's edge and land its raiders at the shore.
    #[serde(default)]
    pub by_water: bool,
    #[serde(default)]
    pub kind: crate::sim::defence::RaidKind,
    // How many raiders, 1 or more.
    pub size: u32,
    #[serde(default)]
    pub warning_months: Option<u32>,
    // A Realm text key naming the enemy in the warnings ("enemy.vijara_pirates"). None: the kind's
    // words.
    #[serde(default)]
    pub enemy: Option<String>,
}

impl MissionDefenceDef {
    // What's wrong with it, if anything.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        for (index, raid) in self.raids.iter().enumerate() {
            let id = &raid.id;
            if id.is_empty() || !id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
                problems.push(format!("defence.raids[{index}]'s id '{id}' must be [a-z0-9_] and not empty"));
            }
            if self.raids[..index].iter().any(|other| other.id == *id) {
                problems.push(format!("defence.raids has two raids with the id '{id}'"));
            }
            if raid.month == 0 {
                problems.push(format!("defence raid '{id}' arrives in month {}: it must be 1 or later", raid.month));
            }
            if raid.size == 0 {
                problems.push(format!("defence raid '{id}' sends no raiders: its size must be 1 or more"));
            }
            if let Some(warning) = raid.warning_months
                && warning > raid.month
            {
                problems.push(format!(
                    "defence raid '{id}' is warned of {warning} months ahead, before the mission starts (month {})",
                    raid.month
                ));
            }
            if let crate::sim::defence::RaidFrom::Cell([x, y]) = raid.from
                && (x < 0 || y < 0)
            {
                problems.push(format!("defence raid '{id}' comes from [{x}, {y}], off the map"));
            }
        }
        problems
    }
}

// A mission's trade (docs/plans/trade.md, §1), or a custom map's (custom_game::config::MapDef): the
// partners it trades with, cities of its campaign's world map, and the requests it sends
// (WorldMapDef::trade_problems checks them). Trade is on when it lists partners, unless `enabled`
// says not; the requests come whether it trades or not.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MissionTradeDef {
    pub enabled: Option<bool>,
    pub partners: Vec<MissionPartnerDef>,
    pub requests: Vec<MissionRequestDef>,
}

// A request in a mission's schedule (docs/plans/trade.md, §6): `amount` of a good, asked by a city
// of the world map (the player's capital for the court, or another city) `month` months after the
// mission's start, to be sent within `within_months`. Met, it raises Legitimacy by `legitimacy`
// (docs/plans/ratings.md, §3; a court's request without one takes RatingRules::request_legitimacy,
// another city's none); failed, it lowers it. Its effect on the asker's relations is logged for game
// Phase 2.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MissionRequestDef {
    pub id: String,
    pub from: String,
    pub good: ResourceKind,
    pub amount: u32,
    pub month: u32,
    pub within_months: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legitimacy: Option<i32>,
    #[serde(default)]
    pub relation: i32,
}

impl MissionTradeDef {
    #[inline]
    pub fn is_enabled(&self) -> bool {
        self.enabled.unwrap_or(!self.partners.is_empty())
    }
}

// A partner of a mission: a world map city with trade terms (WorldCityDef::trade), its route open at
// the start or not, where its caravans or ships come in, and what the mission changes of its terms.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MissionPartnerDef {
    pub city: String,
    #[serde(default)]
    pub open: bool,
    // The cell its caravans come in at (land) or its ships (open water on the map's edge). None: the
    // settlers' spawn point, or for a ship the edge of the largest water body (trade::entry_cell).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<[i32; 2]>,
    // Overrides of the world map's terms: the gold to open its route, how often it comes, and what
    // it sells and buys (a whole list, goods the game trades only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_cost: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every_months: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sells: Option<Vec<crate::world_map::config::TradeGoodDef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buys: Option<Vec<crate::world_map::config::TradeGoodDef>>,
}

// How a mission's starting map is loaded.
#[derive(Clone, Serialize, Deserialize)]
pub enum MissionMap {
    // PRIMARY: load an existing map through the save-game framework.
    SaveGame { save_file: String },
    // A map file (crate::map) by its id under assets/maps: "dragon_legacy/river_gift".
    Map { map: String },
}

// A mission is complete once every goal in this list is satisfied. With a time limit, the goals must
// be met within that many months of the calendar from the mission's start (GameCalendar's
// months_elapsed), or the mission fails (docs/plans/ratings.md, §4).
#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MissionRequirements {
    pub goals: Vec<MissionGoal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_limit_months: Option<u32>,
}

// A single completion goal. Extend by adding a variant + a match arm in `is_met`.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum MissionGoal {
    Population {
        min: u32,
    },
    Employment {
        min_employed: u32,
    },
    Treasury {
        min_gold: u32,
    },
    // A good held in the storage yards and granaries (GDD 7's Stockpile: "400 bricks in storage").
    Resource {
        kind: ResourceKind,
        min: u32,
    },
    // Festivals held in the mission's city (faith, docs/plans/faith.md §4): I-3's "one festival".
    FestivalsHeld {
        min: u32,
    },
    // The river's floods since the mission's start that breached no dyke, not necessarily in a row
    // (docs/plans/seasons-floods.md, §4): I-4's "survive 3 flood seasons without a breach".
    FloodsSurvived {
        min: u32,
    },
    // The gold the city's exports earned in a calendar year, this one or the last, whichever is
    // higher (docs/plans/trade.md, §6): I-5's "trade income 1,000 a year".
    TradeIncome {
        per_year: u32,
    },
    // Requests met since the mission's start (docs/plans/trade.md, §6): I-5's "fulfil 3 court
    // requests".
    RequestsFulfilled {
        min: u32,
    },
    // Raids since the mission's start that ended without the palace lost (docs/plans/defence.md, §6):
    // I-6's "survive 2 raids".
    SurviveAttacks {
        min: u32,
    },
    // Raids since the mission's start that destroyed and took nothing (RaidRecord::repelled).
    RaidsRepelled {
        min: u32,
    },
    // A rating at `min` or above (docs/plans/ratings.md, §3): I-3's "Culture 25", I-5's "Mandate 30".
    // The fourth is `legitimacy`, whatever its realm calls it.
    Rating {
        rating: RatingKind,
        min: u32,
    },
    // `count` finished houses at `level` or above, the level as the player reads it, from 1 (Q5):
    // I-2's "15 houses at level 2".
    HousesAtLevel {
        level: u32,
        count: u32,
    },
    // A monument's stages finished, `stage` of them, or every stage without one (docs/plans/
    // monuments.md, §5): I-7's "complete the Temple of Learning". Its id names a monument the
    // mission offers (monuments::MonumentConfigs::campaign_problems).
    MonumentComplete {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stage: Option<u32>,
    },
}

impl MissionGoal {
    // Evaluate this goal against the current world stats. `WorldStats` already
    // aggregates population, employment, treasury total and resource counts.
    pub fn is_met(&self, stats: &WorldStats) -> bool {
        self.achieved(stats) >= self.target()
    }

    // What the goal asks for.
    pub fn target(&self) -> i64 {
        match self {
            Self::Population { min }
            | Self::Resource { min, .. }
            | Self::FestivalsHeld { min }
            | Self::FloodsSurvived { min }
            | Self::RequestsFulfilled { min }
            | Self::SurviveAttacks { min }
            | Self::RaidsRepelled { min }
            | Self::Rating { min, .. } => i64::from(*min),
            Self::Employment { min_employed } => i64::from(*min_employed),
            Self::Treasury { min_gold } => i64::from(*min_gold),
            Self::TradeIncome { per_year } => i64::from(*per_year),
            Self::HousesAtLevel { count, .. } => i64::from(*count),
            Self::MonumentComplete { id, stage } => {
                i64::from(stage.unwrap_or_else(|| crate::monuments::stage_count(id).max(1)))
            }
        }
    }

    // What's wrong with it, for CampaignConfigs::validate: a rating goal past the scale, a house
    // level that doesn't exist.
    pub fn problem(&self) -> Option<String> {
        match self {
            Self::Rating { rating, min } if *min > MAX_RATING => {
                Some(format!("a {rating} goal of {min}: ratings run from 0 to {MAX_RATING}"))
            }
            Self::HousesAtLevel { level, .. } if *level == 0 || *level as usize > HouseLevel::count() => {
                Some(format!("houses at level {level}: levels run from 1 to {}", HouseLevel::count()))
            }
            Self::MonumentComplete { id, stage: Some(0) } => Some(format!("monument '{id}''s stage 0: stages run from 1")),
            _ => None,
        }
    }

    // What the city has of it now.
    pub fn achieved(&self, stats: &WorldStats) -> i64 {
        match self {
            Self::Population { .. } => i64::from(stats.population.total),
            Self::Employment { .. } => i64::from(stats.population.employed),
            Self::Treasury { .. } => stats.treasury.gold_units_total,
            Self::Resource { kind, .. } => i64::from(stats.resources.in_storage(*kind)),
            Self::FestivalsHeld { .. } => i64::from(stats.faith.festivals_held),
            Self::FloodsSurvived { .. } => i64::from(stats.floods.survived),
            Self::TradeIncome { .. } => i64::from(stats.trade.income),
            Self::RequestsFulfilled { .. } => i64::from(stats.trade.requests_met),
            Self::SurviveAttacks { .. } => i64::from(stats.defence.survived),
            Self::RaidsRepelled { .. } => i64::from(stats.defence.repelled),
            Self::Rating { rating, .. } => i64::from(stats.ratings.value(*rating)),
            Self::HousesAtLevel { level, .. } => i64::from(stats.houses.at_or_above(*level)),
            Self::MonumentComplete { id, .. } => i64::from(stats.monuments.stages_finished(id)),
        }
    }
}

impl MissionRequirements {
    // All goals must be satisfied. An empty goal list is considered already met.
    pub fn all_met(&self, stats: &WorldStats) -> bool {
        self.goals.iter().all(|goal| goal.is_met(stats))
    }

    // The highest rating goal for `kind`, if any.
    pub fn rating_goal(&self, kind: RatingKind) -> Option<u32> {
        self.goals
            .iter()
            .filter_map(|goal| match goal {
                MissionGoal::Rating { rating, min } if *rating == kind => Some(*min),
                _ => None,
            })
            .max()
    }

    // The months left of its time limit after `months_elapsed` of the calendar, 0 once it's run
    // out; None without one.
    pub fn months_left(&self, months_elapsed: u32) -> Option<u32> {
        self.time_limit_months.map(|limit| limit.saturating_sub(months_elapsed))
    }

    // What's wrong with the goals, for CampaignConfigs::validate.
    pub fn problems(&self) -> Vec<String> {
        let mut problems: Vec<String> = self.goals.iter().filter_map(MissionGoal::problem).collect();
        if self.time_limit_months == Some(0) {
            problems.push("a time limit of 0 months; it needs 1 or more".to_string());
        }
        if self.time_limit_months.is_some() && self.goals.is_empty() {
            problems.push("a time limit without goals".to_string());
        }
        problems
    }
}

impl CampaignConfigs {
    #[inline]
    pub fn campaign(&self, campaign_id: usize) -> Option<&CampaignDef> {
        self.campaigns.get(campaign_id)
    }

    #[inline]
    pub fn mission(&self, campaign_id: usize, mission_index: usize) -> Option<&MissionDef> {
        self.campaign(campaign_id)?.missions.get(mission_index)
    }

    // The index of the campaign with this id (CampaignDef::id).
    pub fn find_by_id(&self, id: &str) -> Option<usize> {
        self.campaigns.iter().position(|campaign| campaign.id == id)
    }

    // The campaigns the player can see (not hidden), with their index in the file, in order.
    pub fn visible(&self) -> impl Iterator<Item = (usize, &CampaignDef)> {
        self.campaigns.iter().enumerate().filter(|(_, campaign)| !campaign.hidden)
    }

    // The campaign's number as the menus write it ("Campaign II"), from 1, counting the visible
    // campaigns only. None for a hidden campaign or no such campaign.
    pub fn campaign_number(&self, campaign_index: usize) -> Option<usize> {
        let campaign = self.campaign(campaign_index)?;
        (!campaign.hidden).then(|| self.campaigns[..campaign_index].iter().filter(|other| !other.hidden).count() + 1)
    }

    // The visible campaign after the one at `campaign_index`, which finishing it reaches. None after
    // the last, and after a hidden campaign.
    pub fn next_visible_after(&self, campaign_index: usize) -> Option<usize> {
        if self.campaign(campaign_index)?.hidden {
            return None;
        }
        self.visible().map(|(index, _)| index).find(|&index| index > campaign_index)
    }

    // Called once the configs load (shadows engine::config::Configs::post_load): every campaign
    // gets an id, since the profile records progress by id; missions and choices are checked.
    fn post_load(&'static mut self) {
        for id in assign_campaign_ids(&mut self.campaigns) {
            log::error!(log::channel!("campaign"), "Two campaigns have the id '{id}': the profile can't tell them apart.");
        }
        for error in self.validate() {
            log::error!(log::channel!("campaign"), "campaigns.json: {error}");
        }
    }

    // What's wrong with the campaigns' missions, cities and choices: a mission id given twice, a
    // choice point without two sites (A and B) or without one that starts it itself, a site naming
    // no mission or a choice point's variant, a mission two choice points start, a variant that's a choice point itself, two
    // mission cities with one id, a hidden campaign before a visible one; a campaign with missions
    // and no stele title or closing line, a mission without its lead-in or briefing, a step (a
    // mission that isn't a variant) without its stele line, a distinction id given twice in a
    // campaign, a mission with more than MAX_DISTINCTIONS, a distinction without an id or a stele
    // line or whose condition is wrong. Empty when all is well. (That the keys are in en.json, the
    // tests check: tests/world_map.rs.)
    pub fn validate(&self) -> Vec<String> {
        let mut errors = Vec::new();
        let mut hidden_seen = false;
        for campaign in &self.campaigns {
            let name = &campaign.id;
            if campaign.hidden {
                hidden_seen = true;
            } else if hidden_seen {
                errors.push(format!("Campaign '{name}' comes after a hidden campaign: hidden campaigns go last, as saves name campaigns by index."));
            }
            for (index, mission) in campaign.missions.iter().enumerate() {
                for problem in mission.requirements.problems() {
                    errors.push(format!("Campaign '{name}', mission {index}: {problem}."));
                }
                for (at, event) in mission.events.iter().enumerate() {
                    let id_ok = !event.id.is_empty()
                        && event.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
                    if !id_ok || mission.events[..at].iter().any(|other| other.id == event.id) {
                        errors.push(format!(
                            "Campaign '{name}', mission {index}: event '{}' needs an id of its own, [a-z0-9_].",
                            event.id
                        ));
                    }
                    if let MissionEventTrigger::GoalMet(goal) = event.when
                        && goal >= mission.requirements.goals.len()
                    {
                        errors.push(format!(
                            "Campaign '{name}', mission {index}: event '{}' waits for goal {goal}, which it hasn't.",
                            event.id
                        ));
                    }
                }
                if let Some(floods) = &mission.floods {
                    let wet_months = mission
                        .calendar
                        .as_ref()
                        .and_then(|calendar| calendar.wet_months.clone())
                        .unwrap_or_else(|| crate::sim::calendar::CalendarSettings::default().wet_months);
                    for problem in floods.problems(&wet_months) {
                        errors.push(format!("Campaign '{name}', mission {index}: {problem}."));
                    }
                }
                if let Some(defence) = &mission.defence {
                    for problem in defence.problems() {
                        errors.push(format!("Campaign '{name}', mission {index}: {problem}."));
                    }
                }
                if !mission.id.is_empty() && campaign.missions[..index].iter().any(|other| other.id == mission.id) {
                    errors.push(format!("Campaign '{name}' has two missions with the id '{}'.", mission.id));
                }
                if let Some(city) = &mission.city
                    && campaign.missions[..index]
                        .iter()
                        .any(|other| other.city.as_ref().is_some_and(|other| other.id == city.id))
                {
                    errors.push(format!("Campaign '{name}': two missions found the city '{}'.", city.id));
                }
                if mission.choices.is_empty() {
                    continue;
                }
                let sites: Vec<ChoiceSite> = mission.choices.iter().map(|choice| choice.site).collect();
                if sites != [ChoiceSite::A, ChoiceSite::B] {
                    errors.push(format!(
                        "Campaign '{name}', mission {index}: a choice offers two sites, A then B, not {sites:?}."
                    ));
                }
                if !campaign.choice_targets(index).contains(&index) {
                    errors.push(format!("Campaign '{name}', mission {index}: no site starts the choice point itself, which the campaign resumes at while no site is picked."));
                }
                for choice in &mission.choices {
                    match campaign.resolve_mission(&choice.mission) {
                        None => errors.push(format!(
                            "Campaign '{name}', mission {index}: site {} names no mission ({:?}).",
                            choice.site, choice.mission
                        )),
                        Some(target) if target != index && !campaign.missions[target].choices.is_empty() => {
                            errors.push(format!("Campaign '{name}', mission {index}: site {} starts mission {target}, a choice point itself.", choice.site));
                        }
                        Some(target) if target != index && target < index => {
                            errors.push(format!("Campaign '{name}', mission {index}: site {} starts mission {target}, which comes before it.", choice.site));
                        }
                        Some(_) => {}
                    }
                }
            }
            if !campaign.missions.is_empty() {
                for (field, value) in [("stele_title", &campaign.stele_title), ("stele_closing", &campaign.stele_closing)] {
                    if value.as_deref().is_none_or(str::is_empty) {
                        errors.push(format!("Campaign '{name}' has missions but no {field}."));
                    }
                }
            }
            let mut distinctions: Vec<&str> = Vec::new();
            for (index, mission) in campaign.missions.iter().enumerate() {
                let variant = campaign.is_variant(index);
                for (field, value) in
                    [("stele_line", &mission.stele_line), ("lead_in", &mission.lead_in), ("briefing", &mission.briefing)]
                {
                    if value.as_deref().is_none_or(str::is_empty) && !(variant && field == "stele_line") {
                        errors.push(format!("Campaign '{name}', mission {index}: no {field}."));
                    }
                }
                if mission.distinctions.len() > MAX_DISTINCTIONS {
                    errors.push(format!(
                        "Campaign '{name}', mission {index}: {} distinctions; a mission has {MAX_DISTINCTIONS} at most.",
                        mission.distinctions.len()
                    ));
                }
                for distinction in &mission.distinctions {
                    if distinction.id.is_empty() {
                        errors.push(format!("Campaign '{name}', mission {index}: a distinction has no id."));
                    } else if distinctions.contains(&distinction.id.as_str()) {
                        errors.push(format!("Campaign '{name}': two distinctions have the id '{}'.", distinction.id));
                    }
                    distinctions.push(&distinction.id);
                    if distinction.stele_line.is_empty() {
                        errors.push(format!(
                            "Campaign '{name}', mission {index}: the distinction '{}' has no stele_line.",
                            distinction.id
                        ));
                    }
                    if let Some(problem) = distinction.condition.problem() {
                        errors.push(format!(
                            "Campaign '{name}', mission {index}: the distinction '{}': {problem}.",
                            distinction.id
                        ));
                    }
                }
            }
            for target in 0..campaign.missions.len() {
                let points = (0..campaign.missions.len())
                    .filter(|&step| step != target && campaign.choice_targets(step).contains(&target))
                    .count();
                if points > 1 {
                    errors.push(format!("Campaign '{name}': mission {target} is a site of {points} choice points."));
                }
            }
        }
        errors
    }
}

// Gives a campaign without an id the id "campaign_<index>" (its place in the list), with a warning.
// Returns the ids two or more campaigns share, once each.
pub fn assign_campaign_ids(campaigns: &mut [CampaignDef]) -> Vec<String> {
    for (index, campaign) in campaigns.iter_mut().enumerate() {
        if campaign.id.is_empty() {
            campaign.id = format!("campaign_{index}");
            log::warning!(log::channel!("campaign"), "Campaign '{}' has no id: using '{}'.", campaign.name, campaign.id);
        }
    }
    let mut shared: Vec<String> = Vec::new();
    for (index, campaign) in campaigns.iter().enumerate() {
        if campaigns[..index].iter().any(|other| other.id == campaign.id) && !shared.contains(&campaign.id) {
            shared.push(campaign.id.clone());
        }
    }
    shared
}

// ----------------------------------------------
// CampaignConfigs Global Singleton
// ----------------------------------------------

engine::configurations! { CAMPAIGN_CONFIGS_SINGLETON, CampaignConfigs, "game/campaigns" }
