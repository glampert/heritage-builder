use std::path::PathBuf;

use common::{
    Size,
    Vec2,
    coords::CellRange,
    time::{Milliseconds, PerfTimer, Seconds, UpdateTimer},
};
use engine::{
    Engine,
    app::{
        ApplicationEvent,
        input::{InputAction, InputKey, InputModifiers, MouseButton},
    },
    cli::{self, CliOption},
    file_sys::paths::PathRef,
    log,
    runner::RunLoop,
    save,
    screenshot::{self, ScreenshotFormat, ScreenshotId, ScreenshotOutput, ScreenshotRequest, ScreenshotScale},
    ui::{self, UiInputEvent, sound::UiSoundKey, text::UiTextCategory},
};

use crate::{
    automation::{self, Automation, CommandContext, FrameControl, ScriptRunner},
    building::{self, config::BuildingConfigs},
    campaign::{self, config::CampaignConfigs},
    cheats,
    config::GameConfigs,
    debug::{self, log_viewer::LogViewer},
    launch,
    menu::{
        self,
        GameMenusMode,
        dialog::{self, DialogMenuKind},
    },
    messages::{Message, MessageKind, MessagePriority, MessageTarget, popups},
    profile,
    prop::config::PropConfigs,
    save_header,
    session::{self, GameSession, GameSessionCmdQueue, SaveFailure, SaveFailureKind},
    sim::Simulation,
    system::GameSystems,
    tile::{
        rendering::{TileMapRenderFlags, TileMapRenderStats},
        sets::{TileDef, TileSets},
    },
    undo_redo,
    unit::config::UnitConfigs,
};

// ----------------------------------------------
// GameLoopStats
// ----------------------------------------------

#[derive(Copy, Clone, Default)]
pub struct GameLoopStats {
    pub fps: f32,
    pub total_frame_time_ms: Milliseconds,

    pub sim_frame_time_ms: Milliseconds,
    pub anim_frame_time_ms: Milliseconds,
    pub sound_frame_time_ms: Milliseconds,
    pub draw_world_frame_time_ms: Milliseconds,

    pub ui_begin_frame_time_ms: Milliseconds,
    pub ui_end_frame_time_ms: Milliseconds,
    pub ui_render_frame_time_ms: Milliseconds, // Turning the frame's UI into draw data, in Engine::end_frame.

    pub engine_begin_frame_time_ms: Milliseconds,
    pub engine_end_frame_time_ms: Milliseconds,
    pub present_frame_time_ms: Milliseconds,
}

// ----------------------------------------------
// SaveSmokeTest
// ----------------------------------------------

// Debug run mode enabled with the `--smoke-test-saves` command line argument.
// Loads every save file in the saves directory in sequence, ticking the
// simulation for a fixed duration on each before moving on to the next.
// A failed load panics so a broken save is immediately obvious.
const SMOKE_TEST_SECS_PER_SAVE: Seconds = 10.0;

struct SaveSmokeTest {
    pending: Vec<PathBuf>,    // Saves still to load (consumed back-to-front).
    current: Option<PathBuf>, // Save currently being ticked.
    elapsed_secs: Seconds,    // Time spent ticking the current save.
}

impl SaveSmokeTest {
    fn new() -> Self {
        let pending = save::storage::list_save_files();
        log::info!(log::channel!("game"), "--- Save smoke test: {} save(s) queued ---", pending.len());
        Self { pending, current: None, elapsed_secs: 0.0 }
    }
}

// ----------------------------------------------
// AfterSave
// ----------------------------------------------

// What the Game menu's "Save and quit" and "Save and exit" do once their save is written.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum AfterSaveAction {
    QuitToMainMenu,
    ExitGame,
}

struct AfterSave {
    then: AfterSaveAction,
    generation: u64,    // session::generation() when it was asked: another game by then leaves nothing.
    saved: bool,        // The save ran and succeeded (GameLoop::update_after_save).
    frames_waited: u32, // Since then, for its thumbnail.
}

// The frames a save and quit waits for its thumbnail at most.
const AFTER_SAVE_MAX_WAIT_FRAMES: u32 = 30;

// ----------------------------------------------
// GameLoop
// ----------------------------------------------

pub struct GameLoop {
    engine: &'static mut Engine,
    configs: &'static GameConfigs,

    session: Box<GameSession>,
    session_cmd_queue: GameSessionCmdQueue,

    autosave_timer: UpdateTimer,
    enable_autosave: bool,
    autosave_allowed: bool,   // Whether enable_autosave can be turned on (autosave_allowed above).
    saves_user_configs: bool, // Whether the Settings dialog writes the user configs (saves_user_configs above).

    smoke_test: Option<SaveSmokeTest>,

    // Taken with the screenshot hotkey and not yet written.
    pending_screenshots: Vec<ScreenshotId>,

    // The Game menu's "Save and quit" / "Save and exit": what to do once its save is written.
    after_save: Option<AfterSave>,

    // Runs automation commands: the console's (the log viewer), a script's, outside tools'.
    automation: Automation,
    frame_control: FrameControl,
    session_generation: u64, // Last session::generation() automation clients were told about.
    log_viewer: LogViewer,

    stats: GameLoopStats,
}

impl RunLoop for GameLoop {
    type Configs = GameConfigs;

    fn on_early_init() {
        // Script results go to stdout, so the log moves to stderr. This has to happen before the
        // first log line, which is before the command line is parsed.
        if launch::script_mode_requested() {
            log::redirect_to_stderr(true);
        }

        debug::log_viewer::LogViewer::initialize();
    }

