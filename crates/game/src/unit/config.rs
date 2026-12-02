use common::hash::{self, PreHashedKeyMap, StringHash};
use engine::log;
use num_enum::TryFromPrimitive;
use proc_macros::DrawDebugUi;
use serde::{Deserialize, Serialize};
use strum::Display;

use crate::pathfind::NodeKind as PathNodeKind;

// ----------------------------------------------
// UnitConfigKey
// ----------------------------------------------

#[repr(u64)]
#[derive(Copy, Clone, Default, PartialEq, Eq, Debug, Display, TryFromPrimitive, Serialize, Deserialize)]
pub enum UnitConfigKey {
    #[default]
    Peasant = hash::fnv1a_from_str("peasant"),
    Runner = hash::fnv1a_from_str("runner"),
    Settler = hash::fnv1a_from_str("settler"),
    Vendor = hash::fnv1a_from_str("vendor"),
    TaxCollector = hash::fnv1a_from_str("tax_collector"),
    WaterCarrier = hash::fnv1a_from_str("water_carrier"),
    Guard = hash::fnv1a_from_str("guard"),
    FireWatcher = hash::fnv1a_from_str("fire_watcher"),
    Teacher = hash::fnv1a_from_str("teacher"),
    Actor = hash::fnv1a_from_str("actor"),
    Monk = hash::fnv1a_from_str("monk"),
    Medic = hash::fnv1a_from_str("medic"),
    Dog = hash::fnv1a_from_str("dog"),
    Bird = hash::fnv1a_from_str("bird"),
    Buffalo = hash::fnv1a_from_str("buffalo"),
    Trader = hash::fnv1a_from_str("trader"),        // A caravan (docs/plans/trade.md).
    TradeShip = hash::fnv1a_from_str("trade_ship"), // A trade ship on a river or sea route (docs/plans/trade.md).
    Raider = hash::fnv1a_from_str("raider"),        // A raid's raider (docs/plans/defence.md, §3).
    Fallen = hash::fnv1a_from_str("fallen"),        // One who fell to a raider, lying where he fell (§3a).
    Militia = hash::fnv1a_from_str("militia"),      // A garrison's spearman (docs/plans/defence.md, §5).
    Archer = hash::fnv1a_from_str("archer"),        // A fortress's militia archer (§5).
    RaiderBoat = hash::fnv1a_from_str("raider_boat"), // A naval raid's boat (docs/plans/defence.md, §7).
    Carpenter = hash::fnv1a_from_str("carpenter"),  // A carpenters' guild's specialist (docs/plans/monuments.md, §4).
    Mason = hash::fnv1a_from_str("mason"),          // A masons' guild's specialist.
}

// ----------------------------------------------
// UnitConfig
// ----------------------------------------------

#[derive(Clone, DrawDebugUi, Serialize, Deserialize)]
pub struct UnitConfig {
    pub name: String,
    pub tile_def_name: String,

    #[debug_ui(skip)]
    #[serde(skip)] // Not serialized. Computed on post_load.
    pub tile_def_name_hash: StringHash,

    // Navigation/Pathfind:
    #[serde(default)]
    pub traversable_node_kinds: PathNodeKind,
    pub movement_speed: f32, // in tiles per second.

    // A flying unit (the bird) follows a path made for it over whatever lies below: UnitNavigation
    // stops it only where its next cell is of no kind at all (off the map's tiles), whatever its
    // traversable kinds, so it flies over walls and fields too, and every step takes it as long,
    // diagonal or not, ramp or not (docs/plans/unit-movement.md, Q7).
    #[serde(default)]
    pub flies: bool,

    // The health a unit spawns with (docs/plans/defence.md, §3): raiders' strikes and arrows lower
    // it, and it falls at 0. Every unit has it; which ones can be hurt is the raids' to decide.
    #[serde(default = "default_max_health")]
    pub max_health: u16,

    // A fighter's strike (docs/plans/defence.md, §5, decision Q1): what it takes from a unit's
    // health, and how often it strikes. Nought for the city's walkers, who don't strike back.
    #[serde(default)]
    pub damage: u16,
    #[serde(default)]
    pub strike_secs: f32,
}

