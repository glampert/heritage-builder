// ----------------------------------------------
// Campaign / Mission Progression
// ----------------------------------------------
//
// Campaign progress lives in a session-external singleton (`CampaignManager`)
// because loading a mission map replaces the entire `GameSession` (incl. the
// `Simulation` and `GameSystems`), which would otherwise wipe progress stored
// inside the session. To still persist progress into the player's own saves,
// the session snapshots this singleton on save and restores it on load.
//
// The manager is a pure state machine: it never touches `GameLoop`/`Engine`.
// Functions that change the active mission return the `MissionMap` to load and
// the caller (UI layer) performs the actual load. This keeps the manager fully
// unit-testable in the headless test harness.

pub mod bootstrap;
pub mod config;
pub mod events;
pub mod preview;
pub mod stele;

use config::{
    CampaignConfigs,
    MissionDistinctionDef,
    MissionFaithDef,
    MissionFinanceDef,
    MissionFloodsDef,
    MissionMap,
    MissionRisksDef,
    MissionTradeDef,
};
use engine::log;
use serde::{Deserialize, Serialize};

use crate::{
    cheats,
    config::GameConfigs,
    sim::{CalendarSettings, SimContext, ratings::FailureSwitches},
};

// ----------------------------------------------
// Campaign progress & prompts
// ----------------------------------------------

