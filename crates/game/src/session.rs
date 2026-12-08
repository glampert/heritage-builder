use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use common::{Size, Vec2, coords::CellRange, hash, mem::RcMut, time::Seconds};
use engine::{
    Engine,
    app::input::{InputAction, InputKey, InputModifiers, MouseButton},
    file_sys::paths::PathRef,
    log,
    save::{self, LoadResult, SaveResult, SaveState, SaveStateImpl},
    ui::UiInputEvent,
};
use rand::SeedableRng;
use serde::{Deserialize, Serialize};

use crate::{
    camera::*,
    campaign::{self, CampaignProgress, config::MissionFinanceDef},
    cheats,
    config::{GameConfigs, LoadMapSetting},
    custom_game::{self, ActiveCustomGame, CustomGameSettings},
    debug::DevEditorMenus,
    launch::{self, LaunchOptions},
    menu::{GameMenusInputArgs, GameMenusMode, GameMenusSystem, home::HomeMenus, in_game::InGameMenus},
    profile,
    realm::{self, Realm},
    save_context::*,
    save_header::{self, SaveFileContents, SaveHeader},
    sim::{RandomGenerator, SimContextMut, Simulation, ratings::FailureSwitches},
    system::GameSystems,
    tile::{
        TileFlags,
        TileKind,
        TileMap,
        rendering::{TileMapRenderFlags, TileMapRenderStats, TileMapRenderer},
        selection::TileSelection,
        sets::TileDef,
    },
    ui_context::GameUiContext,
    undo_redo,
    world::World,
};

// ----------------------------------------------
// GameSessionCmd
// ----------------------------------------------

// Deferred session commands that must be processed at a safe point in the
// GameLoop update. These are kept in a queue and consumed every iteration
// of the game loop.
enum GameSessionCmd {
    QuitToMainMenu,
    ToggleMenusMode,
    Reset { reset_map_with_tile_def: Option<&'static TileDef>, new_map_size: Option<Size> },
    LoadMap { map: String },
    StartCustomGame { settings: Box<CustomGameSettings> },
    LoadSaveGame { save_file: PathBuf },
    SaveGame { save_file: PathBuf, autosave: bool },
}

// A save that failed, for the player to be told (GameLoop::notify_save_failures): the saves the
// player asked for, the autosave and a save and quit. Automation's `session.save` reports its own.
#[derive(Clone, PartialEq, Debug)]
pub struct SaveFailure {
    pub save_file: String, // As the save's name reads, without its extension.
    pub reason: String,
    pub kind: SaveFailureKind,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum SaveFailureKind {
    Save,                       // The Load / Save dialog's, or the developer editor's.
    Autosave { in_a_row: u32 }, // The autosave, failed `in_a_row` times running.
    BeforeQuit,                 // Save and quit: the game stays.
    BeforeExit,                 // Save and exit: the game stays.
}

// A load that failed, for the player to be told (GameLoop::notify_file_failures): the saves the
// player picked (Load / Save, Continue, the developer editor), a campaign mission's map and a custom
// game's map. A failed load leaves the game, or the home menu, as it was. Automation's
// `session.load_save` reports its own; a failed --load-save at startup ends the run.
#[derive(Clone, PartialEq, Debug)]
pub struct LoadFailure {
    pub save_file: String, // As the save's name reads, without its extension.
    pub reason: String,
    pub kind: LoadFailureKind,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum LoadFailureKind {
    Load,          // A save the player picked: the game, or the home menu, stays as it was.
    MissionMap,    // A campaign mission's map: the mission doesn't start.
    CustomGameMap, // A custom game's map, a save's: the game doesn't start.
}

impl LoadFailure {
    pub fn new(save_file: PathRef, reason: String, kind: LoadFailureKind) -> Self {
        let name = save_file.as_str();
        let name = name.strip_suffix(".json").unwrap_or(name);
        Self { save_file: name.to_string(), reason, kind }
    }
}

impl SaveFailure {
    pub fn new(save_file: PathRef, reason: String, kind: SaveFailureKind) -> Self {
        let name = save_file.as_str();
        let name = name.strip_suffix(".json").unwrap_or(name);
        Self { save_file: name.to_string(), reason, kind }
    }
}

// ----------------------------------------------
// GameSessionCmdQueue
// ----------------------------------------------

pub struct GameSessionCmdQueue {
    queue: VecDeque<GameSessionCmd>,
    save_failures: Vec<SaveFailure>, // Since the GameLoop last took them.
    load_failures: Vec<LoadFailure>, // Since the GameLoop last took them.
    autosave_failures_in_a_row: u32,
}

impl GameSessionCmdQueue {
    pub fn new() -> Self {
        Self {
            queue: VecDeque::with_capacity(8),
            save_failures: Vec::new(),
            load_failures: Vec::new(),
            autosave_failures_in_a_row: 0,
        }
    }

    pub fn push_quit_to_main_menu(&mut self) {
        self.queue.push_back(GameSessionCmd::QuitToMainMenu);
    }

    pub fn push_toggle_menus_mode(&mut self) {
        self.queue.push_back(GameSessionCmd::ToggleMenusMode);
    }

    pub fn push_reset_session(&mut self, reset_map_with_tile_def: Option<&'static TileDef>, new_map_size: Option<Size>) {
        self.queue.push_back(GameSessionCmd::Reset { reset_map_with_tile_def, new_map_size });
    }

    // A new game on a map file (crate::map), by its id: "debug/hamlet".
    pub fn push_load_map(&mut self, map: impl Into<String>) {
        self.queue.push_back(GameSessionCmd::LoadMap { map: map.into() });
    }

    pub fn push_start_custom_game(&mut self, settings: CustomGameSettings) {
        self.queue.push_back(GameSessionCmd::StartCustomGame { settings: Box::new(settings) });
    }

    pub fn push_load_save_game(&mut self, save_file_name: PathRef) {
        if save_file_name.is_empty() {
            log::error!(log::channel!("session"), "Load game: Empty file name!");
            return;
        }

        self.queue.push_back(GameSessionCmd::LoadSaveGame { save_file: save_file_name.to_path_buf() });
    }

    pub fn push_save_game(&mut self, save_file_name: PathRef) {
        if save_file_name.is_empty() {
            log::error!(log::channel!("session"), "Save game: Empty file name!");
            return;
        }

        self.queue.push_back(GameSessionCmd::SaveGame { save_file: save_file_name.to_path_buf(), autosave: false });
    }

    // The autosave, in its slot.
    pub fn push_autosave(&mut self) {
        let save_file = save::storage::AUTOSAVE_FILE_NAME.to_path_buf();
        self.queue.push_back(GameSessionCmd::SaveGame { save_file, autosave: true });
    }

    // A save that failed outside the queue (a save and quit's), for the player to be told.
    pub fn note_save_failure(&mut self, failure: SaveFailure) {
        self.save_failures.push(failure);
    }

    // The saves that failed since the last call, oldest first.
    pub fn take_save_failures(&mut self) -> Vec<SaveFailure> {
        std::mem::take(&mut self.save_failures)
    }

