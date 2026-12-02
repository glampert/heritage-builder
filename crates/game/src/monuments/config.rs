// Each realm's monuments and the specialists who build them (docs/plans/monuments.md, §1): one file
// per realm, assets/configs/game/monuments/<realm>.json, loaded once at boot after the campaigns
// and faith (MonumentConfigs::load) and checked, as faith's and the ratings' are. Names are keys in
// en.json: a monument's `monument.<id>` and each stage's `monument.<id>.<stage>` (Realm), a
// specialty's `specialty.<realm>.<id>` (Realm), and a monument's stele line `monument.<id>.stele`
// (Story). A monument's id is unique across the realms, so a mission's `monuments` block and the
// `MonumentComplete` goal name it alone.

use std::collections::{BTreeMap, BTreeSet};

use engine::{
    file_sys::paths::PathRef,
    log,
    ui::text::{self, UiTextCategory},
};
use serde::{Deserialize, Serialize};
use strum::IntoEnumIterator;

use crate::{
    building::{BuildingKind, config::BuildingConfigs, construction::MAX_CONSTRUCTION_MATERIALS},
    campaign::config::{CampaignConfigs, DistinctionCondition, MissionDef, MissionGoal},
    faith::FaithConfigs,
    realm::Realm,
    sim::resources::ResourceKind,
    tile::{
        TileMapLayerKind,
        sets::{OBJECTS_BUILDINGS_CATEGORY, TileDef, TileSets},
    },
};

const MONUMENTS_DIR: &str = "game/monuments";

// ----------------------------------------------
// SpecialtyDef
// ----------------------------------------------

// A kind of specialist a guild sends to work on a monument (§4): Campaign I's carpenters and
// masons; the later realms' sculptors, stone carvers and gilders.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SpecialtyDef {
    // Unique in its realm, `[a-z0-9_]`: a stage's `work` names it, and saves keep work done by it.
    pub id: String,
    // The guild that sends its specialists: a Guild building's tile (decision Q3: one Guild kind,
    // the specialty in the data).
    pub guild: String,
    // What its specialists walk as: a unit config's tile name ("carpenter").
    pub unit: String,
}

impl SpecialtyDef {
    // Its specialists' unit config.
    pub fn unit_key(&self) -> Option<crate::unit::config::UnitConfigKey> {
        crate::unit::config::UnitConfigKey::try_from(common::hash::fnv1a_from_str(&self.unit)).ok()
    }
}

// ----------------------------------------------
// MonumentDef
// ----------------------------------------------

// A stage of a monument, built in order (§1): its materials, delivered to the site before its work
// starts (decision Q2), and its work, in specialist-days by specialty (a specialist working one
// calendar day on the site does one).
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MonumentStageDef {
    pub id: String,
    pub materials: BTreeMap<String, u32>, // By good name.
    pub work: BTreeMap<String, u32>,      // Specialist-days, by specialty id.
}

impl MonumentStageDef {
    // Its materials, by kind; a name that isn't a good is left out (validate reports it).
    pub fn materials(&self) -> Vec<(ResourceKind, u32)> {
        self.materials.iter().filter_map(|(name, count)| ResourceKind::from_name(name).map(|kind| (kind, *count))).collect()
    }

    // How many of `kind` it needs, 0 for a good it doesn't.
    pub fn material(&self, kind: ResourceKind) -> u32 {
        self.materials.get(kind.name()).copied().unwrap_or(0)
    }
}

// Culture and Legitimacy points a monument gives (decision Q10): the `monuments` rating driver reads
// them (DriverKind::Monuments, Phase 4).
#[derive(Copy, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MonumentPointsDef {
    pub culture: f32,
    pub legitimacy: f32,
}

// Which of a monument's points a rating's `monuments` driver reads (crate::ratings, DriverKind).
#[derive(Copy, Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonumentPoints {
    Culture,
    Legitimacy,
}

// A one-off rise in favour once it's finished: its patron's, or every patron's for "all"
// (faith::EVERY_PATRON).
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MonumentFavourDef {
    pub patron: String,
    pub amount: f32,
}