// Serialized via the session snapshot so a mid-mission save resumes the campaign.
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct CampaignProgress {
    pub active: Option<ActiveMission>,
    // The active mission's events fired so far, by id (docs/plans/missions-1-5.md, §5): emptied as a
    // mission starts.
    pub events_fired: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ActiveMission {
    pub campaign_id: usize,
    pub mission_index: usize,
    // True once the mission goals were met and acknowledged; prevents re-prompting
    // when the player chose to keep playing the completed mission.
    pub completed: bool,
}

// A mission whose goals were met, and the ids of the distinctions it earned then
// (ratings::distinctions::earned).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FinishedMission {
    pub campaign_id: usize,
    pub mission_index: usize,
    pub distinctions: Vec<String>,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum CampaignPrompt {
    MissionComplete,
    CampaignComplete,
    // The mission was lost (CityRatings::failure; ratings::check_failure): the failure screen.
    // A custom game with its Failure switch on is lost the same way.
    MissionFailed,
    // A custom game's goals were met (custom_game::tick): its short debrief.
    CustomGameComplete,
}

// ----------------------------------------------
// CampaignManager (singleton)
// ----------------------------------------------

pub struct CampaignManager {
    progress: CampaignProgress,
    pending_prompt: Option<CampaignPrompt>,
    // Set while a campaign-driven mission load is in flight, so the loaded base
    // map's (empty) progress snapshot does not clobber the intended active mission.
    suppress_snapshot_restore: bool,
    // The progress before that mission start, which cancel_mission_start puts back if its map
    // doesn't load.
    progress_before_start: CampaignProgress,
    // Missions whose goals were met since GameLoop last took them, with the distinctions they
    // earned: the player's profile records them (take_finished_missions).
    finished_missions: Vec<FinishedMission>,
    // The mission being played, once its goals were met, with the distinctions it earned: what the
    // debrief shows, since the profile records them a frame later (distinctions_awarded). Runtime
    // only: a session change drops it.
    award: Option<FinishedMission>,
    // A mission's map has loaded: the in-game menus open its briefing (take_pending_briefing),
    // before any prompt (a mission finished at once waits for the briefing's Begin).
    briefing_pending: bool,
}

impl CampaignManager {
    fn new() -> Self {
        Self {
            progress: CampaignProgress::default(),
            pending_prompt: None,
            suppress_snapshot_restore: false,
            progress_before_start: CampaignProgress::default(),
            finished_missions: Vec::new(),
            award: None,
            briefing_pending: false,
        }
    }
}

common::singleton_late_init! { CAMPAIGN_MANAGER_SINGLETON, CampaignManager }

// ----------------------------------------------
// Public free-function API (GameLoop-free)
// ----------------------------------------------

pub fn initialize() {
    if CampaignManager::is_initialized() {
        return; // Initialize only once.
    }
    CampaignManager::initialize(CampaignManager::new());
}

// Clear all campaign state (e.g. quitting to main menu or starting a sandbox game). The missions
// finished but not yet taken stay queued for the profile: an automation command can reset the
// campaign in the frame a mission finishes (a time.fast_forward, then a session.new_map), before
// GameLoop takes them.
pub fn reset() {
    let mgr = CampaignManager::get_mut();
    let finished_missions = std::mem::take(&mut mgr.finished_missions);
    *mgr = CampaignManager { finished_missions, ..CampaignManager::new() };
}

// Which tiles the player may build (docs/plans/missions-1-5.md, §2): those the campaign mission
// being played offers (CampaignDef::offered_tiles), else every one: outside a campaign, in a
// campaign without unlocks, in the developer editor and under the `unlock_all` cheat. The build
// palette leaves the others out, and placement refuses them (TilePlacementErrReason::Locked).
pub struct BuildingAvailability {
    offered: Option<Vec<String>>, // None: every tile.
}

impl BuildingAvailability {
    // What the game being played allows.
    pub fn current() -> Self {
        let offered = Self::current_mission().and_then(|(campaign_id, mission_index)| {
            let campaign = CampaignConfigs::get().campaign(campaign_id)?;
            campaign.offered_tiles(mission_index).map(|tiles| tiles.into_iter().map(str::to_string).collect())
        });
        Self { offered }
    }

    // The mission whose unlocks decide what may be built now (campaign id and mission index), None
    // for every tile. It changes as a session switch restores a save's mission, after the HUD may
    // have been built: the build palette builds its column again when it does.
    pub fn current_mission() -> Option<(usize, usize)> {
        let in_dev_editor = crate::GameLoop::is_initialized()
            && crate::GameLoop::get().session_menus_mode() == Some(crate::menu::GameMenusMode::DevEditor);
        if cheats::get().unlock_all || in_dev_editor {
            return None;
        }
        active_mission().map(|active| (active.campaign_id, active.mission_index))
    }

    // Every tile, whatever the game.
    pub fn all() -> Self {
        Self { offered: None }
    }

    // Whether the tile def named `tile_name` may be built.
    pub fn allows(&self, tile_name: &str) -> bool {
        self.offered.as_ref().is_none_or(|offered| offered.iter().any(|name| name == tile_name))
    }
}

// The campaigns' unlocks naming a tile the tile sets lack: checked once they've loaded.
pub fn unlock_problems(configs: &CampaignConfigs) -> Vec<String> {
    let mut problems = Vec::new();
    for campaign in &configs.campaigns {
        for (index, mission) in campaign.missions.iter().enumerate() {
            for name in &mission.unlocks {
                if crate::tile::sets::TileSets::get().find_tile_def_in_any_layer(name).is_none() {
                    problems.push(format!(
                        "campaign '{}', mission {}: it unlocks '{name}', which the tile sets don't have.",
                        campaign.id,
                        index + 1
                    ));
                }
            }
        }
    }
    problems
}

// The mission being played; None outside a campaign, and before the campaigns are set up (tests).
pub fn active_mission() -> Option<ActiveMission> {
    if !CampaignManager::is_initialized() {
        return None;
    }
    CampaignManager::get().progress.active.clone()
}

// The goals of the mission being played (and its time limit); None outside a campaign mission.
pub fn active_requirements() -> Option<&'static config::MissionRequirements> {
    if !CampaignManager::is_initialized() {
        return None;
    }
    let active = CampaignManager::get().progress.active.as_ref()?;
    Some(&CampaignConfigs::get().mission(active.campaign_id, active.mission_index)?.requirements)
}

// The goals of the game being played: a campaign mission's (active_requirements), else a custom
// game's goal set's (custom_game::active_requirements). None for a game without goals: outside both,
// or a custom game's Sandbox.
pub fn game_requirements() -> Option<&'static config::MissionRequirements> {
    active_requirements().or_else(crate::custom_game::active_requirements)
}

// The distinctions of the mission being played; None outside a campaign mission.
pub fn active_distinctions() -> Option<&'static [MissionDistinctionDef]> {
    if !CampaignManager::is_initialized() {
        return None;
    }
    let active = CampaignManager::get().progress.active.as_ref()?;
    Some(&CampaignConfigs::get().mission(active.campaign_id, active.mission_index)?.distinctions)
}

