use std::collections::HashMap;

use common::hash::{self, PreHashedKeyMap, StringHash};
use engine::{log, ui::UiSystem};
use serde::{Deserialize, Serialize};

use super::{
    BuildingArchetype,
    BuildingArchetypeKind,
    BuildingKind,
    house::{HouseBuilding, HouseConfig, HouseLevel, HouseLevelConfig},
    producer::{ProducerBuilding, ProducerConfig},
    risks::RiskRates,
    service::{ServiceBuilding, ServiceConfig},
    storage::{StorageBuilding, StorageConfig},
};
use crate::{
    sim::{
        RandomGenerator,
        resources::{RESOURCE_KIND_COUNT, ServiceKind},
    },
    tile::sets::TileDef,
};

// ----------------------------------------------
// BuildingConfig
// ----------------------------------------------

pub trait BuildingConfig {
    fn building_kind(&self) -> BuildingKind;
    // How fast its fire and collapse risks build up (building::risks); the config's `risks` block.
    fn risk_rates(&self) -> &RiskRates;
    fn archetype_kind(&self) -> BuildingArchetypeKind;
    fn tile_def_name_hash(&self) -> StringHash;
    fn post_load(&mut self, index: usize) -> bool;
    fn draw_debug_ui(&self, ui_sys: &UiSystem);
}

macro_rules! building_config {
    // A config without risks of its own (HouseConfig: a house's come from its level's config).
    ($config_struct:ident, no_risks) => {
        $crate::building::config::building_config!(@impl $config_struct, |_this| &$crate::building::risks::RiskRates::ZERO);
    };
    ($config_struct:ident) => {
        $crate::building::config::building_config!(@impl $config_struct, |this| &this.risks);
    };
    (@impl $config_struct:ident, |$this:ident| $risks:expr) => {
        impl $crate::building::config::BuildingConfig for $config_struct {
            #[inline]
            fn building_kind(&self) -> $crate::building::BuildingKind {
                self.kind
            }

            #[inline]
            fn risk_rates(&self) -> &$crate::building::risks::RiskRates {
                let $this = self;
                $risks
            }

            #[inline]
            fn archetype_kind(&self) -> $crate::building::BuildingArchetypeKind {
                self.kind.archetype_kind()
            }

            #[inline]
            fn tile_def_name_hash(&self) -> StringHash {
                debug_assert!(self.tile_def_name_hash != common::hash::NULL_HASH);
                self.tile_def_name_hash
            }

            fn post_load(&mut self, index: usize) -> bool {
                use common::hash;
                use engine::log;

                // Must have a building name.
                if self.name.is_empty() {
                    log::error!(log::channel!("config"), "{} [{index}]: Invalid empty name!", stringify!($config_struct));
                    return false;
                }

                // Must have a tile def name.
                if self.tile_def_name.is_empty() {
                    log::error!(
                        log::channel!("config"),
                        "{} '{}': Invalid empty TileDef name! Index: [{index}]",
                        stringify!($config_struct),
                        self.name
                    );
                    return false;
                }

                self.tile_def_name_hash = hash::fnv1a_from_str(&self.tile_def_name);
                debug_assert!(self.tile_def_name_hash != hash::NULL_HASH);
                true
            }

            // Config structs are static & read-only, so clone into a local mutable
            // copy to satisfy the `&mut self` DrawDebugUi display path (nothing is
            // actually mutated when displaying read-only fields). Requires the config
            // struct to derive `DrawDebugUi` and `Clone`.
            fn draw_debug_ui(&self, ui_sys: &engine::ui::UiSystem) {
                let mut config_copy = self.clone();
                engine::ui::DrawDebugUi::draw_debug_ui_with_header(&mut config_copy, "Config", ui_sys);
            }
        }
    };
}

pub(crate) use building_config;

// ----------------------------------------------
// BuildingConfigEntry
// ----------------------------------------------

struct BuildingConfigEntry {
    archetype_kind: BuildingArchetypeKind,
    index: usize,
}