    fn cli_options() -> &'static [CliOption] {
        launch::GAME_CLI_OPTIONS
    }

    fn cli_options_not_recorded() -> &'static [&'static str] {
        launch::GAME_CLI_OPTIONS_NOT_RECORDED
    }

    fn cli_run_modes() -> &'static [&'static str] {
        launch::GAME_CLI_RUN_MODES
    }

    fn start(engine: &'static mut Engine, configs: &'static Self::Configs) -> &'static mut Self {
        log::info!(log::channel!("game"), "--- GameLoop Initialization ---");

        // A replay runs with the configs it was recorded with.
        automation::recording::use_recorded_configs(engine);

        // Load configs / tile sets:
        Self::load_assets(engine, configs);

        // Global initialization:
        cheats::initialize();
        campaign::initialize();
        undo_redo::initialize();
        Simulation::register_callbacks();
        debug::set_show_popup_messages(configs.debug.show_popups);

        // Command-line options (--map, --seed, ...):
        let launch_options = launch::initialize(configs);

        // The player's profile, before the first session: the home menu's realm comes from it.
        // GameLoop isn't initialized while that session's menus are built, so they must pass
        // their menus mode to realm::ui_realm_for rather than call realm::ui_realm.
        // Scripts, replays and the smoke test keep it in memory so their runs leave no file and
        // don't depend on each other; a replay uses the recording's, unless --fresh-profile.
        let fresh_profile = launch_options.fresh_profile;
        profile::initialize(profile::ProfileOptions {
            read_file: !fresh_profile,
            write_file: !fresh_profile
                && launch_options.script.is_none()
                && !launch_options.smoke_test_saves
                && !engine.is_replaying(),
            recorded: automation::recording::recorded_profile(engine),
        });

        // Optional save-load smoke test run mode:
        let smoke_test = launch_options.smoke_test_saves.then(SaveSmokeTest::new);

        // Optional script run mode:
        let script = launch_options.script.as_ref().map(|options| {
            ScriptRunner::load(&options.path, options.continue_on_error).unwrap_or_else(|err| cli::exit_with_error(&err))
        });

        // Never autosave during the smoke test - it would overwrite the saves under test.
        // Scripts save when they mean to, and an autosave would make their runs differ.
        let enable_autosave = configs.save.enable_autosave && smoke_test.is_none() && script.is_none();

        // A replay autosaves when the recorded run did, since saving changes the state.
        let recorded_autosave = automation::recording::recorded_autosave(engine);
        let enable_autosave = recorded_autosave.unwrap_or(enable_autosave);

        // Whether the Settings dialog can turn autosaving on in this run: not in the smoke test or
        // a script; in a replay, when the recorded run could (for an older recording, which doesn't
        // say, when it autosaved).
        let autosave_allowed = automation::recording::recorded_autosave_allowed(engine)
            .unwrap_or(smoke_test.is_none() && script.is_none() && recorded_autosave != Some(false));

        // Whether the Settings dialog's Ok writes the user configs: not in the smoke test, a script
        // or a replay, which keep the changes in memory (as they keep the profile), so their runs
        // leave no file and don't change the player's settings; nor with --default-configs, whose
        // run never read the file, which a save would replace with this run's changes alone.
        let saves_user_configs =
            smoke_test.is_none() && script.is_none() && !engine.is_replaying() && !cli::get().has("default-configs");
        automation::recording::record_game_info(engine, enable_autosave, autosave_allowed);

        // Saves record the time they're made, but not in runs that must write the same saves each
        // time: CI compares a script's save between runs and with its replay.
        save_header::set_wall_clock(script.is_none() && !engine.is_recording() && !engine.is_replaying());

        // Scripts drive the input: the real mouse mustn't scroll the map in the middle of one.
        if script.is_some() {
            engine.set_input_capture(true);
        }

        // Create Session and GameLoop:
        let session = session::create_initial(engine, configs, launch_options).unwrap_or_else(|err| cli::fail(&err));
        let game_loop = Self {
            engine,
            configs,
            session: Box::new(session),
            session_cmd_queue: GameSessionCmdQueue::new(),
            autosave_timer: UpdateTimer::new(configs.save.autosave_frequency_secs),
            enable_autosave,
            autosave_allowed,
            saves_user_configs,
            smoke_test,
            pending_screenshots: Vec::new(),
            after_save: None,
            automation: Automation::new(script),
            frame_control: FrameControl::default(),
            session_generation: session::generation(),
            log_viewer: LogViewer::new(),
            stats: GameLoopStats::default(),
        };

        // Set global instance:
        Self::initialize(game_loop);
        Self::get_mut()
    }

    fn shutdown() {
        // Terminate game session:
        {
            let this = Self::get_mut();
            session::destroy(&mut this.session, this.engine, this.configs);
        }

        // Terminate singleton instances.
        Self::terminate();
        Self::unload_assets();
    }

    // RunLoop::get_mut impl.
    fn get_mut() -> &'static mut Self {
        Self::get_mut() // Delegates to singleton_late_init! generated method.
    }

    fn update(&mut self) {
        let frame_timer = PerfTimer::begin();

        let (delta_time_secs, cursor_screen_pos, begin_frame_time_ms) = self.engine.begin_frame();

        // From the measured frame time, which differs from delta_time_secs under --fixed-dt.
        let real_delta_time_secs = self.engine.frame_clock().real_delta_time();
        self.stats.fps = if real_delta_time_secs > 0.0 { 1.0 / real_delta_time_secs } else { 0.0 };

        self.update_autosave();
        self.update_screenshots();
        save_header::poll_thumbnails(self.engine);
        self.notify_constructions_completed();
        self.notify_finances();
        self.notify_minimap_alerts();
        self.record_finished_missions();
        self.notify_risks();
        self.notify_faith();
        self.notify_floods();
        self.notify_farms();
        self.notify_trade();
        self.notify_defence();
        self.notify_monuments();
        self.run_mission_events();
        self.notify_failure_warnings();
        self.notify_file_failures();
        self.update_after_save();
        self.session_cmd_queue.execute(&mut self.session, self.engine, self.configs);

        // Automation commands run here: the world is unlocked and no SimContext is live.
        self.automation.update(&mut CommandContext {
            engine: self.engine,
            session: &mut self.session,
            session_cmds: &mut self.session_cmd_queue,
            configs: self.configs,
            frame_control: &mut self.frame_control,
            stats: &self.stats,
        });

        self.notify_session_change();
        self.apply_display_settings();

        if self.smoke_test.is_some() {
            self.update_smoke_test(delta_time_secs);
        }

        // Input Events:
        for event in self.engine.app_events().clone() {
            self.handle_app_event(event);
        }

        // Time played: real time in game, paused or not (the frame's step, fixed under --fixed-dt).
        if self.is_in_game() {
            self.session.advance_time_played(delta_time_secs);
        }

        // Game Logic:
        let visible_range = self.update_simulation(cursor_screen_pos, delta_time_secs);
        if self.is_in_game() {
            // The City book's trends: the city at the start of each month.
            crate::city::history::sample_if_new_month(self.session.world(), self.session.sim());
        }

        // Rendering:
        let render_flags = self.menus_begin_frame();
        self.draw_tile_map(delta_time_secs, visible_range, render_flags);
        self.menus_end_frame(visible_range);

        // Sound System Update:
        self.update_sound_system();

        let (end_frame_time_ms, ui_render_time_ms, present_frame_time_ms) = self.engine.end_frame();

        self.stats.engine_begin_frame_time_ms = begin_frame_time_ms;
        self.stats.engine_end_frame_time_ms = end_frame_time_ms;
        self.stats.ui_render_frame_time_ms = ui_render_time_ms;
        self.stats.present_frame_time_ms = present_frame_time_ms;
        self.stats.total_frame_time_ms = frame_timer.end();
    }

    #[inline]
    fn is_running(&self) -> bool {
        self.engine.is_running()
    }

    fn finish_run(&mut self) {
        self.automation.finish_run(self.engine);

        // A recording stores the final state's checksum, and a replay must end with the same.
        if self.engine.needs_final_checksum() {
            let checksum = automation::recording::final_state_checksum(&mut self.session);
            self.engine.set_final_checksum(checksum);
        }
    }
}