// What a monument gives (§5): its points once finished, more for each stage finished, and favour.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MonumentBonusesDef {
    pub culture: f32,
    pub legitimacy: f32,
    pub per_stage: MonumentPointsDef,
    pub favour: Option<MonumentFavourDef>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MonumentDef {
    // Unique across every realm's file, `[a-z0-9_]`.
    pub id: String,
    // Its tile: a Monument building's (its service config's kind), with a variation per stage,
    // `stage_0` (the ground laid out) to `stage_N` (finished), in that order. The tile's gold cost
    // is its fee; its materials are delivered stage by stage (GDD 5.1.1).
    pub tile: String,
    pub stages: Vec<MonumentStageDef>,
    pub bonuses: MonumentBonusesDef,
}

// A stage's variation's name on a monument's tile: `stage_<stages finished>`.
pub fn stage_variation_name(stages_finished: usize) -> String {
    format!("stage_{stages_finished}")
}

impl MonumentDef {
    // Its tile def, once the tile sets are loaded.
    pub fn tile_def(&self) -> Option<&'static TileDef> {
        (!self.tile.is_empty() && TileSets::is_initialized())
            .then(|| {
                TileSets::get().find_tile_def_by_name(
                    TileMapLayerKind::Objects,
                    OBJECTS_BUILDINGS_CATEGORY.string,
                    &self.tile,
                )
            })
            .flatten()
    }

    // The gold placing it costs: its tile's cost.
    pub fn fee(&self) -> u32 {
        self.tile_def().map_or(0, |def| def.cost)
    }

    pub fn stage(&self, id: &str) -> Option<&MonumentStageDef> {
        self.stages.iter().find(|stage| stage.id == id)
    }

    pub fn stage_index(&self, id: &str) -> Option<usize> {
        self.stages.iter().position(|stage| stage.id == id)
    }
}

// ----------------------------------------------
// RealmMonumentsDef
// ----------------------------------------------

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RealmMonumentsDef {
    pub specialties: Vec<SpecialtyDef>,
    pub monuments: Vec<MonumentDef>,
}

impl RealmMonumentsDef {
    pub fn monument(&self, id: &str) -> Option<&MonumentDef> {
        self.monuments.iter().find(|monument| monument.id == id)
    }

    pub fn specialty(&self, id: &str) -> Option<&SpecialtyDef> {
        self.specialties.iter().find(|specialty| specialty.id == id)
    }

    // The specialty whose guild's tile is `tile`.
    pub fn specialty_of_guild(&self, tile: &str) -> Option<&SpecialtyDef> {
        self.specialties.iter().find(|specialty| specialty.guild == tile)
    }