    // The loads that failed since the last call, oldest first.
    pub fn take_load_failures(&mut self) -> Vec<LoadFailure> {
        std::mem::take(&mut self.load_failures)
    }

    // Whether a command queued replaces the session (a quit, a reset, a load or a new game): a
    // save queued behind it would save the next session instead of this one.
    pub fn has_session_switch(&self) -> bool {
        self.queue.iter().any(|cmd| !matches!(cmd, GameSessionCmd::SaveGame { .. }))
    }

    pub fn execute(&mut self, session: &mut GameSession, engine: &mut Engine, configs: &'static GameConfigs) {
        while let Some(cmd) = self.queue.pop_front() {
            match cmd {
                GameSessionCmd::QuitToMainMenu => {
                    self.cmd_quit_to_main_menu(session, engine, configs);
                }
                GameSessionCmd::ToggleMenusMode => {
                    self.cmd_toggle_menus_mode(session, engine);
                }
                GameSessionCmd::Reset { reset_map_with_tile_def, new_map_size } => {
                    self.cmd_reset_session(session, engine, configs, reset_map_with_tile_def, new_map_size);
                }
                GameSessionCmd::LoadMap { map } => {
                    self.cmd_load_map(session, engine, configs, &map);
                }
                GameSessionCmd::StartCustomGame { settings } => {
                    self.cmd_start_custom_game(session, engine, configs, &settings);
                }
                GameSessionCmd::LoadSaveGame { save_file } => {
                    self.cmd_load_save_game(session, engine, configs, PathRef::from_path(&save_file));
                }
                GameSessionCmd::SaveGame { save_file, autosave } => {
                    self.cmd_save_game(session, engine, configs, PathRef::from_path(&save_file), autosave);
                }
            }
        }
    }

    // ----------------------
    // Command Impls:
    // ----------------------

    fn cmd_quit_to_main_menu(&mut self, session: &mut GameSession, engine: &mut Engine, configs: &'static GameConfigs) {
        // Reset campaign progress here, at the command site, rather than inside
        // GameSession::reset (or a CampaignSystem::reset). GameSession::reset --
        // and systems.reset() with it -- also runs while tearing down the session
        // during a campaign-driven mission load (cmd_load_map / load_save_game),
        // where the active mission must be PRESERVED across the session swap.
        // Only the explicit "abandon the campaign" intents -- quitting to the main
        // menu (here) and starting a fresh sandbox game (cmd_reset_session) --
        // should clear it. The load paths keep the campaign instead, via the
        // suppress flag / restore_snapshot in campaign::restore_snapshot.
        campaign::reset();

        destroy(session, engine, configs);
        *session = create(engine, configs, None);
    }

    fn cmd_toggle_menus_mode(&mut self, session: &mut GameSession, engine: &mut Engine) {
        session.toggle_menus_mode(engine);
    }

    fn cmd_reset_session(
        &mut self,
        session: &mut GameSession,
        engine: &mut Engine,
        configs: &'static GameConfigs,
        reset_map_with_tile_def: Option<&'static TileDef>,
        new_map_size: Option<Size>,
    ) {
        // Starting a fresh sandbox game abandons any active campaign. See
        // cmd_quit_to_main_menu for why this is reset here, not in GameSession::reset.
        campaign::reset();
        custom_game::end();

        let reset_map = true;
        let home_menu = false;
        session.reset(engine, configs, reset_map, reset_map_with_tile_def, new_map_size, home_menu);
        log::info!(log::channel!("session"), "--- Game Session Reset ---");
    }

    // Replaces the session with a new game on a map file. A map that can't be read or names what
    // the game doesn't have leaves the session as it was, and the player is told (LoadFailure); a
    // campaign mission waiting for it doesn't start.
    fn cmd_load_map(&mut self, session: &mut GameSession, engine: &mut Engine, configs: &'static GameConfigs, map: &str) {
        let loaded = if cheats::get().fail_loads {
            Err(format!("Loading '{map}' is turned off by the fail_loads cheat."))
        } else {
            crate::map::load(map).and_then(|file| file.resolve().map(|_| ()))
        };
        if let Err(reason) = loaded {
            log::error!(log::channel!("session"), "The map '{map}' can't be loaded: {reason}");
            let kind = if campaign::is_mission_start_pending() {
                campaign::cancel_mission_start();
                LoadFailureKind::MissionMap
            } else {
                LoadFailureKind::Load
            };
            self.load_failures.push(LoadFailure::new(PathRef::from_str(map), reason, kind));
            return;
        }
        destroy(session, engine, configs);
        *session = create(engine, configs, Some(map));
    }

    // Replaces the session with a custom game on its map, then sets it up as the Custom Game dialog
    // chose (GameSession::start_custom_game). A map that fails to load (a save gone or broken) goes
    // back to the home menu.
    fn cmd_start_custom_game(
        &mut self,
        session: &mut GameSession,
        engine: &mut Engine,
        configs: &'static GameConfigs,
        settings: &CustomGameSettings,
    ) {
        campaign::reset();
        // A test map turns on its developer cheats as it's built (map::build_tile_map, for
        // session.load_map); a custom game keeps the player's.
        let cheats = cheats::get().snapshot();
        replace_with_new_game(session, engine, configs, &settings.map.load_map_setting());
        cheats::get_mut().restore(&cheats);

        if !session.tile_map().size_in_cells().is_valid() {
            log::error!(
                log::channel!("session"),
                "Custom game: the map '{}' didn't load. Back to the home menu.",
                settings.map_id
            );
            let file = match settings.map.load_map_setting() {
                LoadMapSetting::SaveGame { save_file } => Some(save_file.to_string_lossy().into_owned()),
                LoadMapSetting::Map { map } => Some(map),
                _ => None,
            };
            if let Some(file) = file {
                let reason = session.map_load_error.take().unwrap_or_else(|| "the map didn't load.".to_string());
                let failure = LoadFailure::new(PathRef::from_str(&file), reason, LoadFailureKind::CustomGameMap);
                self.load_failures.push(failure);
            }
            destroy(session, engine, configs);
            *session = create(engine, configs, None);
            return;
        }

        // A save's map brings the campaign progress it was saved with: a custom game has none.
        campaign::reset();
        session.start_custom_game(settings);
        log::info!(log::channel!("session"), "--- Custom Game Started ({}, {}) ---", settings.realm, settings.map_id);
    }

    fn cmd_load_save_game(
        &mut self,
        session: &mut GameSession,
        engine: &mut Engine,
        configs: &'static GameConfigs,
        save_file: PathRef,
    ) {
        debug_assert!(!save_file.is_empty());
        // A campaign mission's map, when a mission start waits for this load (load_mission_map).
        let mission = campaign::is_mission_start_pending();
        // Failures are logged by the load, and told to the player (LoadFailure).
        if let Err(reason) = session.load_save_game(engine, configs, save_file) {
            let kind = if mission { LoadFailureKind::MissionMap } else { LoadFailureKind::Load };
            self.load_failures.push(LoadFailure::new(save_file, reason, kind));
        }
    }