impl GameLoop {
    // ----------------------
    // Public GameLoop API:
    // ----------------------

    // Leaving at once replaces a save and quit still waiting for its save (save_and_then).
    #[inline]
    pub fn quit_game(&mut self) {
        self.after_save = None;
        self.engine.app_mut().request_quit();
    }

    // Switches between the developer editor's menus and the in-game HUD at the start of the next
    // frame, as Ctrl+/ does (the Screens menu's previews: menu::dialog::preview).
    #[inline]
    pub fn toggle_menus_mode(&mut self) {
        self.session_cmd_queue.push_toggle_menus_mode();
    }

    #[inline]
    pub fn quit_to_main_menu(&mut self) {
        self.after_save = None;
        self.session_cmd_queue.push_quit_to_main_menu();
    }

    #[inline]
    pub fn reset_session(&mut self, reset_map_with_tile_def: Option<&'static TileDef>, new_map_size: Option<Size>) {
        self.session_cmd_queue.push_reset_session(reset_map_with_tile_def, new_map_size);
    }

    #[inline]
    pub fn load_map(&mut self, map: &str) {
        self.session_cmd_queue.push_load_map(map);
    }

    #[inline]
    pub fn start_custom_game(&mut self, settings: crate::custom_game::CustomGameSettings) {
        self.session_cmd_queue.push_start_custom_game(settings);
    }

    #[inline]
    pub fn load_save_game(&mut self, save_file_name: PathRef) {
        self.session_cmd_queue.push_load_save_game(save_file_name);
    }

    #[inline]
    pub fn save_game(&mut self, save_file_name: PathRef) {
        self.session_cmd_queue.push_save_game(save_file_name);
    }

    // Saves the game in the autosave's slot (Continue loads it) at the start of the next frame, then
    // quits to the home menu or exits the game once the save and its thumbnail are written: the Game
    // menu's "Save and quit" and "Save and exit". A save that fails quits nothing (the failure is
    // logged); cancel_save_and_then, a direct quit or another game before then drop it.
    pub fn save_and_then(&mut self, then: AfterSaveAction) {
        if self.after_save.is_some() {
            return; // One at a time.
        }
        self.after_save = Some(AfterSave { then, generation: session::generation(), saved: false, frames_waited: 0 });
    }

    // Drops a save and quit that hasn't left yet (its save, if written, stays).
    #[inline]
    pub fn cancel_save_and_then(&mut self) {
        self.after_save = None;
    }

    // When this city was last saved or loaded, and its time played now (the Game menu's "Saved N
    // minutes ago").
    #[inline]
    pub fn last_saved(&self) -> (Option<session::LastSaved>, f64) {
        (self.session.last_saved(), self.session.time_played_secs())
    }

    #[inline]
    pub fn is_autosave_enabled(&self) -> bool {
        self.enable_autosave
    }

    #[inline]
    pub fn enable_autosave(&mut self, enable: bool) {
        self.enable_autosave = enable;
    }

    // Whether the Settings dialog's changes are written to the user configs in this run (not in the
    // smoke test, a script or a replay).
    #[inline]
    pub fn saves_user_configs(&self) -> bool {
        self.saves_user_configs
    }

    // The player's autosave settings (the Settings dialog): whether to autosave, in the runs that
    // may (never in the smoke test or a script), and how often, from now on.
    pub fn apply_autosave_settings(&mut self, enable: bool, frequency_secs: Seconds) {
        self.enable_autosave = enable && self.autosave_allowed;
        if self.autosave_timer.update_frequency_secs != frequency_secs {
            self.autosave_timer = UpdateTimer::new(frequency_secs);
        }
    }

    #[inline]
    pub fn is_in_home_menu(&self) -> bool {
        self.session.current_menus_mode() == Some(GameMenusMode::Home)
    }

    // The menus showing: Home, the game's, or the developer editor's.
    #[inline]
    pub fn session_menus_mode(&self) -> Option<GameMenusMode> {
        self.session.current_menus_mode()
    }

    #[inline]
    pub fn is_in_game(&self) -> bool {
        !self.is_in_home_menu()
    }

    #[inline]
    pub fn systems(&self) -> &GameSystems {
        self.session.systems()
    }

    #[inline]
    pub fn systems_mut(&mut self) -> &mut GameSystems {
        self.session.systems_mut()
    }

    #[inline]
    pub fn sim(&self) -> &Simulation {
        self.session.sim()
    }

    #[inline]
    pub fn sim_mut(&mut self) -> &mut Simulation {
        self.session.sim_mut()
    }

