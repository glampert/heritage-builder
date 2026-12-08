// The maps a custom game can start on, and the starting treasuries it offers, from
// assets/configs/game/maps.json:
//
// - `maps`: each with an `id` (saves name the map by it), a `name` (the Menu string `map.<id>`, if
//   en.json has one, wins: MapDef::display_name) and a `source`: a Blank map with its default
//   width, height and terrain (the player picks them), a map file (crate::map, by its id under
//   assets/maps) or a save's map (by its name in saves/; listed only while that save is there).
//   TODO(realm-ui): real custom maps, made for it, in place of the sample saves' test maps and the
//   debug maps (which turn on their cheats, as session.load_map does; a custom game keeps the
//   player's).
//   A map may name the partners a game on it trades with (`trade`, as a mission's block).
// - `starting_treasury`: the gold choices, and the one picked at first.
// - `goal_sets`: what a custom game can aim for besides the Sandbox, which has no goals
//   (docs/plans/ratings.md, §7): each an `id` (saves name the set by it), a `name` (the Menu string
//   `goal_set.<id>`, if en.json has one, wins: GoalSetDef::display_name) and its `requirements`, as
//   a mission's: goals and an optional time limit. Checked as they load (MapConfigs::post_load).

use common::hash;
use engine::{
    log,
    save::storage,
    ui::text::{self, UiTextCategory},
};
use serde::{Deserialize, Serialize};

use super::{BLANK_MAP_SIZES, blank_terrain};
use crate::campaign::config::MissionRequirements;

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MapConfigs {
    pub maps: Vec<MapDef>,
    pub starting_treasury: TreasuryDef,
    pub goal_sets: Vec<GoalSetDef>,
}

// A custom game's goals (docs/plans/ratings.md, §7): met, they open its short debrief
// (CustomGameComplete).
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoalSetDef {
    pub id: String,
    pub name: String,
    pub requirements: MissionRequirements,
}

