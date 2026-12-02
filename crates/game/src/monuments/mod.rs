// Heritage monuments and the guilds that build them (docs/plans/monuments.md, milestone MG; GDD
// 5.15): a mission offers a monument, the player places it once on its site, and it's built stage
// by stage from materials the storage yards deliver and work the guilds' specialists do. The data
// is each realm's file (config.rs); the game's state is sim::CityMonuments.

pub mod config;

pub use config::{MonumentConfigs, MonumentDef, MonumentStageDef, RealmMonumentsDef};
use engine::ui::text::{self, UiTextCategory};

use crate::realm::Realm;

// A monument's stages, from its realm's file; 0 for a monument no file has.
pub fn stage_count(id: &str) -> u32 {
    MonumentConfigs::get_or_load().monument(id).map_or(0, |def| def.stages.len() as u32)
}

// A monument's name in the current language: "Temple of Learning".
pub fn monument_name(id: &str) -> String {
    text::get(UiTextCategory::Realm, &config::monument_name_key(id)).to_string()
}

// A stage's name in the current language: "The gate".
pub fn stage_name(monument: &str, stage: &str) -> String {
    text::get(UiTextCategory::Realm, &config::stage_name_key(monument, stage)).to_string()
}

// A specialty's name in the current language, in its realm's words: "Carpenters".
pub fn specialty_name(realm: Realm, id: &str) -> String {
    text::get(UiTextCategory::Realm, &config::specialty_name_key(realm, id)).to_string()
}