    #[inline]
    pub fn stats(&self) -> &GameLoopStats {
        &self.stats
    }

    #[inline]
    pub fn tile_map_render_stats(&self) -> &TileMapRenderStats {
        self.session.tile_map_render_stats()
    }

    #[inline]
    pub fn set_grid_line_thickness(&mut self, thickness: f32) {
        self.session.set_grid_line_thickness(thickness);
    }

    #[inline]
    pub fn grid_line_thickness(&self) -> f32 {
        self.session.grid_line_thickness()
    }

    // ----------------------
    // Internal:
    // ----------------------

    fn load_assets(engine: &mut Engine, configs: &GameConfigs) {
        let load_assets_timer = PerfTimer::begin();

        log::info!(log::channel!("game"), "Loading Game Assets ...");

        BuildingConfigs::load();
        log::info!(log::channel!("game"), "BuildingConfigs loaded.");

        UnitConfigs::load();
        log::info!(log::channel!("game"), "UnitConfigs loaded.");

        PropConfigs::load();
        log::info!(log::channel!("game"), "PropConfigs loaded.");

        CampaignConfigs::load();
        log::info!(log::channel!("game"), "CampaignConfigs loaded.");

        crate::custom_game::MapConfigs::load();
        log::info!(log::channel!("game"), "MapConfigs loaded.");

        crate::world_map::WorldMapConfigs::load(); // After the campaigns: one file per campaign.
        log::info!(log::channel!("game"), "WorldMapConfigs loaded.");

        crate::story::StoryConfigs::load(); // After the campaigns: one file per campaign that has a story.
        log::info!(log::channel!("game"), "StoryConfigs loaded.");

        crate::faith::FaithConfigs::load(); // After the campaigns: a patron's `appears` names a mission.
        log::info!(log::channel!("game"), "FaithConfigs loaded.");

        crate::ratings::RatingConfigs::load();
        log::info!(log::channel!("game"), "RatingConfigs loaded.");

        let tex_cache = engine.texture_cache_mut();
        TileSets::load(tex_cache, configs.engine.use_packed_texture_atlas, configs.debug.skip_loading_tile_sets, false);
        log::info!(log::channel!("game"), "TileSets loaded.");

        // After the campaigns, faith and the tile sets: missions offer monuments, patrons favour them, and
        // each is its own tile.
        crate::monuments::MonumentConfigs::load();
        log::info!(log::channel!("game"), "MonumentConfigs loaded.");
        // The missions' unlocks name tiles (docs/plans/missions-1-5.md, §2).
        let campaigns = crate::campaign::config::CampaignConfigs::get();
        for problem in
            crate::campaign::unlock_problems(campaigns).into_iter().chain(crate::campaign::bootstrap::problems(campaigns))
        {
            log::error!(log::channel!("campaign"), "{problem}");
        }

        // Before any menu is built: widgets read the style and measure text when they're created.
        let pixels_per_point = engine.app().content_scale().x;
        // The UI skins hold the retail styles and sounds (menu::skin).
        if let Err(err) = menu::skin::load(engine.ui_system_mut(), pixels_per_point) {
            panic!("Can't load the UI skins: {err}"); // No text can be drawn without their fonts.
        }
        menu::skin::apply_sounds(engine.sound_system_mut());
        // The player's UI scale (the Settings dialog), before any menu measures text.
        menu::skin::set_ui_scale(engine.ui_system_mut(), configs.display.ui_scale());

        let load_assets_time_ms = load_assets_timer.end();
        log::info!(log::channel!("game"), "Load Assets took: {:.1}ms", load_assets_time_ms);
    }

    fn unload_assets() {
        TileSets::terminate();
        crate::custom_game::MapConfigs::terminate();
        CampaignConfigs::terminate();
        PropConfigs::terminate();
        UnitConfigs::terminate();
        BuildingConfigs::terminate();
        GameConfigs::terminate();
    }

    // ----------------------
    // Update & Rendering:
    // ----------------------

    fn update_simulation(&mut self, cursor_screen_pos: Vec2, delta_time_secs: Seconds) -> CellRange {
        if !self.is_in_game() {
            return CellRange::default(); // No simulation to update while at the home menus.
        }

        let visible_range = self.update_camera(cursor_screen_pos, delta_time_secs);

        // Automation can hold the simulation still while rendering goes on (frame.hold).
        if !self.frame_control.should_update_simulation() {
            return visible_range;
        }

        let sim_update_timer = PerfTimer::begin();
        self.session.update_simulation(self.engine, delta_time_secs);
        self.stats.sim_frame_time_ms = sim_update_timer.end();

        let anim_update_timer = PerfTimer::begin();
        self.session.update_anims(visible_range, delta_time_secs);
        self.stats.anim_frame_time_ms = anim_update_timer.end();

        visible_range
    }

    fn update_camera(&mut self, cursor_screen_pos: Vec2, delta_time_secs: Seconds) -> CellRange {
        let viewport_size = self.engine.app().window_size();
        // A dialog over the city (the world map, the Game menu) holds it still too.
        let is_any_ui_item_hovered = self.engine.ui_system().is_any_widget_hovered() || self.session.menus_cover_hud();

        let max_height = self.session.tile_map().elevation().max_height();
        let camera = self.session.camera_mut();
        camera.set_viewport_size(viewport_size);
        camera.set_raised_terrain(max_height);
        camera.update_zooming(delta_time_secs);

        // Map scrolling, if cursor not hovering a menu item.
        if !is_any_ui_item_hovered {
            camera.update_scrolling(cursor_screen_pos, delta_time_secs);
        } else {
            camera.stop_scrolling();
        }

        camera.visible_cells_range()
    }

    fn update_sound_system(&mut self) {
        let sound_update_timer = PerfTimer::begin();
        let listener_position = self.session.camera().iso_world_position();
        self.engine.sound_system_mut().update(listener_position);
        self.stats.sound_frame_time_ms = sound_update_timer.end();
    }