// The ids of the distinctions the mission at `mission_index` of the campaign at `campaign_id`
// earned as its goals were met in this session (empty for another mission, or once the session
// changed): the debrief adds them to the profile's (Profile::mission_finished_with), which records
// them the frame after.
pub fn distinctions_awarded(campaign_id: usize, mission_index: usize) -> Vec<String> {
    if !CampaignManager::is_initialized() {
        return Vec::new();
    }
    CampaignManager::get()
        .award
        .as_ref()
        .filter(|award| award.campaign_id == campaign_id && award.mission_index == mission_index)
        .map(|award| award.distinctions.clone())
        .unwrap_or_default()
}

// The ids of the distinctions of the mission at `mission_index` of the campaign at `campaign_id`
// earned so far: this session's award (distinctions_awarded) with those the profile holds from it.
pub fn earned_distinctions(campaign_id: usize, mission_index: usize) -> Vec<String> {
    let mut earned = distinctions_awarded(campaign_id, mission_index);
    let configs = CampaignConfigs::get();
    if let (Some(campaign), Some(mission)) = (configs.campaign(campaign_id), configs.mission(campaign_id, mission_index))
        && let Some(record) = crate::profile::get().record(&campaign.id)
    {
        for distinction in &mission.distinctions {
            if record.distinctions.contains(&distinction.id) && !earned.contains(&distinction.id) {
                earned.push(distinction.id.clone());
            }
        }
    }
    earned
}

// Begin a campaign at its first mission. Returns the map to load, or None if the
// campaign id is invalid / has no missions.
pub fn start_campaign(campaign_id: usize) -> Option<MissionMap> {
    start_mission(campaign_id, 0)
}

// Begin a campaign at one of its missions, e.g. the next one the player hasn't finished. Returns
// the map to load, or None if there's no such mission.
pub fn start_mission(campaign_id: usize, mission_index: usize) -> Option<MissionMap> {
    let map = CampaignConfigs::get().mission(campaign_id, mission_index)?.map.clone();

    let mgr = CampaignManager::get_mut();
    mgr.progress_before_start = mgr.progress.clone();
    mgr.progress.active = Some(ActiveMission { campaign_id, mission_index, completed: false });
    mgr.progress.events_fired.clear();
    mgr.pending_prompt = None;
    mgr.award = None;
    mgr.briefing_pending = false; // Asked for again once the mission's map has loaded.
    mgr.suppress_snapshot_restore = true;

    Some(map)
}

// Begin a campaign at one of its missions as the menus and automation do: as start_mission, but a
// mission whose save map this game can't load (missing, unreadable or of another save version)
// starts nothing and leaves the campaign as it was. Returns the map to load, or why it can't start.
pub fn start_mission_if_loadable(campaign_id: usize, mission_index: usize) -> Result<MissionMap, String> {
    let Some(mission) = CampaignConfigs::get().mission(campaign_id, mission_index) else {
        return Err(format!("Campaign {campaign_id} has no mission {mission_index}."));
    };
    match &mission.map {
        MissionMap::SaveGame { save_file } => {
            match crate::session::probe_save(engine::file_sys::paths::PathRef::from_str(save_file)) {
                Ok(summary) if summary.loadable => {}
                Ok(_) => {
                    return Err(format!(
                        "The mission's map '{save_file}' is of another save version. Extract saves/sample_saves.zip."
                    ));
                }
                Err(err) => {
                    return Err(format!(
                        "The mission's map '{save_file}' doesn't load: {err} Extract saves/sample_saves.zip."
                    ));
                }
            }
        }
        MissionMap::Map { map } => {
            if let Err(err) = crate::map::load(map).and_then(|file| file.resolve().map(|_| ())) {
                return Err(format!("The mission's map '{map}' doesn't load: {err}."));
            }
        }
    }
    start_mission(campaign_id, mission_index)
        .ok_or_else(|| format!("Campaign {campaign_id} has no mission {mission_index}."))
}