    fn cmd_save_game(
        &mut self,
        session: &mut GameSession,
        engine: &mut Engine,
        configs: &'static GameConfigs,
        save_file: PathRef,
        autosave: bool,
    ) {
        debug_assert!(!save_file.is_empty());
        // Failures are logged by the save, and told to the player (SaveFailure).
        match session.save_game_with_thumbnail(engine, configs, save_file) {
            Ok(()) if autosave => self.autosave_failures_in_a_row = 0,
            Ok(()) => {}
            Err(reason) => {
                let kind = if autosave {
                    self.autosave_failures_in_a_row += 1;
                    SaveFailureKind::Autosave { in_a_row: self.autosave_failures_in_a_row }
                } else {
                    SaveFailureKind::Save
                };
                self.save_failures.push(SaveFailure::new(save_file, reason, kind));
            }
        }
    }
}

impl Default for GameSessionCmdQueue {
    fn default() -> Self {
        Self::new()
    }
}

// ----------------------------------------------
// Session generation
// ----------------------------------------------

// Changes whenever the session becomes a different game: created, loaded, or reset to a new map.
// Lets the GameLoop tell automation clients (see GameLoop::update).
static SESSION_GENERATION: AtomicU64 = AtomicU64::new(0);

#[inline]
pub fn generation() -> u64 {
    SESSION_GENERATION.load(Ordering::Relaxed)
}

#[inline]
fn new_generation() {
    SESSION_GENERATION.fetch_add(1, Ordering::Relaxed);
}

// ----------------------------------------------
// Session creation helpers
// ----------------------------------------------

pub fn create(engine: &mut Engine, configs: &'static GameConfigs, map: Option<&str>) -> GameSession {
    let session = {
        if let Some(map) = map {
            GameSession::create_with_settings(engine, configs, &LoadMapSetting::Map { map: map.to_string() }, false)
        } else {
            let load_map_setting = &configs.save.load_map_setting;
            let home_menu = !configs.debug.skip_home_menu;

            GameSession::create_with_settings(engine, configs, load_map_setting, home_menu)
        }
    };

    log::info!(log::channel!("session"), "--- Game Session Created ---");
    session
}

// Creates the first session of a run. A start map from the command line (--map, --load-save)
// or --skip-home-menu goes straight in-game; otherwise this is the same as create(None).
pub fn create_initial(
    engine: &mut Engine,
    configs: &'static GameConfigs,
    launch_options: &LaunchOptions,
) -> Result<GameSession, String> {
    let load_map_setting = match &launch_options.start_map {
        Some(start_map) => start_map,
        None if launch_options.skip_home_menu => &configs.save.load_map_setting,
        None => return Ok(create(engine, configs, None)),
    };

    let session = GameSession::create_with_settings(engine, configs, load_map_setting, false);

    // A save or map that fails to load leaves the empty placeholder map in place.
    if !session.tile_map().size_in_cells().is_valid() {
        match load_map_setting {
            LoadMapSetting::SaveGame { save_file } => {
                return Err(format!("Failed to load save game '{}'. See the log above for details.", save_file.display()));
            }
            LoadMapSetting::Map { map } => {
                let reason = session.map_load_error.clone().unwrap_or_default();
                return Err(format!("Failed to load the map '{map}': {reason}"));
            }
            _ => {}
        }
    }

    log::info!(log::channel!("session"), "--- Game Session Created ({load_map_setting}) ---");
    Ok(session)
}

pub fn destroy(session: &mut GameSession, engine: &mut Engine, configs: &'static GameConfigs) {
    session.reset(engine, configs, false, None, None, false);
    log::info!(log::channel!("session"), "--- Game Session Destroyed ---");
}

// Replaces the session with a new game on `load_map_setting`, the way --map starts one: a fresh
// simulation seeded from the game seed, in-game menus. Doesn't touch the campaign.
pub(crate) fn replace_with_new_game(
    session: &mut GameSession,
    engine: &mut Engine,
    configs: &'static GameConfigs,
    load_map_setting: &LoadMapSetting,
) {
    destroy(session, engine, configs);
    *session = GameSession::create_with_settings(engine, configs, load_map_setting, false);
    log::info!(log::channel!("session"), "--- Game Session Created ({load_map_setting}) ---");
}

// ----------------------------------------------
// Macro: make_ui_widget_context
// ----------------------------------------------

// Helper macro to create a new GameUiContext from GameSession member variables.
macro_rules! make_ui_widget_context {
    ($session:ident, $engine:ident) => {
        crate::ui_context::GameUiContext::new(
            &mut $session.sim,
            &mut $session.world,
            &mut $session.tile_map,
            &mut $session.tile_selection,
            &mut $session.camera,
            $engine,
        )
    };
}

// ----------------------------------------------
// GameSession
// ----------------------------------------------

#[derive(Serialize, Deserialize)]
pub struct GameSession {
    // Save format version. `#[serde(default)]` so pre-versioning (v0) saves
    // deserialize to 0 and are caught by the load-time version check.
    // Expected to match CURRENT_SAVE_VERSION on load.
    #[serde(default)]
    save_version: u32,

    tile_map: RcMut<TileMap>,
    world: World,
    sim: Simulation,
    systems: GameSystems,
    camera: Camera,

    // Snapshot of the campaign manager's progress, so a mid-mission save resumes
    // the campaign on load. `#[serde(default)]` keeps older saves loadable.
    #[serde(default)]
    campaign_progress: CampaignProgress,

    // NOTE: The following members are not serialized on save games.
    // We only need to invoke pre_load/post_load on them.
    #[serde(skip)]
    tile_selection: TileSelection,

    #[serde(skip)]
    tile_map_renderer: TileMapRenderer,

    #[serde(skip)]
    menus: Option<Box<dyn GameMenusSystem>>,

    // Real time spent in game in this city (save_header): advanced by GameLoop each frame in game,
    // seeded from the save's header on load, written to the header on save.
    #[serde(skip)]
    time_played_secs: f64,

    // When this city was last saved or loaded (the Game menu's "Saved N minutes ago").
    #[serde(skip)]
    last_saved: Option<LastSaved>,

    // Why the save its map came from didn't load, when it was made on a save's map and that load
    // failed (create_with_settings): a custom game on a save's map tells the player (LoadFailure).
    #[serde(skip)]
    map_load_error: Option<String>,
}

// When a city was last saved or loaded, in its time played (GameSession::time_played_secs), and
// whether the autosave saved it.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct LastSaved {
    pub time_played_secs: f64,
    pub autosave: bool,
}

impl GameSession {
    // ----------------------
    // Public Accessors:
    // ----------------------

    #[inline]
    pub fn camera(&self) -> &Camera {
        &self.camera
    }

    #[inline]
    pub fn camera_mut(&mut self) -> &mut Camera {
        &mut self.camera
    }

    #[inline]
    pub fn systems(&self) -> &GameSystems {
        &self.systems
    }

    #[inline]
    pub fn systems_mut(&mut self) -> &mut GameSystems {
        &mut self.systems
    }