impl BuildingConfigEntry {
    fn instantiate_archetype(
        &'static self,
        configs: &'static BuildingConfigs,
        rng: &mut RandomGenerator,
    ) -> (BuildingKind, BuildingArchetype) {
        match self.archetype_kind {
            BuildingArchetypeKind::ProducerBuilding => {
                let producer_config = &configs.producer_configs[self.index];
                debug_assert!(producer_config.kind.intersects(BuildingKind::producers()));
                (producer_config.kind, BuildingArchetype::from(ProducerBuilding::new(producer_config, rng)))
            }
            BuildingArchetypeKind::StorageBuilding => {
                let storage_config = &configs.storage_configs[self.index];
                debug_assert!(storage_config.kind.intersects(BuildingKind::storage()));
                (storage_config.kind, BuildingArchetype::from(StorageBuilding::new(storage_config)))
            }
            BuildingArchetypeKind::ServiceBuilding => {
                let service_config = &configs.service_configs[self.index];
                debug_assert!(service_config.kind.intersects(BuildingKind::services()));
                (service_config.kind, BuildingArchetype::from(ServiceBuilding::new(service_config)))
            }
            BuildingArchetypeKind::HouseBuilding => {
                let house_config = &configs.house_config;
                let house_level_config = &configs.house_levels[self.index];
                (
                    BuildingKind::House,
                    BuildingArchetype::from(HouseBuilding::new(house_level_config.level, house_config, configs, rng)),
                )
            }
        }
    }
}

// ----------------------------------------------
// BuildingConfigs
// ----------------------------------------------

#[derive(Default, Serialize, Deserialize)]
pub struct BuildingConfigs {
    // Serialized data:
    house_config: HouseConfig,
    house_levels: Vec<HouseLevelConfig>, // [HouseLevel::COUNT]

    producer_configs: Vec<ProducerConfig>,
    service_configs: Vec<ServiceConfig>,
    storage_configs: Vec<StorageConfig>,

    // Runtime lookup:
    #[serde(skip)]
    tile_def_mapping: PreHashedKeyMap<StringHash, BuildingConfigEntry>, // tile_def.name => (kind, index)

    #[serde(skip)]
    service_mapping: HashMap<ServiceKind, usize>, // ServiceKind => service_configs[index]

    #[serde(skip)]
    storage_mapping: HashMap<BuildingKind, usize>, // BuildingKind => storage_configs[index]

    // Default fallback configs:
    #[serde(skip)]
    default_house_level_config: HouseLevelConfig,

    #[serde(skip)]
    default_producer_config: ProducerConfig,

    #[serde(skip)]
    default_service_config: ServiceConfig,

    #[serde(skip)]
    default_storage_config: StorageConfig,
}