    // The file's errors, without its realm's name. Checks a favour's patron against `faith`'s file
    // for the realm when it's given.
    pub fn validate(&self, faith: Option<&crate::faith::config::RealmFaithDef>) -> Vec<String> {
        let mut errors = Vec::new();
        let tiles_loaded = TileSets::is_initialized() && BuildingConfigs::is_initialized();
        check_unique(&mut errors, "specialty", self.specialties.iter().map(|specialty| specialty.id.as_str()));
        check_unique(&mut errors, "monument", self.monuments.iter().map(|monument| monument.id.as_str()));

        if tiles_loaded {
            for specialty in &self.specialties {
                let guild = TileSets::get().find_tile_def_by_name(
                    TileMapLayerKind::Objects,
                    OBJECTS_BUILDINGS_CATEGORY.string,
                    &specialty.guild,
                );
                let kind = guild.and_then(|def| BuildingConfigs::get().find_service_config_for_tile(def)).map(|c| c.kind);
                if kind != Some(BuildingKind::Guild) {
                    errors.push(format!(
                        "specialty '{}': its guild '{}' isn't a Guild building's tile.",
                        specialty.id, specialty.guild
                    ));
                }
                if specialty.unit_key().is_none() {
                    errors.push(format!("specialty '{}': no unit '{}'.", specialty.id, specialty.unit));
                }
            }
        }
        let mut guilds = BTreeSet::new();
        for specialty in &self.specialties {
            if !specialty.guild.is_empty() && !guilds.insert(specialty.guild.as_str()) {
                errors
                    .push(format!("specialty '{}': guild '{}' sends another specialty too.", specialty.id, specialty.guild));
            }
        }

        for monument in &self.monuments {
            let id = &monument.id;
            if monument.stages.is_empty() {
                errors.push(format!("monument '{id}' has no stages."));
            }
            let mut stage_errors = Vec::new();
            check_unique(&mut stage_errors, "stage", monument.stages.iter().map(|stage| stage.id.as_str()));
            errors.extend(stage_errors.into_iter().map(|error| format!("monument '{id}': {error}")));

            for stage in &monument.stages {
                let at = format!("monument '{id}', stage '{}'", stage.id);
                if stage.materials.is_empty() && stage.work.is_empty() {
                    errors.push(format!("{at} needs neither materials nor work."));
                }
                if stage.materials.len() > MAX_CONSTRUCTION_MATERIALS {
                    errors
                        .push(format!("{at} needs {} goods: at most {MAX_CONSTRUCTION_MATERIALS}.", stage.materials.len()));
                }
                for (name, count) in &stage.materials {
                    match ResourceKind::from_name(name) {
                        Some(kind) if kind.is_single_resource() && kind != ResourceKind::Gold => {}
                        _ => errors.push(format!("{at}: '{name}' isn't a good it can be built from.")),
                    }
                    if *count == 0 {
                        errors.push(format!("{at}: needs 0 {name}; leave it out instead."));
                    }
                }
                for (specialty, days) in &stage.work {
                    if self.specialty(specialty).is_none() {
                        errors.push(format!("{at}: no specialty '{specialty}'."));
                    }
                    if *days == 0 {
                        errors.push(format!("{at}: 0 days of {specialty}' work; leave it out instead."));
                    }
                }
            }

            if tiles_loaded {
                errors.extend(tile_problems(monument));
            }

            let bonuses = &monument.bonuses;
            let points = [bonuses.culture, bonuses.legitimacy, bonuses.per_stage.culture, bonuses.per_stage.legitimacy];
            if points.iter().any(|points| *points < 0.0) {
                errors.push(format!("monument '{id}': its bonuses must be 0 or more."));
            }
            if let Some(favour) = &bonuses.favour {
                if favour.amount <= 0.0 {
                    errors.push(format!("monument '{id}': its favour must be more than 0."));
                }
                let is_patron = favour.patron == crate::faith::config::EVERY_PATRON
                    || faith.is_none_or(|faith| faith.patron(&favour.patron).is_some());
                if !is_patron {
                    errors.push(format!("monument '{id}': its favour goes to no patron '{}'.", favour.patron));
                }
            }
        }
        errors
    }

    // Every text key the file names, with its category.
    pub fn text_keys(&self, realm: Realm) -> Vec<(UiTextCategory, String)> {
        let mut keys = Vec::new();
        for specialty in &self.specialties {
            keys.push((UiTextCategory::Realm, specialty_name_key(realm, &specialty.id)));
        }
        for monument in &self.monuments {
            keys.push((UiTextCategory::Realm, monument_name_key(&monument.id)));
            keys.push((UiTextCategory::Story, stele_line_key(&monument.id)));
            for stage in &monument.stages {
                keys.push((UiTextCategory::Realm, stage_name_key(&monument.id, &stage.id)));
            }
        }
        keys
    }
}

// What's wrong with a monument's tile: missing, not a Monument building, or without a variation per
// stage named and ordered as the stages finished.
fn tile_problems(monument: &MonumentDef) -> Vec<String> {
    let id = &monument.id;
    let Some(tile_def) = monument.tile_def() else {
        return vec![format!("monument '{id}': no tile '{}'.", monument.tile)];
    };
    let mut errors = Vec::new();
    let kind = BuildingConfigs::get().find_service_config_for_tile(tile_def).map(|config| config.kind);
    if kind != Some(BuildingKind::Monument) {
        errors.push(format!("monument '{id}': its tile '{}' isn't a Monument building's.", monument.tile));
    }
    let names: Vec<&str> = tile_def.variations.iter().map(|variation| variation.name.as_str()).collect();
    let expected: Vec<String> = (0..=monument.stages.len()).map(stage_variation_name).collect();
    if names != expected {
        errors.push(format!(
            "monument '{id}': its tile's variations are [{}], not [{}], a variation per stage.",
            names.join(", "),
            expected.join(", ")
        ));
    }
    errors
}