fn default_max_health() -> u16 {
    DEFAULT_MAX_HEALTH
}

pub const DEFAULT_MAX_HEALTH: u16 = 100;

impl Default for UnitConfig {
    #[inline]
    fn default() -> Self {
        Self {
            name: "Peasant".into(),
            tile_def_name: "peasant".into(),
            tile_def_name_hash: UnitConfigKey::Peasant as StringHash,
            traversable_node_kinds: PathNodeKind::default(),
            movement_speed: 1.66,
            flies: false,
            max_health: DEFAULT_MAX_HEALTH,
            damage: 0,
            strike_secs: 0.0,
        }
    }
}

impl UnitConfig {
    #[inline]
    pub fn is(&self, key: UnitConfigKey) -> bool {
        self.key() == key
    }

    #[inline]
    pub fn key(&self) -> UnitConfigKey {
        UnitConfigKey::try_from_primitive(self.tile_def_name_hash).unwrap()
    }

    #[inline]
    pub fn key_hash(&self) -> StringHash {
        self.tile_def_name_hash
    }

    fn post_load(&mut self, index: usize) -> bool {
        // Must have a unit name.
        if self.name.is_empty() {
            log::error!(log::channel!("config"), "UnitConfig [{index}]: Invalid empty name!");
            return false;
        }

        // Must have a tile def name.
        if self.tile_def_name.is_empty() {
            log::error!(log::channel!("config"), "UnitConfig '{}': Invalid empty TileDef name! Index: [{index}]", self.name);
            return false;
        }

        self.tile_def_name_hash = hash::fnv1a_from_str(&self.tile_def_name);
        debug_assert!(self.tile_def_name_hash != hash::NULL_HASH);

        true
    }
}

// ----------------------------------------------
// UnitConfigs
// ----------------------------------------------

#[derive(Default, Serialize, Deserialize)]
pub struct UnitConfigs {
    // Serialized data:
    configs: Vec<UnitConfig>,

    // Runtime lookup:
    #[serde(skip)]
    mapping: PreHashedKeyMap<StringHash, usize>,

    // Default fallback config:
    #[serde(skip)]
    default_unit_config: UnitConfig,
}

impl UnitConfigs {
    pub fn find_config_by_key(&'static self, unit_config: UnitConfigKey) -> &'static UnitConfig {
        let tile_def_name = if cfg!(debug_assertions) { &unit_config.to_string() } else { "" };
        self.find_config_by_hash(unit_config as StringHash, tile_def_name)
    }

    pub fn find_config_by_name(&'static self, tile_def_name: &str) -> &'static UnitConfig {
        self.find_config_by_hash(hash::fnv1a_from_str(tile_def_name), tile_def_name)
    }

    pub fn find_config_by_hash(&'static self, tile_def_name_hash: StringHash, tile_def_name: &str) -> &'static UnitConfig {
        debug_assert!(tile_def_name_hash != hash::NULL_HASH);

        match self.mapping.get(&tile_def_name_hash) {
            Some(index) => &self.configs[*index],
            None => {
                log::error!(log::channel!("config"), "Can't find UnitConfig '{tile_def_name}'!");
                &self.default_unit_config
            }
        }
    }

    fn post_load(&'static mut self) {
        for (index, config) in &mut self.configs.iter_mut().enumerate() {
            if !config.post_load(index) {
                // Entries that fail to load will not be visible in the lookup table.
                continue;
            }

            if self.mapping.insert(config.tile_def_name_hash, index).is_some() {
                log::error!(
                    log::channel!("config"),
                    "UnitConfig '{}': An entry for key '{}' ({:#X}) already exists at [{index}]!",
                    config.name,
                    config.tile_def_name,
                    config.tile_def_name_hash
                );
            }
        }
    }

    pub(crate) fn configs_mut(&mut self) -> &mut [UnitConfig] {
        &mut self.configs
    }
}

// ----------------------------------------------
// UnitConfigs Global Singleton
// ----------------------------------------------

engine::configurations! { UNIT_CONFIGS_SINGLETON, UnitConfigs, "units/configs" }