    #[inline]
    pub fn sim(&self) -> &Simulation {
        &self.sim
    }

    #[inline]
    pub fn sim_mut(&mut self) -> &mut Simulation {
        &mut self.sim
    }

    #[inline]
    pub fn world(&self) -> &World {
        &self.world
    }

    #[inline]
    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    #[inline]
    pub fn tile_map(&self) -> &TileMap {
        &self.tile_map
    }

    #[inline]
    pub fn tile_map_mut(&mut self) -> &mut TileMap {
        &mut self.tile_map
    }

    // Real time spent in game in this city, across saves and loads (save_header).
    #[inline]
    pub fn time_played_secs(&self) -> f64 {
        self.time_played_secs
    }

    // GameLoop calls it each frame the game is shown, with the frame's time step.
    #[inline]
    pub fn advance_time_played(&mut self, delta_time_secs: Seconds) {
        self.time_played_secs += f64::from(delta_time_secs);
    }

    // When this city was last saved or loaded. None for a city never saved.
    #[inline]
    pub fn last_saved(&self) -> Option<LastSaved> {
        self.last_saved
    }

    #[inline]
    pub fn current_menus_mode(&self) -> Option<GameMenusMode> {
        self.menus.as_ref().map(|menus| menus.mode())
    }

    // Runs `ui_fn` with a GameUiContext over this session, e.g. to open a dialog from an
    // automation command. Never keep the context.
    pub(crate) fn with_ui_context<R>(&mut self, engine: &mut Engine, ui_fn: impl FnOnce(&mut GameUiContext) -> R) -> R {
        let mut context = make_ui_widget_context!(self, engine);
        ui_fn(&mut context)
    }

    // Recounts the world stats from the current state (see World::refresh_stats).
    pub(crate) fn refresh_world_stats(&mut self) {
        self.world.refresh_stats(self.sim.stats_sources());
    }

    // The world stats recounted and the four ratings read from the city now, as a month's start
    // does (crate::ratings).
    pub(crate) fn rate_city(&mut self) {
        self.refresh_world_stats();
        self.with_sim_context(0.0, crate::ratings::recompute);
    }

    // A city not rated yet (a new map, a save from before ratings) rated now, so the HUD doesn't
    // wait for the next month; a save's ratings stand until then.
    fn rate_city_if_unrated(&mut self) {
        if !self.sim.ratings().is_rated() {
            self.rate_city();
        }
    }

    // Runs `edit_fn` with a mutable SimContext over this session, for world edits made outside
    // the simulation update (automation commands, for instance).
    pub(crate) fn with_sim_context<R>(&mut self, delta_time_secs: Seconds, edit_fn: impl FnOnce(&SimContextMut) -> R) -> R {
        let context = self.sim.new_sim_context(delta_time_secs, &mut self.tile_map, &mut self.world);
        edit_fn(&context)
    }

    #[inline]
    pub fn tile_map_render_stats(&self) -> &TileMapRenderStats {
        self.tile_map_renderer.stats()
    }

    #[inline]
    pub fn set_grid_line_thickness(&mut self, thickness: f32) {
        self.tile_map_renderer.set_grid_line_thickness(thickness);
    }

    #[inline]
    pub fn grid_line_thickness(&self) -> f32 {
        self.tile_map_renderer.grid_line_thickness()
    }

    // ----------------------
    // Update & Rendering:
    // ----------------------

    pub fn update_simulation(&mut self, engine: &mut Engine, delta_time_secs: Seconds) {
        self.sim.update(engine, &mut self.world, &mut self.systems, &mut self.tile_map, delta_time_secs);
    }

    pub fn update_anims(&mut self, visible_range: CellRange, delta_time_secs: Seconds) {
        if !self.sim.is_paused() {
            let scaled_delta_time_secs = delta_time_secs * self.sim.speed();
            self.tile_map.update_anims(visible_range, scaled_delta_time_secs);
        }
    }

    pub fn draw_tile_map(
        &mut self,
        engine: &mut Engine,
        delta_time_secs: Seconds,
        visible_range: CellRange,
        flags: TileMapRenderFlags,
    ) {
        let covers_hud = self.menus_cover_hud();
        let systems = engine.systems_mut_refs();
        let tex_cache = systems.render_sys.texture_cache_mut();

        // The raiders' approach while a watchtower works (crate::defence::towers).
        self.tile_map.minimap_mut().set_tracks(self.sim.defence().tracks());
        self.tile_map.minimap_mut().update(
            &mut self.camera,
            tex_cache,
            systems.input_sys,
            systems.ui_sys,
            covers_hud,
            delta_time_secs,
        );

        // Under a full-screen dialog (the world map) the city can't be seen: it's drawn only for a
        // capture of the scene without the UI this frame (a save's thumbnail).
        let covered = self.menus.as_ref().is_some_and(|menus| menus.covers_window())
            && !systems.render_sys.has_pending_scene_capture();

        if self.tile_map.size_in_cells().is_valid() && !covered {
            // The arrows in flight, drawn with the objects (crate::defence::towers).
            let sprites = crate::defence::towers::arrow_sprites(self.sim.defence());
            self.tile_map_renderer.draw_map(
                systems.render_sys,
                systems.debug_draw,
                systems.ui_sys,
                &self.tile_map,
                self.camera.transform(),
                visible_range,
                flags,
                &sprites,
            );

            self.tile_selection.draw(engine.render_system_mut());
        }
    }

    // ----------------------
    // Session Create/Reset:
    // ----------------------

    fn create_with_settings(
        engine: &mut Engine,
        configs: &'static GameConfigs,
        load_map_setting: &LoadMapSetting,
        home_menu: bool,
    ) -> Self {
        let viewport_size = engine.viewport().integer_size();

        if !viewport_size.is_valid() {
            panic!("Invalid game viewport size!");
        }

        // A new session is no custom game, unless a save it loads says it is (load_save_game) or
        // the Custom Game dialog starts one on it (start_custom_game).
        custom_game::end();

        let mut world = World::new();
        let (tile_map, map_load_error) = Self::create_tile_map(&mut world, configs, load_map_setting);

        let sim = Simulation::new(tile_map.size_in_cells(), configs);
        let systems = GameSystems::register_all();

        let camera = Camera::new(viewport_size, tile_map.size_in_cells(), configs.camera.zoom, configs.camera.offset);

        let mut session = Self {
            save_version: CURRENT_SAVE_VERSION,
            tile_map,
            world,
            sim,
            systems,
            camera,
            campaign_progress: CampaignProgress::default(),
            tile_selection: TileSelection::default(),
            tile_map_renderer: TileMapRenderer::new(configs.engine.grid_color, configs.engine.grid_line_thickness),
            menus: None,
            time_played_secs: 0.0,
            last_saved: None,
            map_load_error,
        };

        session.menus = Some(session.create_game_menus_from_config(engine, configs, home_menu));

        if let LoadMapSetting::SaveGame { save_file } = load_map_setting {
            // Failures are logged, and kept for whoever made this session to tell.
            session.map_load_error = session.load_save_game(engine, configs, PathRef::from_path(save_file)).err();
        } else if campaign::take_mission_start() {
            // A mission on a map file: a save load would have started the calendar in post_load.
            session.start_mission();
        }

        if configs.sim.start_paused || campaign::is_briefing_pending() {
            // A mission that has just started waits for its briefing's Begin (MissionBriefing).
            session.sim.pause();
        } else {
            session.sim.resume();
        }

        // Otherwise the HUD reads zero gold until the first simulation step.
        session.refresh_world_stats();
        session.rate_city_if_unrated();

        new_generation();
        session
    }