fn is_valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn check_unique<'a>(errors: &mut Vec<String>, what: &str, ids: impl Iterator<Item = &'a str>) {
    let mut seen = BTreeSet::new();
    for id in ids {
        if !is_valid_id(id) {
            errors.push(format!("{what} id '{id}' must be [a-z0-9_] and not empty."));
        }
        if !seen.insert(id) {
            errors.push(format!("{what} '{id}' is given twice."));
        }
    }
}

// ----------------------------------------------
// Text keys
// ----------------------------------------------

pub fn monument_name_key(id: &str) -> String {
    format!("monument.{id}")
}

pub fn stage_name_key(monument: &str, stage: &str) -> String {
    format!("monument.{monument}.{stage}")
}

pub fn stele_line_key(monument: &str) -> String {
    format!("monument.{monument}.stele")
}

pub fn specialty_name_key(realm: Realm, id: &str) -> String {
    format!("specialty.{realm}.{id}")
}

// ----------------------------------------------
// MonumentConfigs
// ----------------------------------------------

// Every realm's monuments file. A realm whose file doesn't load has none.
#[derive(Default)]
pub struct MonumentConfigs {
    pub realms: BTreeMap<Realm, RealmMonumentsDef>,
}

impl MonumentConfigs {
    // The file `assets/configs/game/monuments/<realm>.json` is.
    pub fn file_path(realm: Realm) -> String {
        format!("{MONUMENTS_DIR}/{realm}")
    }

    // Loads every realm's file and checks them; errors are logged on the monuments channel. Checks
    // the missions' `monuments` blocks and monument goals against the campaigns when they're
    // loaded, and favour against the faith files when they are.
    pub fn load_files() -> Self {
        let mut realms = BTreeMap::new();
        for realm in Realm::iter() {
            let def: RealmMonumentsDef = engine::config::load_asset_file(PathRef::from_str(&Self::file_path(realm)));
            realms.insert(realm, def);
        }
        let configs = Self { realms };
        let campaigns = CampaignConfigs::is_initialized().then(CampaignConfigs::get);
        let faith = FaithConfigs::is_initialized().then(FaithConfigs::get);
        for error in configs.validate(campaigns, faith).into_iter().chain(configs.missing_text_keys()) {
            log::error!(log::channel!("monuments"), "Monuments {error}");
        }
        configs
    }

    // Each file's errors, prefixed with its realm, then the ids given in two realms, then the
    // campaigns' problems with their monuments.
    pub fn validate(&self, campaigns: Option<&CampaignConfigs>, faith: Option<&FaithConfigs>) -> Vec<String> {
        let mut errors: Vec<String> = self
            .realms
            .iter()
            .flat_map(|(realm, def)| {
                let faith = faith.and_then(|faith| faith.for_realm(*realm));
                def.validate(faith).into_iter().map(move |error| format!("{realm}: {error}"))
            })
            .collect();

        let mut seen = BTreeMap::new();
        for (realm, def) in &self.realms {
            for monument in &def.monuments {
                if let Some(other) = seen.insert(monument.id.as_str(), *realm)
                    && other != *realm
                {
                    errors.push(format!("monument '{}' is in both {other}'s and {realm}'s files.", monument.id));
                }
            }
        }

        if let Some(campaigns) = campaigns {
            errors.extend(self.campaign_problems(campaigns));
        }
        if crate::world_map::WorldMapConfigs::is_initialized() {
            errors.extend(self.world_map_problems(crate::world_map::WorldMapConfigs::get()));
        }
        errors
    }

    // A world map city that stands for a monument (WorldCityDef::monument) naming none.
    pub fn world_map_problems(&self, world_maps: &crate::world_map::WorldMapConfigs) -> Vec<String> {
        let mut errors = Vec::new();
        for (name, map) in &world_maps.maps {
            for city in &map.cities {
                if let Some(id) = &city.monument
                    && self.monument(id).is_none()
                {
                    errors.push(format!("world map '{name}': city '{}' stands for no monument '{id}'.", city.id));
                }
            }
        }
        errors
    }