// Advance to the next mission: the campaign's next step (a variant's sibling sites are skipped).
// Returns its map to load, or None when there is no next mission (in which case a
// CampaignComplete prompt is raised).
// The debrief's (MissionComplete) Continue goes through the world map instead when it shows the
// campaign: its choice box starts the site picked, or the next mission without a choice; without a
// world map to show it, this starts the site picked before (the profile's choice), else the choice
// point itself.
pub fn advance_to_next_mission() -> Option<MissionMap> {
    let mgr = CampaignManager::get_mut();

    let (campaign_id, next_index) = {
        let active = mgr.progress.active.as_ref()?;
        let configs = CampaignConfigs::get();
        let next = configs.campaign(active.campaign_id).and_then(|campaign| {
            let step = campaign.next_step_after(active.mission_index)?;
            let picked = crate::profile::get().record(&campaign.id).and_then(|record| record.choice(step));
            Some(campaign.step_mission(step, picked))
        });
        (active.campaign_id, next.unwrap_or(usize::MAX))
    };

    if let Some(mission) = CampaignConfigs::get().mission(campaign_id, next_index) {
        let map = mission.map.clone();
        mgr.progress_before_start = mgr.progress.clone();
        mgr.progress.active = Some(ActiveMission { campaign_id, mission_index: next_index, completed: false });
        mgr.progress.events_fired.clear();
        mgr.pending_prompt = None;
        mgr.award = None;
        mgr.briefing_pending = false;
        mgr.suppress_snapshot_restore = true;
        Some(map)
    } else {
        // No more missions: the campaign is complete.
        mgr.pending_prompt = Some(CampaignPrompt::CampaignComplete);
        None
    }
}

// Player chose to keep playing the completed mission: dismiss the prompt. The
// mission stays `completed`, so it won't re-trigger.
pub fn continue_playing() {
    CampaignManager::get_mut().pending_prompt = None;
}

pub fn has_pending_prompt() -> bool {
    CampaignManager::get().pending_prompt.is_some()
}

pub fn take_pending_prompt() -> Option<CampaignPrompt> {
    CampaignManager::get_mut().pending_prompt.take()
}

// The prompt waiting to open, left pending.
pub fn pending_prompt() -> Option<CampaignPrompt> {
    CampaignManager::get().pending_prompt
}

// The mission was lost (ratings::check_failure, or a save of a lost mission loaded): the in-game
// menus open the failure screen, over whatever dialogs are open. Nothing is recorded in the profile.
pub fn request_failure_screen() {
    CampaignManager::get_mut().pending_prompt = Some(CampaignPrompt::MissionFailed);
}

// A custom game's goals were met (custom_game::tick): the in-game menus open its short debrief
// (CustomGameComplete) once no other dialog is open.
pub fn request_custom_game_complete() {
    CampaignManager::get_mut().pending_prompt = Some(CampaignPrompt::CustomGameComplete);
}

// The active mission's map has loaded and it starts (GameSession::start_mission): its briefing is
// to open, after the mission's story sequence when the profile hasn't seen it (the in-game menus:
// menu::dialog::open_mission_start; it stays pending while the sequence plays). A save of a
// mission under way loads without either.
pub fn request_briefing() {
    // Cleared by every other session change (reset, restore_snapshot, cancel_mission_start), so
    // only a mission that has just started opens one.
    let mgr = CampaignManager::get_mut();
    mgr.briefing_pending = mgr.progress.active.is_some();
}

// Whether a briefing is waiting to open (GameSession keeps the simulation paused for it).
pub fn is_briefing_pending() -> bool {
    CampaignManager::get().briefing_pending
}

// Whether the briefing is to open, once: the in-game menus open it (MissionBriefing).
pub fn take_pending_briefing() -> bool {
    std::mem::take(&mut CampaignManager::get_mut().briefing_pending)
}

// The missions finished since the last call, with the distinctions they earned. tick() runs inside
// the simulation step, so GameLoop takes them each frame and records them in the profile.
pub fn take_finished_missions() -> Vec<FinishedMission> {
    std::mem::take(&mut CampaignManager::get_mut().finished_missions)
}

// Snapshot for the session save.
pub fn capture_snapshot() -> CampaignProgress {
    CampaignManager::get().progress.clone()
}

// Restore from a session load. No-op (clearing the flag) for campaign-driven
// mission loads, so the intended active mission survives the map swap. Returns
// true for those: the load starts the active mission.
pub fn restore_snapshot(progress: CampaignProgress) -> bool {
    if take_mission_start() {
        return true;
    }
    let mgr = CampaignManager::get_mut();
    mgr.progress = progress;
    mgr.pending_prompt = None;
    mgr.award = None;
    mgr.briefing_pending = false; // A save of a mission under way loads without its briefing.
    false
}