    // The active campaign mission's start: its calendar from the first day, and its finances.
    // The player's profile records the mission and the campaign as reached.
    fn start_mission(&mut self) {
        self.time_played_secs = 0.0; // A new city.
        self.last_saved = None;
        custom_game::end();
        if let Some(mission) = campaign::active_mission() {
            profile::on_mission_started(mission.campaign_id, mission.mission_index);
            if self.current_menus_mode() == Some(GameMenusMode::InGame) {
                // Only the in-game menus open it, after the mission's story sequence if the profile
                // hasn't seen it (dialog::open_mission_start): a mission started under the
                // developer editor (start_in_dev_editor_mode) neither waits for them nor opens them
                // later.
                campaign::request_briefing();
            }
        }
        if let Some(settings) = campaign::active_mission_calendar() {
            self.sim.calendar_mut().restart(settings);
        }
        if let Some(finance) = campaign::active_mission_finance() {
            self.sim.finance_mut().start_mission(&finance, &GameConfigs::get().sim.finance);
            self.refresh_world_stats();
        }
        if let Some(risks) = campaign::active_mission_risks() {
            self.sim.risks_mut().start_mission(&risks, &GameConfigs::get().sim.risks);
        }
        if let Some(realm) = campaign::active_mission_realm() {
            self.sim.faith_mut().start(realm, &GameConfigs::get().sim.faith);
            self.sim.faith_mut().start_mission(&campaign::active_mission_faith().unwrap_or_default());
        }
        if campaign::active_mission().is_some() {
            // A mission without a floods block has none; one with it floods unless it says not to.
            let floods = campaign::active_mission_floods();
            let enabled = floods.as_ref().is_some_and(|floods| floods.enabled.unwrap_or(true));
            let floods = floods.unwrap_or_default();
            self.sim.floods_mut().start(enabled, &floods, &GameConfigs::get().sim.floods, &self.tile_map);
        }
        // A mission without a trade block trades with no one.
        if let Some((world_map, trade)) = campaign::active_mission_trade() {
            let now = self.ordinal_month();
            let rules = &GameConfigs::get().sim.trade;
            crate::trade::start(self.sim.trade_mut(), &world_map, &trade.unwrap_or_default(), now, rules);
        }
        // A mission without a defence block sends no raids.
        if campaign::active_mission().is_some() {
            self.start_defence(campaign::active_mission_defence().as_ref(), false);
        }
        // The monuments it offers, if any (docs/plans/monuments.md, Q12).
        self.sim.monuments_mut().start(&campaign::active_mission_monuments());
        // A new city, rated from its start. A campaign mission can be lost as its `failure` block
        // says (both ways unless it turns one off); any other game can't.
        let fails_on = campaign::active_mission_failure().unwrap_or(FailureSwitches::OFF);
        self.sim.ratings_mut().start(fails_on);
        self.rate_city();
    }

    // The game's raids from its start (docs/plans/defence.md, §2): a mission's, or a custom game's
    // random ones with its Raids switch on.
    fn start_defence(&mut self, mission: Option<&crate::campaign::config::MissionDefenceDef>, random_raids: bool) {
        let now = self.ordinal_month();
        self.sim.start_defence(mission, random_raids, now, &GameConfigs::get().sim.defence);
    }

    // The calendar's ordinal month now (year × 12 + month - 1).
    fn ordinal_month(&self) -> u32 {
        let configs = &GameConfigs::get().sim;
        self.sim.calendar().date(configs.days_per_month, configs.seconds_per_month).ordinal_month()
    }

    // A custom game's start, on the map it was created with: its calendar from the first day of the
    // date chosen, its treasury, its risks switch, and the custom game itself (its realm, map and
    // options) for the UI and the systems that read them.
    fn start_custom_game(&mut self, settings: &CustomGameSettings) {
        let configs = GameConfigs::get();
        self.time_played_secs = 0.0; // A new city.
        self.last_saved = None;
        self.sim.calendar_mut().restart(settings.calendar.clone());
        let finance = MissionFinanceDef { starting_gold: Some(settings.starting_gold), tax_level: None, wage: None };
        self.sim.finance_mut().start_mission(&finance, &configs.sim.finance);
        self.sim.risks_mut().set_enabled(settings.fires_and_collapses);
        self.sim.faith_mut().start(settings.realm, &configs.sim.faith);
        self.sim.faith_mut().start_mission(&Default::default());
        self.sim.floods_mut().start(settings.seasons_and_floods, &Default::default(), &configs.sim.floods, &self.tile_map);
        // The map's partners, else every land partner of the realm's world map.
        let map_trade = custom_game::MapConfigs::is_initialized()
            .then(|| custom_game::MapConfigs::get().map(&settings.map_id).and_then(|map| map.trade.clone()))
            .flatten();
        if let Some((world_map, trade)) = crate::trade::custom_game_trade(settings.realm, map_trade.as_ref()) {
            let now = self.ordinal_month();
            crate::trade::start(self.sim.trade_mut(), &world_map, &trade, now, &configs.sim.trade);
        }
        // Raids at random with its Raids switch on (docs/plans/defence.md, Q9).
        self.start_defence(None, settings.raids);
        // No monuments in a custom game yet (docs/plans/monuments.md, Q12).
        self.sim.monuments_mut().start(&[]);
        // TODO(realm-ui): the difficulty, once M4 and M9 read it. Stored with the game until then
        // (CustomGameRecord).
        custom_game::set_active(Some(ActiveCustomGame::from_settings(settings)));
        // A new city, rated from its start. With its Failure switch on, debt and Legitimacy can
        // lose it as they lose a mission (docs/plans/ratings.md, §7); off, it can't be lost.
        let fails_on = if settings.failure { FailureSwitches::ON } else { FailureSwitches::OFF };
        self.sim.ratings_mut().start(fails_on);
        self.rate_city();
    }