    // A save and quit: writes its save (here, where the session command queue would, before it
    // runs), then runs its action once the thumbnail is written. Its own save's result decides,
    // whatever else saves meanwhile (an autosave).
    fn update_after_save(&mut self) {
        let Some(after_save) = &mut self.after_save else {
            return;
        };
        if after_save.generation != session::generation() {
            self.after_save = None; // Another game since: it leaves nothing.
            return;
        }
        if !after_save.saved {
            let result = self.session.save_game_with_thumbnail(self.engine, self.configs, save::storage::AUTOSAVE_FILE_NAME);
            match result {
                Ok(()) => after_save.saved = true,
                Err(reason) => {
                    // Logged by the save; the player is told (notify_save_failures).
                    log::error!(log::channel!("session"), "The save before quitting failed: staying in the game.");
                    let kind = match after_save.then {
                        AfterSaveAction::QuitToMainMenu => SaveFailureKind::BeforeQuit,
                        AfterSaveAction::ExitGame => SaveFailureKind::BeforeExit,
                    };
                    self.session_cmd_queue.note_save_failure(SaveFailure::new(
                        save::storage::AUTOSAVE_FILE_NAME,
                        reason,
                        kind,
                    ));
                    self.after_save = None;
                }
            }
            return;
        }
        // The thumbnail is captured at the end of the frame the save ran in, so the city must stay
        // on screen until then. A capture that never reports doesn't hold the quit for long.
        after_save.frames_waited += 1;
        if save_header::has_pending_thumbnails() && after_save.frames_waited < AFTER_SAVE_MAX_WAIT_FRAMES {
            return;
        }
        let then = after_save.then;
        self.after_save = None;
        match then {
            AfterSaveAction::QuitToMainMenu => self.quit_to_main_menu(),
            AfterSaveAction::ExitGame => self.quit_game(),
        }
    }

    fn update_autosave(&mut self) {
        if !self.enable_autosave || !self.is_in_game() {
            return; // Don't autosave while in the home/main menu.
        }

        // Held while the Load / Save dialog is open: a save there would read its list again and
        // build it anew, under the player picking a save or typing a name. The timer pauses meanwhile
        // and goes on from where it stopped once the dialog closes.
        if dialog::is_initialized() && dialog::is_in_stack(DialogMenuKind::LoadOrSaveGame) {
            return;
        }

        // Nor while a mission's briefing is waiting to open or open: a save before its Begin would
        // load as a mission under way, which opens no briefing (and so offers no choice point's
        // sites). The timer pauses the same way.
        if campaign::is_briefing_pending()
            || (dialog::is_initialized() && dialog::is_in_stack(DialogMenuKind::MissionBriefing))
        {
            return;
        }

        // Nor while a story sequence plays or what follows it is still to open (a mission's
        // briefing, its debrief's way on): a save then would load without them.
        if dialog::is_story_playing() {
            return;
        }

        // Nor with a session switch queued (a Quit to menu this frame): the save would run after
        // it and save the next session (the home menu's) in the autosave's slot.
        if self.session_cmd_queue.has_session_switch() {
            return;
        }

        // Nor once the mission is lost (docs/plans/ratings.md, §4): Continue would load the lost
        // city. It stops for the session.
        if self.session.sim().ratings().failure().is_some() {
            return;
        }

        let delta_time_secs = self.engine.frame_clock().delta_time();

        if self.autosave_timer.tick(delta_time_secs).should_update() {
            self.session_cmd_queue.push_autosave();
        }
    }

    // The UI scale the configs have (the Settings dialog's Ok, config.set), once it changed: the
    // menus build again with it this frame (menu::skin::set_ui_scale). Here, before anything draws,
    // since it changes the styles the widgets measure with.
    fn apply_display_settings(&mut self) {
        let scale = self.configs.display.ui_scale();
        if scale != menu::skin::ui_scale() {
            menu::skin::set_ui_scale(self.engine.ui_system_mut(), scale);
        }
    }

    // Tells automation clients (see engine::automation::server) when the session became a different
    // game. Session changes happen in the session command queue and in automation commands.
    fn notify_session_change(&mut self) {
        let generation = session::generation();
        if generation == self.session_generation {
            return;
        }
        self.session_generation = generation;
        crate::messages::clear(); // Each game's notices are its own.
        crate::city::history::clear(); // And its history.

        let map_size = self.session.tile_map().size_in_cells();
        self.engine.send_automation_event(
            "session.changed",
            serde_json::json!({
                "menus_mode": self.session.current_menus_mode().map(|mode| format!("{mode:?}")),
                "map_size": [map_size.width, map_size.height],
                "frame": self.engine.frame_clock().frame_number(),
            }),
        );
    }

    // A message (the HUD's log) for each building the player had built that completed last frame, and one
    // ConstructionCompleted sound for them all (not Notification).
    fn notify_constructions_completed(&mut self) {
        let completed = building::construction::take_completed();
        if completed.is_empty() {
            return;
        }

        for notice in completed {
            let text =
                ui::text::format(UiTextCategory::Messages, "toast.construction_completed", &[("building", &notice.name)]);
            self.post_message(
                Message::new(MessageKind::Construction, text)
                    .with_target(MessageTarget::Building(notice.building, notice.cell)),
            );
        }
        ui::sound::play(self.engine.sound_system_mut(), UiSoundKey::ConstructionCompleted);
    }

    // A message for each debt notice the simulation raised last frame (sim::finance::Finance). Going into
    // debt and the warnings play Alert; getting out of debt is good news and plays Notification.
    // Each on the City book's Finances page; the warnings 3 months and 1 month before the debt is
    // overdue open a popup while the game can be lost to it.
    fn notify_finances(&mut self) {
        let notices = self.session.sim_mut().finance_mut().take_notices();
        let balance = self.session.sim().finance().balance();
        let can_lose = self.session.sim().ratings().fails_on().debt;
        for notice in notices {
            let good_news = notice.is_good_news();
            let sound = if good_news { UiSoundKey::Notification } else { UiSoundKey::Alert };
            let kind = if good_news { MessageKind::Finance } else { MessageKind::Warning };
            let popup = popups::debt(&notice, balance, can_lose);
            self.post_message(
                Message::new(kind, notice.text).with_target(MessageTarget::CityPage("finances")).with_popup(popup),
            );
            ui::sound::play(self.engine.sound_system_mut(), sound);
        }
    }

