// A campaign mission's events (docs/plans/missions-1-5.md, §5): messages that teach, each sent
// once, when its trigger holds. The mission data lists them (MissionDef::events), the campaign's
// progress keeps the ids fired (CampaignProgress::events_fired, saved with the session), and
// GameLoop::run_mission_events posts the ones due, as MessageKind::Advice lines with their popups.

use engine::ui::text::{self, UiTextCategory};

use super::{CampaignManager, active_mission, config::CampaignConfigs};
use crate::{
    building::BuildingKindAndId,
    campaign::config::{MissionEventDef, MissionEventTarget, MissionEventTrigger},
    messages::{EventPopup, Message, MessageKind, MessageTarget},
    sim::Simulation,
    tile::{TileKind, TileMap},
    world::World,
};

// The events fired so far in the mission being played.
pub fn fired() -> Vec<String> {
    if !CampaignManager::is_initialized() {
        return Vec::new();
    }
    CampaignManager::get().progress.events_fired.clone()
}

// Records an event fired, so it isn't sent again.
pub fn mark_fired(id: &str) {
    let fired = &mut CampaignManager::get_mut().progress.events_fired;
    if !fired.iter().any(|fired| fired == id) {
        fired.push(id.to_string());
    }
}

// The mission being played's events: all of them, with whether each has fired.
pub fn all() -> Vec<(MissionEventDef, bool)> {
    let fired = fired();
    mission_events()
        .into_iter()
        .map(|event| {
            let was_fired = fired.contains(&event.id);
            (event, was_fired)
        })
        .collect()
}

fn mission_events() -> Vec<MissionEventDef> {
    let Some(active) = active_mission() else {
        return Vec::new();
    };
    CampaignConfigs::get()
        .mission(active.campaign_id, active.mission_index)
        .map(|mission| mission.events.clone())
        .unwrap_or_default()
}

// The events whose triggers hold now and that haven't fired, in the mission's order. None once the
// mission is finished or lost, nor while its start waits for its map (the session in hand is the
// one before it, whose log the switch empties).
pub fn due(world: &World, tile_map: &TileMap, sim: &Simulation) -> Vec<MissionEventDef> {
    if super::is_mission_start_pending() {
        return Vec::new();
    }
    let Some(active) = active_mission() else {
        return Vec::new();
    };
    if active.completed || sim.ratings().failure().is_some() {
        return Vec::new();
    }
    let Some(mission) = CampaignConfigs::get().mission(active.campaign_id, active.mission_index) else {
        return Vec::new();
    };
    let fired = fired();
    mission
        .events
        .iter()
        .filter(|event| !fired.contains(&event.id))
        .filter(|event| match &event.when {
            MissionEventTrigger::Start => true,
            MissionEventTrigger::Month(month) => sim.calendar().months_elapsed() >= *month,
            MissionEventTrigger::Population(count) => world.stats().population.total >= *count,
            MissionEventTrigger::GoalMet(goal) => {
                mission.requirements.goals.get(*goal).is_some_and(|goal| goal.is_met(world.stats()))
            }
            MissionEventTrigger::Built(tile) => has_tile(world, tile_map, tile),
        })
        .cloned()
        .collect()
}

// A finished building of the tile `name`, or any tile of it (a road, a field) on the map.
fn has_tile(world: &World, tile_map: &TileMap, name: &str) -> bool {
    let mut found = false;
    for kinds in [TileKind::Terrain, TileKind::AllObjectKinds] {
        tile_map.for_each_tile(kinds, |_, tile| {
            if found || tile.is(TileKind::Blocker) || tile.tile_def().name != name {
                return;
            }
            found = !tile.is(TileKind::Building)
                || world.find_building_for_tile(tile).is_some_and(|building| !building.is_under_construction());
        });
        if found {
            return true;
        }
    }
    false
}

// The message an event sends: its line, where it takes the player, and its popup if it has one.
pub fn message(event: &MissionEventDef, world: &World, tile_map: &TileMap) -> Message {
    let target = event.target.as_ref().and_then(|target| match target {
        MissionEventTarget::Cell([x, y]) => Some(MessageTarget::Cell(common::coords::Cell::new(*x, *y))),
        MissionEventTarget::Page(page) => {
            crate::menu::dialog::city_book::page_ids().find(|id| id == page).map(MessageTarget::CityPage)
        }
        MissionEventTarget::WorldMap => Some(MessageTarget::WorldMap(None)),
        MissionEventTarget::Building(name) => {
            find_building(world, tile_map, name).map(|(building, cell)| MessageTarget::Building(building, cell))
        }
    });
    let popup = event.popup.as_ref().map(|popup| EventPopup {
        kicker: text::get(UiTextCategory::Messages, "mission_event.kicker").to_string(),
        title: text::get(UiTextCategory::Messages, &popup.title).to_string(),
        text: text::get(UiTextCategory::Messages, &popup.text).to_string(),
        icon: MessageKind::Advice.icon().to_string(),
        lines: Vec::new(),
    });
    Message::new(MessageKind::Advice, text::get(UiTextCategory::Messages, &event.message))
        .with_target(target)
        .with_popup(popup)
}

fn find_building(world: &World, tile_map: &TileMap, name: &str) -> Option<(BuildingKindAndId, common::coords::Cell)> {
    let mut found = None;
    tile_map.for_each_tile(TileKind::Building, |_, tile| {
        if found.is_some() || tile.tile_def().name != name {
            return;
        }
        if let Some(building) = world.find_building_for_tile(tile).filter(|building| !building.is_under_construction()) {
            found = Some((building.kind_and_id(), building.base_cell()));
        }
    });
    found
}