    fn reset(
        &mut self,
        engine: &mut Engine,
        configs: &'static GameConfigs,
        reset_map: bool,
        reset_map_with_tile_def: Option<&'static TileDef>,
        new_map_size: Option<Size>,
        home_menu: bool,
    ) {
        undo_redo::clear();

        self.tile_selection = TileSelection::default();
        self.menus = Some(self.create_game_menus_from_config(engine, configs, home_menu));
        self.sim.reset_world(engine, &mut self.world, &mut self.systems, &mut self.tile_map);

        if reset_map && (self.tile_map.size_in_cells().is_valid() || new_map_size.is_some()) {
            self.tile_map.reset(reset_map_with_tile_def, new_map_size);

            if reset_map_with_tile_def.is_some() {
                // Randomize terrain tiles.
                let mut rng = Self::new_terrain_variation_rng(configs);
                self.tile_map.for_each_tile_mut(TileKind::Terrain, |_tile_map, terrain| {
                    if terrain.has_flags(TileFlags::RandomizePlacement) {
                        terrain.set_random_variation_index(&mut rng);
                    }
                });
            }

            log::info!(
                log::channel!("session"),
                "Map size: {}x{}.",
                self.tile_map.size_in_cells().width,
                self.tile_map.size_in_cells().height
            );

            self.camera.set_map_size_in_cells(self.tile_map.size_in_cells());
            self.time_played_secs = 0.0; // A new city.
            self.last_saved = None;
            new_generation();
        }

        self.sim.reset_search_graph(&mut self.tile_map);
        self.camera.center();
    }

    // ----------------------
    // Game Menus Setup:
    // ----------------------

    pub(crate) fn toggle_menus_mode(&mut self, engine: &mut Engine) {
        if let Some(mode) = self.current_menus_mode() {
            match mode {
                GameMenusMode::DevEditor => {
                    self.menus = Some(self.create_game_menus(engine, GameMenusMode::InGame));
                }
                GameMenusMode::InGame => {
                    // A briefing not yet shown would open mid-mission on the way back: drop it.
                    campaign::take_pending_briefing();
                    self.menus = Some(self.create_game_menus(engine, GameMenusMode::DevEditor));
                }
                GameMenusMode::Home => {} // Cannot toggle out of home menu.
            }
        }
    }

    fn create_game_menus(&mut self, engine: &mut Engine, menu_mode: GameMenusMode) -> Box<dyn GameMenusSystem> {
        let tile_map_rc = self.tile_map.clone();
        let mut context = make_ui_widget_context!(self, engine);

        match menu_mode {
            GameMenusMode::DevEditor => {
                log::info!(log::channel!("session"), "Loading DevEditorMenus ...");
                Box::new(DevEditorMenus::new(&mut context, tile_map_rc))
            }
            GameMenusMode::InGame => {
                log::info!(log::channel!("session"), "Loading InGameMenus ...");
                Box::new(InGameMenus::new(&mut context))
            }
            GameMenusMode::Home => {
                log::info!(log::channel!("session"), "Loading HomeMenus ...");
                Box::new(HomeMenus::new(&mut context))
            }
        }
    }

    fn create_game_menus_from_config(
        &mut self,
        engine: &mut Engine,
        configs: &'static GameConfigs,
        home_menu: bool,
    ) -> Box<dyn GameMenusSystem> {
        let menu_mode = {
            if configs.debug.skip_home_menu || !home_menu {
                if configs.debug.start_in_dev_editor_mode { GameMenusMode::DevEditor } else { GameMenusMode::InGame }
            } else {
                GameMenusMode::Home
            }
        };

        self.create_game_menus(engine, menu_mode)
    }

    // ----------------------
    // Tile Map Setup:
    // ----------------------

    // Random generator for the cosmetic terrain variations of a new map. The variations are
    // saved with the map, so seeding from the game seed keeps runs with the same seed identical.
    fn new_terrain_variation_rng(configs: &GameConfigs) -> RandomGenerator {
        RandomGenerator::seed_from_u64(launch::get().random_seed(configs))
    }

    // The new session's tile map, and why its map didn't load if it didn't (an empty map then).
    fn create_tile_map(
        world: &mut World,
        configs: &GameConfigs,
        load_map_setting: &LoadMapSetting,
    ) -> (RcMut<TileMap>, Option<String>) {
        let mut error = None;
        let tile_map = match load_map_setting {
            LoadMapSetting::None => {
                TileMap::default() // Empty dummy map.
            }
            LoadMapSetting::EmptyMap { size_in_cells, terrain_tile_category, terrain_tile_name } => {
                let map_size = if !size_in_cells.is_valid() {
                    log::error!(
                        log::channel!("session"),
                        "LoadMapSetting::EmptyMap: Invalid Tile Map dimensions! Width & height must not be zero."
                    );
                    Size::new(64, 64) // Default fallback.
                } else {
                    *size_in_cells
                };

                log::info!(log::channel!("session"), "Creating empty Tile Map. Size: {map_size}, Fill: {terrain_tile_name}");

                let mut tile_map = TileMap::with_terrain_tile(
                    map_size,
                    hash::fnv1a_from_str(terrain_tile_category),
                    hash::fnv1a_from_str(terrain_tile_name),
                );

                let mut rng = Self::new_terrain_variation_rng(configs);
                tile_map.for_each_tile_mut(TileKind::Terrain, |_tile_map, terrain| {
                    if terrain.has_flags(TileFlags::RandomizePlacement) {
                        terrain.set_random_variation_index(&mut rng);
                    }
                });

                tile_map
            }
            LoadMapSetting::Map { map } => {
                log::info!(log::channel!("session"), "Building the map '{map}' ...");
                match crate::map::load(map).and_then(|file| crate::map::build_tile_map(world, &file)) {
                    Ok(tile_map) => tile_map,
                    Err(err) => {
                        log::error!(log::channel!("session"), "The map '{map}' can't be loaded: {err}");
                        error = Some(err);
                        TileMap::default()
                    }
                }
            }
            LoadMapSetting::SaveGame { save_file } => {
                if save_file.to_str().unwrap().is_empty() {
                    log::error!(log::channel!("session"), "LoadMapSetting::SaveGame: No save file path provided!");
                }

                // Loading a save requires loading a full GameSession, so we'll just create
                // a dummy map here. The actual loading will be handled by the caller.
                TileMap::default()
            }
        };
        (RcMut::new(tile_map), error)
    }
}

// ----------------------------------------------
// Save/Load for GameSession
// ----------------------------------------------

impl Save for GameSession {
    fn pre_save(&mut self, context: &mut PreSaveContext) {
        // Capture campaign progress so it is serialized with the session.
        self.campaign_progress = campaign::capture_snapshot();

        self.tile_map.pre_save(context);
        self.world.pre_save(context);
        self.sim.pre_save(context);
        self.systems.pre_save(context);
        self.camera.pre_save(context);
        self.tile_selection.pre_save(context);

        if let Some(menus) = &mut self.menus {
            menus.pre_save(context);
        }
    }

    fn save(&self, state: &mut SaveStateImpl) -> SaveResult {
        state.save(self)
    }

    fn post_save(&mut self, context: &mut PostSaveContext) {
        self.tile_map.post_save(context);
        self.world.post_save(context);
        self.sim.post_save(context);
        self.systems.post_save(context);
        self.camera.post_save(context);
        self.tile_selection.post_save(context);

        if let Some(menus) = &mut self.menus {
            menus.post_save(context);
        }
    }
}

impl Load for GameSession {
    fn pre_load(&mut self, context: &mut PreLoadContext) {
        self.tile_map.pre_load(context);
        self.world.pre_load(context);
        self.sim.pre_load(context);
        self.systems.pre_load(context);
        self.camera.pre_load(context);
        self.tile_selection.pre_load(context);

        if let Some(menus) = &mut self.menus {
            menus.pre_load(context);
        }
    }