    // A Warning for each save and load that failed since last frame (session::SaveFailure,
    // LoadFailure), with a popup that opens at once over any dialog (the Load / Save dialog stays open
    // after its Save or a failed Load), in game or in the home menu, whether or not event popups are
    // on: only the first of the autosave's failures in a row opens one. The developer editor, which
    // draws no dialogs, shows a toast.
    fn notify_file_failures(&mut self) {
        let saves = self.session_cmd_queue.take_save_failures();
        let loads = self.session_cmd_queue.take_load_failures();
        let messages = saves.iter().map(popups::save_failed_message).chain(loads.iter().map(popups::load_failed_message));
        for message in messages.collect::<Vec<_>>() {
            ui::sound::play(self.engine.sound_system_mut(), UiSoundKey::Alert);
            let dev_editor = self.session.current_menus_mode() == Some(GameMenusMode::DevEditor);
            if dev_editor {
                self.engine.ui_system().show_toast(message.text.clone());
            }
            let has_popup = message.popup.is_some();
            let id = crate::messages::post(message, self.session.sim().calendar().ordinal_month());
            if has_popup && !dev_editor {
                crate::messages::queue_urgent_popup(id);
            }
        }
    }

    // An Alert for the minimap alerts raised since last frame.
    fn notify_minimap_alerts(&mut self) {
        if self.session.tile_map_mut().minimap_mut().take_raised_alerts() > 0 {
            ui::sound::play(self.engine.sound_system_mut(), UiSoundKey::Alert);
        }
    }

    // The campaign missions whose goals were met last frame go in the player's profile, with the
    // distinctions they earned.
    fn record_finished_missions(&mut self) {
        for finished in campaign::take_finished_missions() {
            profile::on_mission_finished(finished.campaign_id, finished.mission_index, &finished.distinctions);
        }
    }

    // A message for each fire, fire put out, building burnt down, collapse and outbreak last
    // frame (building::risks), at its building or where it stood. A fire put out and an outbreak
    // over are less pressing. An outbreak opens a popup.
    fn notify_risks(&mut self) {
        use building::risks::RiskNoticeKind;
        for notice in building::risks::take_notices() {
            let priority = match notice.kind {
                RiskNoticeKind::FireOut => MessagePriority::Info,
                RiskNoticeKind::OutbreakOver => MessagePriority::Notice,
                RiskNoticeKind::Fire | RiskNoticeKind::BurntDown | RiskNoticeKind::Collapsed | RiskNoticeKind::Outbreak => {
                    MessagePriority::Warning
                }
            };
            let popup = popups::outbreak(&notice);
            self.post_message(
                Message::new(MessageKind::Warning, notice.text)
                    .with_priority(priority)
                    .with_target(notice.target)
                    .with_popup(popup),
            );
        }
    }

    // A message for each blessing and misfortune that came last frame (faith::events): a blessing
    // is a Faith message and plays Notification, a misfortune a Warning and plays Alert (a fire's,
    // a collapse's and an outbreak's own notices and minimap alerts come from the risks). Each on
    // the City book's Heritage page, where the patrons and festivals are. A blessing or misfortune
    // opens a popup.
    fn notify_faith(&mut self) {
        let notices = self.session.sim_mut().faith_mut().take_notices();
        let realm = self.session.sim().faith().realm();
        for notice in notices {
            let popup = popups::faith(&notice, realm);
            let (kind, sound) = if notice.is_good_news() {
                (MessageKind::Faith, UiSoundKey::Notification)
            } else {
                (MessageKind::Warning, UiSoundKey::Alert)
            };
            self.post_message(
                Message::new(kind, notice.text).with_target(MessageTarget::CityPage("heritage")).with_popup(popup),
            );
            ui::sound::play(self.engine.sound_system_mut(), sound);
        }
    }

    // The month's harvests (crate::farms), as a Harvest message with the Notification sound, on the
    // City book's Food page.
    fn notify_farms(&mut self) {
        for notice in crate::farms::take_notices() {
            let good = notice.good.display_name().to_lowercase();
            let text = ui::text::format_count(UiTextCategory::Messages, "farms.harvest", notice.fields as i64, &[
                ("amount", &notice.amount.to_string()),
                ("good", &good),
            ]);
            self.post_message(Message::new(MessageKind::Harvest, text).with_target(MessageTarget::CityPage("food")));
            ui::sound::play(self.engine.sound_system_mut(), UiSoundKey::Notification);
        }
    }

    // Trade's notices (crate::trade): a caravan, a ship or envoys at their partner on the world
    // map, a request on the Goods page. A request opened or failed opens a popup.
    fn notify_trade(&mut self) {
        let notices = crate::trade::take_notices();
        let realm = self.session.sim().realm();
        for notice in notices {
            let name = crate::trade::partner_name(self.session.sim().trade(), notice.partner());
            let (message, sound) = crate::trade::notice_message(&notice, &name);
            self.post_message(message.with_popup(popups::request(&notice, &name, realm)));
            ui::sound::play(self.engine.sound_system_mut(), sound);
        }
    }

    // The warnings that the mission may be lost (docs/plans/ratings.md, §4), in the game's realm's
    // words.
    fn notify_failure_warnings(&mut self) {
        let notices = crate::ratings::failure::take_notices();
        let realm = self.session.sim().realm();
        for notice in notices {
            let (message, sound) = crate::ratings::failure::notice_message(&notice, realm);
            let popup = popups::failure(&notice, &message.text, realm, &self.failure_context(realm));
            self.post_message(message.with_popup(popup));
            ui::sound::play(self.engine.sound_system_mut(), sound);
        }
    }