impl BuildingConfigs {
    #[inline]
    pub fn house_config(&'static self) -> &'static HouseConfig {
        &self.house_config
    }

    pub fn find_house_level_config(&'static self, level: HouseLevel) -> &'static HouseLevelConfig {
        let index = level as usize;

        if index < self.house_levels.len() {
            let config = &self.house_levels[index];
            debug_assert!(config.kind == BuildingKind::House);
            return config;
        }

        log::error!(log::channel!("config"), "Can't find HouseLevelConfig for level {level}!");
        &self.default_house_level_config
    }

    pub fn find_producer_config(
        &'static self,
        kind: BuildingKind,
        tile_def_name_hash: StringHash,
        tile_def_name: &str,
    ) -> &'static ProducerConfig {
        debug_assert!(kind.is_single_building());
        debug_assert!(tile_def_name_hash != hash::NULL_HASH);

        match self.tile_def_mapping.get(&tile_def_name_hash) {
            Some(entry) => {
                debug_assert!(entry.archetype_kind == BuildingArchetypeKind::ProducerBuilding);
                if entry.archetype_kind == kind.archetype_kind() {
                    let config = &self.producer_configs[entry.index];
                    debug_assert!(config.kind.is_single_building() && config.kind.intersects(BuildingKind::producers()));
                    if config.kind == kind {
                        return config;
                    }
                }
                log::error!(log::channel!("config"), "Invalid ProducerConfig kind ({kind}) for '{tile_def_name}'.");
                &self.default_producer_config
            }
            None => {
                log::error!(log::channel!("config"), "Can't find ProducerConfig for {kind} | '{tile_def_name}'.");
                &self.default_producer_config
            }
        }
    }

    pub fn find_service_config(&'static self, kind: ServiceKind) -> &'static ServiceConfig {
        debug_assert!(kind.is_single_building());

        match self.service_mapping.get(&kind) {
            Some(index) => {
                let config = &self.service_configs[*index];
                debug_assert!(config.kind.is_single_building() && config.kind == kind);
                config
            }
            None => {
                log::error!(log::channel!("config"), "Can't find ServiceConfig for {kind}!");
                &self.default_service_config
            }
        }
    }

    // The service config of the building placed as `tile_def`, None if it isn't a service. A kind
    // with a config per tile (BuildingKind::per_tile_configs) is looked up this way.
    pub fn find_service_config_for_tile(&'static self, tile_def: &TileDef) -> Option<&'static ServiceConfig> {
        match self.tile_def_mapping.get(&tile_def.hash) {
            Some(entry) if entry.archetype_kind == BuildingArchetypeKind::ServiceBuilding => {
                self.service_configs.get(entry.index)
            }
            _ => None,
        }
    }

    pub fn find_storage_config(&'static self, kind: BuildingKind) -> &'static StorageConfig {
        debug_assert!(kind.is_single_building());

        match self.storage_mapping.get(&kind) {
            Some(index) => {
                let config = &self.storage_configs[*index];
                debug_assert!(config.kind.is_single_building() && config.kind == kind);
                config
            }
            None => {
                log::error!(log::channel!("config"), "Can't find StorageConfig for {kind}!");
                &self.default_storage_config
            }
        }
    }

    pub fn new_building_archetype_for_tile_def(
        &'static self,
        tile_def: &TileDef,
        rng: &mut RandomGenerator,
    ) -> Result<(BuildingKind, BuildingArchetype), String> {
        debug_assert!(tile_def.hash != hash::NULL_HASH);

        match self.tile_def_mapping.get(&tile_def.hash) {
            Some(entry) => Ok(entry.instantiate_archetype(self, rng)),
            None => Err(format!("Can't find Building config for TileDef '{}'", tile_def.name)),
        }
    }

    pub fn find_building_archetype_kind_for_tile_def(&'static self, tile_def: &TileDef) -> Option<BuildingArchetypeKind> {
        debug_assert!(tile_def.hash != hash::NULL_HASH);

        self.tile_def_mapping.get(&tile_def.hash).map(|entry| entry.archetype_kind)
    }

    fn post_load(&'static mut self) {
        self.house_config.kind = BuildingKind::House;
        self.house_config.post_load(0);

        // Build the per-resource consumption rate lookup. Kinds not listed in
        // `consumption_rates` keep the default rate (units per resident per month).
        self.house_config.consumption_rate_table = [super::house::DEFAULT_CONSUMPTION_RATE; RESOURCE_KIND_COUNT];
        for &(kind, rate) in &self.house_config.consumption_rates {
            if !kind.is_single_resource() {
                log::error!(
                    log::channel!("config"),
                    "HouseConfig consumption_rates: '{}' is not a single resource kind; ignored.",
                    kind
                );
                continue;
            }
            self.house_config.consumption_rate_table[kind.index()] = rate;
        }

        if self.house_levels.len() != HouseLevel::count() {
            log::error!(
                log::channel!("config"),
                "BuildingConfigs: Unexpected House Level count: {} vs {}",
                self.house_levels.len(),
                HouseLevel::count()
            );
        }

        // HOUSE LEVELS:
        for (index, config) in &mut self.house_levels.iter_mut().enumerate() {
            config.kind = BuildingKind::House;

            if !config.post_load(index) {
                // Entries that fail to load will not be visible in the lookup table.
                continue;
            }

            let entry = BuildingConfigEntry { archetype_kind: BuildingArchetypeKind::HouseBuilding, index };

            if self.tile_def_mapping.insert(config.tile_def_name_hash, entry).is_some() {
                log::error!(
                    log::channel!("config"),
                    "HouseLevelConfig '{}': An entry for key '{}' ({:#X}) already exists at [{index}]!",
                    config.name,
                    config.tile_def_name,
                    config.tile_def_name_hash
                );
            }
        }

        // PRODUCERS:
        for (index, config) in &mut self.producer_configs.iter_mut().enumerate() {
            if !config.kind.intersects(BuildingKind::producers()) || !config.kind.is_single_building() {
                log::error!(
                    log::channel!("config"),
                    "ProducerConfig '{}': Invalid BuildingKind: {}.",
                    config.name,
                    config.kind
                );
                continue;
            }

            if !config.post_load(index) {
                // Entries that fail to load will not be visible in the lookup table.
                continue;
            }

            let entry = BuildingConfigEntry { archetype_kind: BuildingArchetypeKind::ProducerBuilding, index };

            if self.tile_def_mapping.insert(config.tile_def_name_hash, entry).is_some() {
                log::error!(
                    log::channel!("config"),
                    "ProducerConfig '{}': An entry for key '{}' ({:#X}) already exists at [{index}]!",
                    config.name,
                    config.tile_def_name,
                    config.tile_def_name_hash
                );
            }
        }

        // SERVICES:
        for (index, config) in &mut self.service_configs.iter_mut().enumerate() {
            if !config.kind.intersects(BuildingKind::services()) || !config.kind.is_single_building() {
                log::error!(
                    log::channel!("config"),
                    "ServiceConfig '{}': Invalid BuildingKind: {}.",
                    config.name,
                    config.kind
                );
                continue;
            }

            if !config.post_load(index) {
                // Entries that fail to load will not be visible in the lookup table.
                continue;
            }

            let entry = BuildingConfigEntry { archetype_kind: BuildingArchetypeKind::ServiceBuilding, index };

            if self.tile_def_mapping.insert(config.tile_def_name_hash, entry).is_some() {
                log::error!(
                    log::channel!("config"),
                    "ServiceConfig '{}': An entry for key '{}' ({:#X}) already exists at [{index}]!",
                    config.name,
                    config.tile_def_name,
                    config.tile_def_name_hash
                );
            }

            // A kind whose buildings each have their own config (a monument per tile) keeps the
            // first by kind; its buildings find theirs by their tile (find_service_config_for_tile).
            if config.kind.intersects(BuildingKind::per_tile_configs()) {
                self.service_mapping.entry(config.kind).or_insert(index);
            } else if self.service_mapping.insert(config.kind, index).is_some() {
                log::error!(
                    log::channel!("config"),
                    "ServiceConfig '{}': An entry for kind {} already exists at [{index}]!",
                    config.name,
                    config.kind
                );
            }
        }

        // STORAGE:
        for (index, config) in &mut self.storage_configs.iter_mut().enumerate() {
            if !config.kind.intersects(BuildingKind::storage()) || !config.kind.is_single_building() {
                log::error!(
                    log::channel!("config"),
                    "StorageConfig '{}': Invalid BuildingKind: {}.",
                    config.name,
                    config.kind
                );
                continue;
            }

            if !config.post_load(index) {
                // Entries that fail to load will not be visible in the lookup table.
                continue;
            }

            let entry = BuildingConfigEntry { archetype_kind: BuildingArchetypeKind::StorageBuilding, index };

            if self.tile_def_mapping.insert(config.tile_def_name_hash, entry).is_some() {
                log::error!(
                    log::channel!("config"),
                    "StorageConfig '{}': An entry for key '{}' ({:#X}) already exists at [{index}]!",
                    config.name,
                    config.tile_def_name,
                    config.tile_def_name_hash
                );
            }

            if self.storage_mapping.insert(config.kind, index).is_some() {
                log::error!(
                    log::channel!("config"),
                    "StorageConfig '{}': An entry for kind {} already exists at [{index}]!",
                    config.name,
                    config.kind
                );
            }
        }
    }

    pub(crate) fn house_config_mut(&mut self) -> &mut HouseConfig {
        &mut self.house_config
    }

    pub(crate) fn house_levels_mut(&mut self) -> &mut [HouseLevelConfig] {
        &mut self.house_levels
    }

    pub fn producer_configs(&self) -> &[ProducerConfig] {
        &self.producer_configs
    }

    pub(crate) fn producer_configs_mut(&mut self) -> &mut [ProducerConfig] {
        &mut self.producer_configs
    }

    pub(crate) fn service_configs_mut(&mut self) -> &mut [ServiceConfig] {
        &mut self.service_configs
    }

    pub(crate) fn storage_configs_mut(&mut self) -> &mut [StorageConfig] {
        &mut self.storage_configs
    }
}

// ----------------------------------------------
// BuildingConfigs Global Singleton
// ----------------------------------------------

engine::configurations! { BUILDING_CONFIGS_SINGLETON, BuildingConfigs, "buildings/configs" }