    // What's wrong with the campaigns' monuments: a mission's `monuments` block naming a monument
    // its realm doesn't have, or one twice, or a site that isn't a rectangle on the map; a
    // MonumentComplete goal or distinction naming a monument its mission doesn't offer, or a stage
    // it hasn't.
    pub fn campaign_problems(&self, campaigns: &CampaignConfigs) -> Vec<String> {
        let mut errors = Vec::new();
        for campaign in &campaigns.campaigns {
            let realm_def = self.for_realm(campaign.realm);
            for (index, mission) in campaign.missions.iter().enumerate() {
                let at = format!("campaign '{}', mission {}", campaign.id, index + 1);
                for (position, offer) in mission.monuments.iter().enumerate() {
                    if realm_def.and_then(|def| def.monument(&offer.id)).is_none() {
                        errors.push(format!("{at}: {} has no monument '{}'.", campaign.realm, offer.id));
                    }
                    if mission.monuments[..position].iter().any(|other| other.id == offer.id) {
                        errors.push(format!("{at}: offers monument '{}' twice.", offer.id));
                    }
                    if let Some(site) = &offer.site
                        && !site.is_valid()
                    {
                        errors.push(format!(
                            "{at}: monument '{}''s site [{}, {}] to [{}, {}] isn't a rectangle on the map.",
                            offer.id, site.from[0], site.from[1], site.to[0], site.to[1]
                        ));
                    }
                }
                for goal in mission_goals(mission) {
                    if let MissionGoal::MonumentComplete { id, stage } = goal {
                        match (mission.monuments.iter().any(|offer| offer.id == *id), self.monument(id)) {
                            (true, Some(def)) => {
                                if let Some(stage) = stage
                                    && (*stage == 0 || *stage as usize > def.stages.len())
                                {
                                    errors.push(format!(
                                        "{at}: a goal of monument '{id}''s stage {stage}: it has stages 1 to {}.",
                                        def.stages.len()
                                    ));
                                }
                            }
                            _ => {
                                errors.push(format!("{at}: a goal names monument '{id}', which the mission doesn't offer."))
                            }
                        }
                    }
                }
            }
        }
        errors
    }

    // The text keys en.json (or the current language) lacks, as errors.
    pub fn missing_text_keys(&self) -> Vec<String> {
        self.realms
            .iter()
            .flat_map(|(realm, def)| def.text_keys(*realm))
            .filter(|(category, key)| text::peek(*category, key, None).1.is_none())
            .map(|(category, key)| format!("text: no {category} '{key}' in the strings."))
            .collect()
    }

    pub fn for_realm(&self, realm: Realm) -> Option<&RealmMonumentsDef> {
        self.realms.get(&realm)
    }

    // A monument by its id, whichever realm's it is.
    pub fn monument(&self, id: &str) -> Option<&MonumentDef> {
        self.realms.values().find_map(|def| def.monument(id))
    }

    // The specialty whose guild's tile is `tile`, whichever realm's it is.
    pub fn specialty_of_guild(&self, tile: &str) -> Option<&SpecialtyDef> {
        self.realms.values().find_map(|def| def.specialty_of_guild(tile))
    }

    // The realm whose file has the specialty, the first of them for an id two realms share.
    pub fn realm_of_specialty(&self, id: &str) -> Option<Realm> {
        self.realms.iter().find(|(_, def)| def.specialty(id).is_some()).map(|(realm, _)| *realm)
    }

    // The realm whose file has the monument.
    pub fn realm_of(&self, id: &str) -> Option<Realm> {
        self.realms.iter().find(|(_, def)| def.monument(id).is_some()).map(|(realm, _)| *realm)
    }

    pub fn load() -> &'static Self {
        Self::initialize(Self::load_files());
        Self::get()
    }

    // The configs, loaded first if they weren't (tests that don't load them at setup).
    pub fn get_or_load() -> &'static Self {
        if !Self::is_initialized() {
            Self::load();
        }
        Self::get()
    }
}

// A mission's goals and the goals its distinctions name.
fn mission_goals(mission: &MissionDef) -> impl Iterator<Item = &MissionGoal> {
    mission.requirements.goals.iter().chain(mission.distinctions.iter().filter_map(
        |distinction| match &distinction.condition {
            DistinctionCondition::Goal(goal) => Some(goal),
            _ => None,
        },
    ))
}

common::singleton_late_init! { MONUMENT_CONFIGS_SINGLETON, MonumentConfigs }