// True once after start_campaign or advance_to_next_mission: the next session is the
// active mission's start. Save loads take it through restore_snapshot; a preset
// mission map, which isn't a save, takes it when its session is created.
pub fn take_mission_start() -> bool {
    std::mem::take(&mut CampaignManager::get_mut().suppress_snapshot_restore)
}

// Whether a mission start waits for the next session (take_mission_start): a save load now is the
// mission's map.
pub fn is_mission_start_pending() -> bool {
    CampaignManager::get().suppress_snapshot_restore
}

// A mission start whose map failed to load: the campaign goes back to the progress it had before
// start_mission or advance_to_next_mission, and the next load (the player's own save) restores its
// own progress instead of starting that mission on it. No-op without a mission start pending.
pub fn cancel_mission_start() {
    if take_mission_start() {
        let mgr = CampaignManager::get_mut();
        mgr.progress = std::mem::take(&mut mgr.progress_before_start);
        mgr.briefing_pending = false;
        log::warning!(log::channel!("campaign"), "The mission's map didn't load: the mission doesn't start.");
    }
}

// The finances the active mission starts with, if it sets any. None outside a campaign.
pub fn active_mission_finance() -> Option<MissionFinanceDef> {
    let active = CampaignManager::get().progress.active.clone()?;
    let campaign = CampaignConfigs::get().campaign(active.campaign_id)?;
    campaign.missions.get(active.mission_index)?.finance.clone()
}

// The faith switches of the active mission, if it sets them. None outside a campaign.
pub fn active_mission_faith() -> Option<MissionFaithDef> {
    let active = CampaignManager::get().progress.active.clone()?;
    let campaign = CampaignConfigs::get().campaign(active.campaign_id)?;
    campaign.missions.get(active.mission_index)?.faith.clone()
}

// The realm of the active mission's campaign. None outside a campaign.
pub fn active_mission_realm() -> Option<crate::realm::Realm> {
    let active = CampaignManager::get().progress.active.clone()?;
    CampaignConfigs::get().campaign(active.campaign_id).map(|campaign| campaign.realm)
}

// The floods block of the active mission, if it has one. None outside a campaign.
pub fn active_mission_floods() -> Option<MissionFloodsDef> {
    let active = CampaignManager::get().progress.active.clone()?;
    let campaign = CampaignConfigs::get().campaign(active.campaign_id)?;
    campaign.missions.get(active.mission_index)?.floods.clone()
}

// The raids the active mission sends (docs/plans/defence.md). None outside a campaign, or for a
// mission without a `defence` block.
pub fn active_mission_defence() -> Option<config::MissionDefenceDef> {
    let active = CampaignManager::get().progress.active.clone()?;
    let campaign = CampaignConfigs::get().campaign(active.campaign_id)?;
    campaign.missions.get(active.mission_index)?.defence.clone()
}

// The monuments the active mission offers (docs/plans/monuments.md). Empty outside a campaign, or
// for a mission without a `monuments` block.
pub fn active_mission_monuments() -> Vec<config::MissionMonumentDef> {
    let Some(active) = CampaignManager::get().progress.active.clone() else {
        return Vec::new();
    };
    CampaignConfigs::get()
        .campaign(active.campaign_id)
        .and_then(|campaign| campaign.missions.get(active.mission_index))
        .map_or_else(Vec::new, |mission| mission.monuments.clone())
}

// The trade block of the active mission, with the name of its campaign's world map, which names its
// partners. None outside a campaign; the block is None for a mission without trade.
pub fn active_mission_trade() -> Option<(String, Option<MissionTradeDef>)> {
    let active = CampaignManager::get().progress.active.clone()?;
    let campaign = CampaignConfigs::get().campaign(active.campaign_id)?;
    let trade = campaign.missions.get(active.mission_index)?.trade.clone();
    Some((campaign.world_map_name().to_string(), trade))
}