    // The river (crate::floods): its rising with the wet season and the water going down are Season
    // messages with the Notification sound; the flood is a Warning with Alert (its minimap pings
    // come from the flood). Each at its place on the river, where it has one.
    fn notify_floods(&mut self) {
        let notices = crate::floods::take_notices();
        if notices.is_empty() {
            return;
        }
        let floods = self.session.sim().floods();
        let river = crate::floods::river_name(floods.profile());
        let sources = floods.profile().sources.clone();
        let months = floods.flood().map_or(0, |flood| flood.months_left);
        let dykes = !floods.dyke_wear().is_empty();
        for notice in notices {
            let (message, sound) = crate::floods::notice_message(&notice, &river, &sources);
            self.post_message(message.with_popup(popups::flood(&notice, &river, months, dykes)));
            ui::sound::play(self.engine.sound_system_mut(), sound);
        }
    }

    // The walls' breaches (crate::defence), each a Warning at its cell with the Alert sound.
    fn notify_defence(&mut self) {
        let notices = self.session.sim_mut().defence_mut().take_notices();
        for notice in notices {
            let (message, sound) = crate::defence::notice_message(&notice);
            self.post_message(message);
            ui::sound::play(self.engine.sound_system_mut(), sound);
        }
    }

    // The monuments' notices (crate::monuments): a stage finished, the monument finished (an event
    // popup; recorded in the profile for the stele and the world map, in a campaign mission) and a
    // month's wait (a Warning).
    fn notify_monuments(&mut self) {
        let notices = self.session.sim_mut().monuments_mut().take_notices();
        let realm = self.session.sim().realm();
        for notice in notices {
            if crate::monuments::is_finished_notice(&notice)
                && let Some(active) = campaign::active_mission()
            {
                profile::on_monument_finished(active.campaign_id, &notice.id);
            }
            let (message, sound) = crate::monuments::notice_message(&notice);
            self.post_message(message.with_popup(popups::monument(&notice, realm)));
            ui::sound::play(self.engine.sound_system_mut(), sound);
        }
    }

    // A campaign mission's events whose triggers hold, each sent once (campaign::events), checked
    // every 30 frames.
    fn run_mission_events(&mut self) {
        if !self.engine.frame_clock().frame_number().is_multiple_of(30) || self.is_in_home_menu() {
            return;
        }
        let due = campaign::events::due(self.session.world(), self.session.tile_map(), self.session.sim());
        for event in due {
            campaign::events::mark_fired(&event.id);
            let message = campaign::events::message(&event, self.session.world(), self.session.tile_map());
            self.post_message(message);
            ui::sound::play(self.engine.sound_system_mut(), ui::sound::UiSoundKey::Notification);
        }
    }

    // A notice for the HUD's message log, dated this month; the developer editor, which draws no
    // log, shows it as a toast as it always did. An important event's popup is queued to open
    // (InGameMenus) while event popups are on, but not under the developer editor.
    fn post_message(&mut self, message: Message) {
        let dev_editor = self.session.current_menus_mode() == Some(GameMenusMode::DevEditor);
        if dev_editor {
            self.engine.ui_system().show_toast(message.text.clone());
        }
        let has_popup = message.popup.is_some();
        let id = crate::messages::post(message, self.session.sim().calendar().ordinal_month());
        if has_popup && self.configs.display.event_popups && !dev_editor {
            crate::messages::queue_popup(id);
        }
    }

    // What a failure warning's popup lists: the fourth rating's three lowest drivers (their names in
    // `realm`'s words and values), and the game's goals not met yet (each one's text, what's
    // achieved and its target).
    fn failure_context(&self, realm: crate::realm::Realm) -> popups::FailureContext {
        let mut drivers: Vec<(String, i32)> = crate::ratings::views(self.session.sim().ratings(), realm)
            .and_then(|views| views.into_iter().find(|view| view.kind == crate::sim::ratings::RatingKind::Legitimacy))
            .map(|view| view.drivers)
            .unwrap_or_default();
        drivers.sort_by_key(|(_, value)| *value);
        drivers.truncate(crate::messages::MAX_EVENT_LINES);

        let stats = self.session.world().stats();
        let digits = dialog::group_digits;
        let unmet = campaign::game_requirements()
            .map(|requirements| {
                requirements
                    .goals
                    .iter()
                    .filter(|goal| !goal.is_met(stats))
                    .take(crate::messages::MAX_EVENT_LINES)
                    .map(|goal| {
                        let (text, target, achieved) = dialog::goal_line(goal, stats, realm);
                        popups::UnmetGoal { goal: text, achieved: digits(achieved), target: digits(target) }
                    })
                    .collect()
            })
            .unwrap_or_default();
        popups::FailureContext { drivers, unmet }
    }

    // Saves the current frame to screenshots/. A toast reports the result once it's written.
    fn take_screenshot(&mut self, include_ui: bool) {
        let path = self.engine.new_screenshot_path();
        let id = self.engine.request_screenshot(ScreenshotRequest {
            include_ui,
            scale: ScreenshotScale::Pixels,
            format: ScreenshotFormat::Png,
            output: ScreenshotOutput::File(path),
            encode_in_frame: false,
        });
        self.pending_screenshots.push(id);
    }

    fn update_screenshots(&mut self) {
        let engine = &mut *self.engine;

        self.pending_screenshots.retain(|id| {
            let Some(result) = engine.take_screenshot_result(*id) else {
                return true; // Still being written.
            };

            match result {
                Ok(screenshot) => {
                    let path = screenshot.path.unwrap_or_default();
                    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
                    log::info!(log::channel!("game"), "Saved screenshot: {}", path.display());
                    let message =
                        ui::text::format(UiTextCategory::Messages, "toast.screenshot_saved", &[("file", &file_name)]);
                    show_toast(engine, message, UiSoundKey::Notification);
                }
                Err(err) => {
                    log::error!(log::channel!("game"), "Screenshot failed: {err}");
                    let message = ui::text::format(UiTextCategory::Messages, "toast.screenshot_failed", &[("error", &err)]);
                    show_toast(engine, message, UiSoundKey::Alert);
                }
            }

            false
        });
    }