    fn load(&mut self, state: &SaveStateImpl) -> LoadResult {
        state.load(self)
    }

    fn post_load(&mut self, context: &mut PostLoadContext) {
        undo_redo::clear();

        self.tile_map.post_load(context);
        self.world.post_load(context);
        self.sim.post_load(context);
        self.systems.post_load(context);
        self.camera.post_load(context);
        self.tile_selection.post_load(context);

        let (configs, engine) = context.configs_and_engine();

        let mut menus = self.create_game_menus_from_config(engine, configs, false);
        menus.post_load(context);
        self.menus = Some(menus);

        if configs.sim.start_paused {
            self.sim.pause();
        } else {
            self.sim.resume();
        }

        // Restore campaign progress into the manager. No-op for campaign-driven
        // mission loads (the manager keeps its intended active mission instead),
        // which start the mission's calendar instead of the map's.
        if campaign::restore_snapshot(self.campaign_progress.clone()) {
            self.start_mission();
            if campaign::is_briefing_pending() {
                // A mission that has just started waits for its briefing's Begin (MissionBriefing).
                self.sim.pause();
            }
        }
    }
}

// ----------------------------------------------
// Save/Load Game
// ----------------------------------------------

// Save file format version. Bumped whenever the serialized layout changes in a
// way that older saves cannot be deserialized directly. Old saves must be run
// through the matching script in crates/tools/save-migration-scripts/.
const CURRENT_SAVE_VERSION: u32 = 25;

// What the menus show of a save without loading it (the home menu's Continue, the Load / Save
// dialog): whether this game can load it (its save version is this game's) and its header (blank
// for a save made before headers).
#[derive(Clone, Debug, Default)]
pub struct SaveSummary {
    pub loadable: bool,
    pub header: SaveHeader,
}

impl SaveSummary {
    // The campaign mission it was saved in, if any: the campaign's index in campaigns.json and
    // the mission's in it. None for a campaign or mission the configs no longer have.
    pub fn mission(&self) -> Option<(usize, usize)> {
        let configs = campaign::config::CampaignConfigs::get();
        let campaign_id = self.header.campaign_id.as_deref()?;
        let campaign_index = configs.campaigns.iter().position(|campaign| campaign.id == campaign_id)?;
        let mission_index = self.header.mission_index?;
        (mission_index < configs.campaigns[campaign_index].missions.len()).then_some((campaign_index, mission_index))
    }
}

// Reads a save's version and header from the start of the file, without parsing the session.
pub fn probe_save(save_file: PathRef) -> Result<SaveSummary, String> {
    let head = save_header::read_head(save_file)?;
    Ok(SaveSummary { loadable: head.save_version == CURRENT_SAVE_VERSION, header: head.header.unwrap_or_default() })
}

// The longest save name, in characters: its file name, extension included, stays within the file
// systems' 255 bytes even in 4-byte characters, and its path within FixedPath's.
pub const MAX_SAVE_NAME_CHARS: usize = 60;

// Whether `name` can name a save: a plain file name, without folders or dots (the storage gives
// the file its extension in place of whatever follows a dot, so "city.v2" would write city.json),
// of at most MAX_SAVE_NAME_CHARS characters.
pub fn is_valid_save_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_SAVE_NAME_CHARS
        && !name.contains(['/', '\\', ':', '.'])
        && !name.chars().any(char::is_control)
}

// Deletes a save and its thumbnail.
pub fn delete_save(save_file: PathRef) -> Result<(), String> {
    let result = save::storage::delete_save_file(save_file);
    save_header::bump_revision();
    match result {
        Ok(()) => {
            log::info!(log::channel!("session"), "Deleted save game '{save_file}'.");
            Ok(())
        }
        Err(err) => Err(log_session_error(err)),
    }
}

impl GameSession {
    // Logs and returns the reason on failure.
    pub(crate) fn save_game(&mut self, save_file: PathRef) -> Result<(), String> {
        log::info!(log::channel!("session"), "Saving game '{save_file}' ...");

        if cheats::get().fail_saves {
            return Err(log_session_error(format!("Saving '{save_file}' is turned off by the fail_saves cheat.")));
        }
        if !save::storage::can_write_save_file(save_file) {
            return Err(log_session_error(format!("Save game file path '{save_file}' is not accessible!")));
        }

        self.save_version = CURRENT_SAVE_VERSION;

        self.pre_save(&mut PreSaveContext::new(self.sim.cmds().clone()));
        // After pre_save: it captures the campaign's progress the header reads.
        let header = self.save_header();
        let save_result =
            save::storage::write_save_file(save_file, &SaveFileContents { save_header: &header, session: &*self });
        self.post_save(&mut PostSaveContext::new());

        // What Continue loads: every save goes through here, the autosave and session.save included.
        if save_result.is_ok() {
            profile::on_game_saved(save_file.as_str());
            let autosave = save_file.as_str() == save::storage::AUTOSAVE_FILE_NAME.as_str();
            self.last_saved = Some(LastSaved { time_played_secs: self.time_played_secs, autosave });
        }
        save_header::bump_revision();

        save_result.map_err(log_session_error)
    }

    // Saves the game (save_game), then captures this frame's city as the save's thumbnail, in game.
    pub(crate) fn save_game_with_thumbnail(
        &mut self,
        engine: &mut Engine,
        configs: &'static GameConfigs,
        save_file: PathRef,
    ) -> Result<(), String> {
        self.save_game(save_file)?;
        if self.current_menus_mode().is_some_and(|mode| mode != GameMenusMode::Home) {
            save_header::request_thumbnail(engine, configs, save_file);
        } else {
            // No city on screen to capture: the old thumbnail would show the game this replaced.
            save_header::remove_stale_thumbnail(save_file);
        }
        Ok(())
    }

    // What the save's header says of this game now.
    fn save_header(&self) -> SaveHeader {
        let configs = GameConfigs::get();
        let calendar = self.sim.calendar();
        let date = calendar.date(configs.sim.days_per_month, configs.sim.seconds_per_month);

        let mission = self.campaign_progress.active.as_ref();
        let campaign = mission.and_then(|mission| campaign::config::CampaignConfigs::get().campaign(mission.campaign_id));
        // Outside a campaign, the custom game's realm; Đại Long for a game that's neither (a preset
        // or a new map started from automation or the developer editor).
        let custom = custom_game::active().filter(|_| campaign.is_none());
        let realm = campaign.map_or_else(|| custom.map_or(Realm::DaiLong, |game| game.realm), |campaign| campaign.realm);

        SaveHeader {
            campaign_id: campaign.map(|campaign| campaign.id.clone()),
            mission_index: mission.filter(|_| campaign.is_some()).map(|mission| mission.mission_index),
            // The city the mission founds. TODO(realm-ui): a custom game's city name once Custom
            // Game asks for one.
            city_name: mission
                .zip(campaign)
                .and_then(|(mission, campaign)| campaign.missions.get(mission.mission_index))
                .and_then(|mission| mission.city_display_name())
                .map(str::to_string),
            realm: Some(realm),
            date_ordinal: Some(date.ordinal_month()),
            date_text: Some(realm::date_text(realm, calendar)),
            population: Some(self.world.stats().population.total),
            treasury: Some(self.sim.finance().balance()),
            time_played_secs: Some(self.time_played_secs),
            saved_at: save_header::saved_at_now(),
            custom_game: custom.map(|game| game.record.clone()),
        }
    }