// The risks setting of the active mission, if it sets one. None outside a campaign.
// The failures the active mission can end in: its `failure` block's, else both. None outside a
// campaign.
pub fn active_mission_failure() -> Option<FailureSwitches> {
    let active = CampaignManager::get().progress.active.as_ref()?;
    let mission = CampaignConfigs::get().mission(active.campaign_id, active.mission_index)?;
    Some(mission.failure.clone().unwrap_or_default().switches())
}

pub fn active_mission_risks() -> Option<MissionRisksDef> {
    let active = CampaignManager::get().progress.active.clone()?;
    let campaign = CampaignConfigs::get().campaign(active.campaign_id)?;
    campaign.missions.get(active.mission_index)?.risks.clone()
}

// The calendar the active mission starts with: its own start and wet months over
// SimConfigs::calendar, with its campaign's eras. None outside a campaign. Invalid
// settings are logged and replaced by the defaults.
pub fn active_mission_calendar() -> Option<CalendarSettings> {
    let active = CampaignManager::get().progress.active.clone()?;
    let campaign = CampaignConfigs::get().campaign(active.campaign_id)?;
    let mission = campaign.missions.get(active.mission_index)?;

    let defaults = &GameConfigs::get().sim.calendar;
    let mut settings = defaults.clone();

    if let Some(calendar) = &mission.calendar {
        settings.start_year = calendar.start_year.unwrap_or(defaults.start_year);
        settings.start_month = calendar.start_month.unwrap_or(defaults.start_month);
        if let Some(wet_months) = &calendar.wet_months {
            settings.wet_months = wet_months.clone();
        }
    }
    if !campaign.eras.is_empty() {
        settings.eras = campaign.eras.clone();
    }

    if let Err(err) = settings.validate() {
        log::error!(
            log::channel!("campaign"),
            "Mission '{}' has an invalid calendar: {err} Using the defaults.",
            mission.name
        );
        return Some(defaults.clone());
    }

    Some(settings)
}

// Per-tick requirement evaluation. Called from `CampaignSystem::update`. Once the goals are met, the
// mission is finished with the distinctions that hold then (ratings::distinctions::earned).
pub fn tick(context: &SimContext) {
    let mgr = CampaignManager::get_mut();

    let (campaign_id, mission_index) = match mgr.progress.active.as_ref() {
        Some(active) if !active.completed => (active.campaign_id, active.mission_index),
        _ => return,
    };

    let Some(mission) = CampaignConfigs::get().mission(campaign_id, mission_index) else {
        return;
    };

    // A lost mission can't be won.
    if context.ratings().failure().is_some() {
        return;
    }

    if mission.requirements.all_met(context.world().stats()) {
        finish_active(context, campaign_id, mission_index);
    }
}

// Finishes the mission being played now, as if its goals were met (automation's campaign.complete):
// the debrief opens and the profile records it, with the distinctions that hold now. False if no
// mission is being played, or it's finished or lost.
pub fn complete_now(context: &SimContext) -> bool {
    let Some((campaign_id, mission_index)) = CampaignManager::get()
        .progress
        .active
        .as_ref()
        .filter(|active| !active.completed)
        .map(|a| (a.campaign_id, a.mission_index))
    else {
        return false;
    };
    if context.ratings().failure().is_some() {
        return false;
    }
    finish_active(context, campaign_id, mission_index);
    true
}

// The mission's end: its debrief asked for, its distinctions awarded and queued for the profile.
fn finish_active(context: &SimContext, campaign_id: usize, mission_index: usize) {
    let mgr = CampaignManager::get_mut();
    let Some(mission) = CampaignConfigs::get().mission(campaign_id, mission_index) else {
        return;
    };
    if let Some(active) = mgr.progress.active.as_mut() {
        active.completed = true;
    }
    mgr.pending_prompt = Some(CampaignPrompt::MissionComplete);
    let distinctions = crate::ratings::distinctions::earned(context, &mission.distinctions);
    if !mission.distinctions.is_empty() {
        log::info!(
            log::channel!("campaign"),
            "Mission {mission_index} finished, earning {} of its {} distinctions: {distinctions:?}.",
            distinctions.len(),
            mission.distinctions.len()
        );
    }
    let finished = FinishedMission { campaign_id, mission_index, distinctions };
    mgr.award = Some(finished.clone());
    mgr.finished_missions.push(finished);
}