    // Drives the `--smoke-test-saves` run mode: loads each save in turn,
    // ticks it for SMOKE_TEST_SECS_PER_SAVE, then quits once all have loaded.
    fn update_smoke_test(&mut self, delta_time_secs: Seconds) {
        // Advance to the next save once the current one has ticked long enough.
        let advance = {
            let test = self.smoke_test.as_mut().unwrap();
            if test.current.is_none() {
                true // First save not loaded yet.
            } else {
                test.elapsed_secs += delta_time_secs;
                test.elapsed_secs >= SMOKE_TEST_SECS_PER_SAVE
            }
        };

        if !advance {
            return;
        }

        match self.smoke_test.as_mut().unwrap().pending.pop() {
            Some(save_file) => {
                log::info!(log::channel!("game"), "Save smoke test: loading '{}' ...", save_file.display());

                let loaded = self.session.load_save_game(self.engine, self.configs, PathRef::from_path(&save_file));
                if let Err(err) = loaded {
                    panic!("Save smoke test: FAILED to load save '{}': {err}", save_file.display());
                }

                // Ensure the simulation ticks regardless of the start_paused config.
                self.session.sim_mut().resume();

                let test = self.smoke_test.as_mut().unwrap();
                test.current = Some(save_file);
                test.elapsed_secs = 0.0;
            }
            None => {
                log::info!(log::channel!("game"), "--- Save smoke test: all saves loaded successfully ---");
                self.smoke_test = None;
                self.quit_game();
            }
        }
    }

    fn draw_tile_map(&mut self, delta_time_secs: Seconds, visible_range: CellRange, flags: TileMapRenderFlags) {
        if !self.is_in_game() {
            return; // We don't have a tile map to render while at the home menus.
        }

        let draw_world_timer = PerfTimer::begin();
        self.session.draw_tile_map(self.engine, delta_time_secs, visible_range, flags);
        self.stats.draw_world_frame_time_ms = draw_world_timer.end();
    }

    fn handle_app_event(&mut self, event: ApplicationEvent) {
        match event {
            ApplicationEvent::WindowResize { window_size, framebuffer_size } => {
                self.session.camera_mut().set_viewport_size(window_size);
                log::info!(log::channel!("game"), "Resized Window: {window_size}, Framebuffer: {framebuffer_size}");
            }
            ApplicationEvent::KeyInput(key, action, modifiers) => {
                // PrintScreen / F12, with [SHIFT] to leave out the UI.
                if let Some(hotkey) = screenshot::match_hotkey(key, action, modifiers) {
                    self.take_screenshot(hotkey.include_ui);
                    return;
                }

                let mut input_event = if self.is_in_game() {
                    self.session.camera_mut().on_key_input(key, action, modifiers)
                } else {
                    UiInputEvent::NotHandled
                };

                // [CTRL]+[/]: Toggle between DevEditor menu / HUD menu.
                if input_event.not_handled()
                    && action == InputAction::Press
                    && key == InputKey::Slash
                    && modifiers.intersects(InputModifiers::Control)
                {
                    self.session_cmd_queue.push_toggle_menus_mode();
                    input_event = UiInputEvent::Handled;
                }

                // [`]: Open or close the console (log viewer), in any menus mode.
                if input_event.not_handled()
                    && action == InputAction::Press
                    && key == InputKey::GraveAccent
                    && !modifiers.intersects(InputModifiers::Control | InputModifiers::Alt | InputModifiers::Super)
                {
                    let is_open = self.log_viewer.is_open();
                    self.log_viewer.show(!is_open);
                    input_event = UiInputEvent::Handled;
                }

                if input_event.not_handled() {
                    self.menus_on_key_input(key, action, modifiers);
                }
            }
            ApplicationEvent::Scroll(amount) => {
                // If we're not hovering over a UI menu...
                let input_event = if self.is_in_game() && !self.engine.ui_system().is_handling_mouse_input() {
                    self.session.camera_mut().on_mouse_scroll(amount)
                } else {
                    UiInputEvent::NotHandled
                };

                if input_event.not_handled() {
                    self.menus_on_scroll(amount);
                }
            }
            ApplicationEvent::MouseButton(button, action, modifiers) => {
                self.menus_on_mouse_button(button, action, modifiers);
            }
            _ => {}
        }
    }

    // ----------------------
    // In-Game UI / Debug UI:
    // ----------------------

    fn menus_begin_frame(&mut self) -> TileMapRenderFlags {
        let ui_begin_timer = PerfTimer::begin();
        let flags = self.session.menus_begin_frame(self.engine);
        self.stats.ui_begin_frame_time_ms = ui_begin_timer.end();
        flags
    }

    fn menus_end_frame(&mut self, visible_range: CellRange) {
        let ui_end_timer = PerfTimer::begin();
        self.session.menus_end_frame(self.engine, visible_range);
        // Over the menus, in every mode, always in the developer UI's theme (in the realm's accent).
        let ui_sys = self.engine.ui_system();
        let previous_theme = ui_sys.swap_ui_theme(menu::skin::dev_theme(ui_sys));
        self.log_viewer.draw(ui_sys);
        ui_sys.swap_ui_theme(previous_theme);
        self.stats.ui_end_frame_time_ms = ui_end_timer.end();
    }

    fn menus_on_scroll(&mut self, amount: Vec2) -> UiInputEvent {
        self.session.menus_on_scroll(self.engine, amount)
    }

    fn menus_on_key_input(&mut self, key: InputKey, action: InputAction, modifiers: InputModifiers) -> UiInputEvent {
        self.session.menus_on_key_input(self.engine, key, action, modifiers)
    }

    fn menus_on_mouse_button(
        &mut self,
        button: MouseButton,
        action: InputAction,
        modifiers: InputModifiers,
    ) -> UiInputEvent {
        self.session.menus_on_mouse_button(self.engine, button, action, modifiers)
    }
}

// Shows a toast and plays its sound. Toasts take the skin's look (its `toast` block: the caption
// panel and text colour), which skin::follow gives the engine whenever the skin changes.
fn show_toast(engine: &mut Engine, message: String, sound: UiSoundKey) {
    engine.ui_system().show_toast(message);
    ui::sound::play(engine.sound_system_mut(), sound);
}

// ----------------------------------------------
// GameLoop Global Singleton
// ----------------------------------------------

common::singleton_late_init! { GAME_LOOP_SINGLETON, GameLoop }