    // Logs and returns the reason on failure. A failed load leaves the session as it was, and
    // cancels a campaign mission start waiting for this load (campaign::cancel_mission_start), so
    // the next load doesn't start the mission on another save.
    pub(crate) fn load_save_game(
        &mut self,
        engine: &mut Engine,
        configs: &'static GameConfigs,
        save_file: PathRef,
    ) -> Result<(), String> {
        let result = self.load_save_game_file(engine, configs, save_file);
        if result.is_err() {
            campaign::cancel_mission_start();
        }
        result
    }

    fn load_save_game_file(
        &mut self,
        engine: &mut Engine,
        configs: &'static GameConfigs,
        save_file: PathRef,
    ) -> Result<(), String> {
        log::info!(log::channel!("session"), "Loading save game '{save_file}' ...");

        if cheats::get().fail_loads {
            return Err(log_session_error(format!("Loading '{save_file}' is turned off by the fail_loads cheat.")));
        }

        // Check the save version before the full load. A version mismatch means
        // the full deserialize would fail with an opaque error, so probe the
        // version first and report it clearly. The header comes with it.
        let header = match save_header::read_head(save_file) {
            Ok(head) if head.save_version == CURRENT_SAVE_VERSION => head.header.unwrap_or_default(),
            Ok(head) => {
                return Err(log_session_error(format!(
                    "Cannot load '{save_file}': save version {} is incompatible (expected {}). \
                     Run it through crates/tools/save-migration-scripts/.",
                    head.save_version, CURRENT_SAVE_VERSION
                )));
            }
            Err(err) => return Err(log_session_error(err)),
        };

        let session = save::storage::load_save_file(save_file).map_err(log_session_error)?;

        // Tear down the current session before its data is replaced. Dropping a
        // live, still-ticking session leaves in-flight deferred state (e.g. spawn
        // promises) that trips the pool leak checks. Skipped on the initial load
        // into a freshly-created session, which has no map yet.
        if self.tile_map.size_in_cells().is_valid() {
            self.reset(engine, configs, false, None, None, false);
        }

        self.pre_load(&mut PreLoadContext::new(engine));
        *self = session;

        // The city's time played goes on from the save's (a mission starting on a save map
        // starts it again: start_mission, from post_load).
        self.time_played_secs = header.time_played_secs.filter(|secs| secs.is_finite() && *secs >= 0.0).unwrap_or(0.0);
        // As it was saved, by the autosave or not (a mission starting on the save's map is a new
        // city: start_mission). Its time played is the save's, so "Saved N minutes ago" counts the
        // time played since the save, which is the time since the load.
        let autosave = save_file.as_str() == save::storage::AUTOSAVE_FILE_NAME.as_str();
        self.last_saved = Some(LastSaved { time_played_secs: self.time_played_secs, autosave });
        self.post_load(&mut PostLoadContext::new(engine, configs, self.sim.rng().clone(), self.tile_map.clone()));

        // A custom game goes on from its header: its realm and options. A campaign mission is none.
        let custom = if campaign::active_mission().is_some() { None } else { ActiveCustomGame::from_header(&header) };
        custom_game::set_active(custom);

        // World stats aren't saved; count them now instead of at the first simulation step.
        self.refresh_world_stats();
        self.rate_city_if_unrated();

        // A save of a lost mission (or custom game) loads lost: its failure screen opens again,
        // paused.
        if self.sim.ratings().failure().is_some()
            && (campaign::active_mission().is_some() || custom_game::active().is_some())
        {
            self.sim.pause();
            campaign::request_failure_screen();
        }

        new_generation();
        Ok(())
    }

    // The session serialized as a save game would be (as compact JSON), without writing a file.
    pub(crate) fn save_to_string(&mut self) -> Result<String, String> {
        self.save_version = CURRENT_SAVE_VERSION;

        self.pre_save(&mut PreSaveContext::new(self.sim.cmds().clone()));
        let json = serde_json::to_string(&*self).map_err(|err| err.to_string());
        self.post_save(&mut PostSaveContext::new());

        json
    }
}

fn log_session_error(message: String) -> String {
    log::error!(log::channel!("session"), "{message}");
    message
}

// ----------------------------------------------
// In-Game UI / Debug UI
// ----------------------------------------------

impl GameSession {
    // Whether a dialog covers the HUD and the city (GameMenusSystem::covers_hud).
    pub fn menus_cover_hud(&self) -> bool {
        self.menus.as_ref().is_some_and(|menus| menus.covers_hud())
    }

    pub fn menus_begin_frame(&mut self, engine: &mut Engine) -> TileMapRenderFlags {
        if let Some(menus) = &mut self.menus {
            let mut context = make_ui_widget_context!(self, engine);
            menus.sync_skin(&mut context);
            menus.begin_frame(&mut context);
            menus.selected_render_flags()
        } else {
            TileMapRenderFlags::DrawTerrainAndObjects
        }
    }

    pub fn menus_end_frame(&mut self, engine: &mut Engine, visible_range: CellRange) {
        if let Some(menus) = &mut self.menus {
            menus.end_frame(&mut make_ui_widget_context!(self, engine), visible_range);
        }
    }

    pub fn menus_on_key_input(
        &mut self,
        engine: &mut Engine,
        key: InputKey,
        action: InputAction,
        modifiers: InputModifiers,
    ) -> UiInputEvent {
        if let Some(menus) = &mut self.menus {
            menus.handle_input(&mut make_ui_widget_context!(self, engine), GameMenusInputArgs::Key {
                key,
                action,
                modifiers,
            })
        } else {
            UiInputEvent::NotHandled
        }
    }

    pub fn menus_on_mouse_button(
        &mut self,
        engine: &mut Engine,
        button: MouseButton,
        action: InputAction,
        modifiers: InputModifiers,
    ) -> UiInputEvent {
        if let Some(menus) = &mut self.menus {
            menus.handle_input(&mut make_ui_widget_context!(self, engine), GameMenusInputArgs::Mouse {
                button,
                action,
                modifiers,
            })
        } else {
            UiInputEvent::NotHandled
        }
    }

    pub fn menus_on_scroll(&mut self, engine: &mut Engine, amount: Vec2) -> UiInputEvent {
        if let Some(menus) = &mut self.menus {
            menus.handle_input(&mut make_ui_widget_context!(self, engine), GameMenusInputArgs::Scroll { amount })
        } else {
            UiInputEvent::NotHandled
        }
    }
}