impl GoalSetDef {
    // Its name as the player reads it: the Menu string `goal_set.<id>` (en.json), else its `name`.
    pub fn display_name(&self) -> &str {
        let key = format!("goal_set.{}", self.id);
        text::find_str(UiTextCategory::Menu, hash::fnv1a_from_str(&key)).unwrap_or(&self.name)
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapDef {
    pub id: String,
    pub name: String,
    pub source: MapSource,
    // The partners a game on it trades with (docs/plans/trade.md, §1), cities of its realm's world
    // map. None: every partner of that map with a land route, their routes closed.
    #[serde(default)]
    pub trade: Option<crate::campaign::config::MissionTradeDef>,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum MapSource {
    // An empty map of one terrain: its default size and terrain ("grass", "dirt" or "water").
    Blank { width: i32, height: i32, terrain: String },
    // A map file (crate::map) by its id under assets/maps: "debug/hamlet".
    Map { map: String },
    SaveGame { save_file: String },
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TreasuryDef {
    pub choices: Vec<u32>,
    pub default: u32,
}

impl Default for TreasuryDef {
    fn default() -> Self {
        Self { choices: vec![1000, 2500, 5000, 10000, 25000], default: 5000 }
    }
}

impl MapDef {
    // Its name as the player reads it: the Menu string `map.<id>` (en.json), else its `name`.
    pub fn display_name(&self) -> &str {
        let key = format!("map.{}", self.id);
        text::find_str(UiTextCategory::Menu, hash::fnv1a_from_str(&key)).unwrap_or(&self.name)
    }

    pub fn is_blank(&self) -> bool {
        matches!(self.source, MapSource::Blank { .. })
    }

    // Whether it can be played now: a save's map only while the save is in saves/ (`saves`, its
    // list).
    fn is_available(&self, saves: &[String]) -> bool {
        match &self.source {
            MapSource::SaveGame { save_file } => saves.iter().any(|save| save == save_file),
            _ => true,
        }
    }
}

impl MapConfigs {
    // Leaves out maps with an id another has and preset maps with no such preset (the presets
    // would start the last one in its place), and keeps blank maps' defaults within the sizes the
    // dialog offers. Called once the file has loaded.
    pub fn post_load(&mut self) {
        let mut seen: Vec<String> = Vec::new();
        self.maps.retain(|map| {
            if map.id.is_empty() || seen.contains(&map.id) {
                log::error!(
                    log::channel!("game"),
                    "maps.json: a map with an empty or repeated id ('{}') is left out.",
                    map.id
                );
                return false;
            }
            if let MapSource::Map { map: file } = &map.source
                && !engine::file_sys::exists(crate::map::MapFile::file_path(file))
            {
                log::error!(
                    log::channel!("game"),
                    "maps.json: the map '{}' names no map file '{file}'; it's left out.",
                    map.id
                );
                return false;
            }
            seen.push(map.id.clone());
            true
        });
        for map in &mut self.maps {
            if let MapSource::Blank { width, height, terrain } = &mut map.source {
                *width = nearest_blank_size(*width);
                *height = nearest_blank_size(*height);
                *terrain = blank_terrain(terrain).to_string().to_lowercase();
            }
        }
        if self.starting_treasury.choices.is_empty() {
            self.starting_treasury = TreasuryDef::default();
        }
        let mut seen: Vec<String> = Vec::new();
        self.goal_sets.retain(|set| {
            let mut problems = set.requirements.problems();
            if set.id.is_empty() || seen.contains(&set.id) {
                problems.push("an empty or repeated id".to_string());
            }
            if set.requirements.goals.is_empty() {
                problems.push("no goals (the Sandbox is the game without them)".to_string());
            }
            if !problems.is_empty() {
                log::error!(
                    log::channel!("game"),
                    "maps.json: the goal set '{}' is left out: {}.",
                    set.id,
                    problems.join("; ")
                );
                return false;
            }
            seen.push(set.id.clone());
            true
        });
    }

    // The maps a custom game can start on now, in the file's order.
    pub fn available_maps(&self) -> Vec<MapDef> {
        let saves: Vec<String> = storage::list_save_files().iter().map(|file| file.to_string_lossy().into_owned()).collect();
        self.maps.iter().filter(|map| map.is_available(&saves)).cloned().collect()
    }

    // The map with that id, if the file has one.
    pub fn map(&self, id: &str) -> Option<&MapDef> {
        self.maps.iter().find(|map| map.id == id)
    }

    // The goal set with that id, if the file has one.
    pub fn goal_set(&self, id: &str) -> Option<&GoalSetDef> {
        self.goal_sets.iter().find(|set| set.id == id)
    }

    // The index in the treasury choices of the default one.
    pub fn default_treasury_index(&self) -> usize {
        let treasury = &self.starting_treasury;
        treasury.choices.iter().position(|gold| *gold == treasury.default).unwrap_or(0)
    }
}

// The size among BLANK_MAP_SIZES nearest `size`.
pub fn nearest_blank_size(size: i32) -> i32 {
    BLANK_MAP_SIZES.into_iter().min_by_key(|choice| (choice - size).abs()).unwrap_or(BLANK_MAP_SIZES[0])
}

engine::configurations! { MAP_CONFIGS_SINGLETON, MapConfigs, "game/maps" }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_sizes_snap() {
        assert_eq!(nearest_blank_size(64), 64);
        assert_eq!(nearest_blank_size(100), 96);
        assert_eq!(nearest_blank_size(10), 64);
        assert_eq!(nearest_blank_size(1000), 256);
    }

    #[test]
    fn saves_maps_need_their_save() {
        let map = MapDef {
            id: "isle".into(),
            name: "Isle".into(),
            source: MapSource::SaveGame { save_file: "tiny_island".into() },
            trade: None,
        };
        assert!(map.is_available(&["tiny_island".to_string()]));
        assert!(!map.is_available(&["other".to_string()]));
        let blank = MapDef {
            id: "blank".into(),
            name: "Blank".into(),
            source: MapSource::Blank { width: 64, height: 64, terrain: "grass".into() },
            trade: None,
        };
        assert!(blank.is_available(&[]));
    }

    #[test]
    fn file_maps_need_their_file() {
        let file_map = |id: &str, map: &str| MapDef {
            id: id.into(),
            name: id.into(),
            source: MapSource::Map { map: map.into() },
            trade: None,
        };
        let mut configs = MapConfigs {
            maps: vec![file_map("farm", "debug/hamlet"), file_map("nowhere", "debug/nowhere")],
            ..Default::default()
        };
        configs.post_load();
        let ids: Vec<&str> = configs.maps.iter().map(|map| map.id.as_str()).collect();
        assert_eq!(ids, ["farm"]);
    }

    #[test]
    fn goal_sets_are_checked() {
        let set = |id: &str, json: &str| GoalSetDef {
            id: id.into(),
            name: id.into(),
            requirements: serde_json::from_str(json).unwrap(),
        };
        let population = r#"{"goals": [{"Population": {"min": 100}}]}"#;
        let mut configs = MapConfigs {
            goal_sets: vec![
                set("town", population),
                set("town", population),                                   // Repeated.
                set("", population),                                       // No id.
                set("idle", r#"{"goals": []}"#),                           // No goals.
                set("quick", r#"{"goals": [], "time_limit_months": 12}"#), // A limit alone.
                set("high", r#"{"goals": [{"Rating": {"rating": "culture", "min": 150}}]}"#), // Past 100.
                set("timed", r#"{"goals": [{"Population": {"min": 50}}], "time_limit_months": 24}"#),
            ],
            ..Default::default()
        };
        configs.post_load();
        let ids: Vec<&str> = configs.goal_sets.iter().map(|set| set.id.as_str()).collect();
        assert_eq!(ids, ["town", "timed"]);
        assert_eq!(configs.goal_set("timed").and_then(|set| set.requirements.time_limit_months), Some(24));
        assert!(configs.goal_set("idle").is_none());
    }
}
