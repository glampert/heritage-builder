use anim::*;
use common::{
    self,
    Color,
    coords::{Cell, CellRange, IsoPointF32, WorldToScreenTransform},
    hash,
};
use config::*;
use engine::{log, ui::UiSystem};
use navigation::*;
use patrol::*;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use task::*;

use super::{
    building::{Building, BuildingKind},
    sim::{
        SimCmdQueue,
        SimCmds,
        SimContext,
        SimContextMut,
        commands::{SpawnPromise, SpawnQueryResult, SpawnReadyResult},
        resources::{ResourceKind, StockItem},
    },
    world::{
        object::{GameObject, GenerationalIndex},
        stats::WorldStats,
    },
};
use crate::{
    debug::{
        DebugUiMode,
        game_object_debug::{GameObjectDebugOptions, debug_popup_msg, debug_popup_msg_color, game_object_debug_options},
    },
    pathfind::{NodeKind as PathNodeKind, Path},
    save_context::PostLoadContext,
    tile::{
        self,
        Tile,
        TileDepthSortOverride,
        TileKind,
        TileMap,
        TileMapLayerKind,
        TilePoolIndex,
        placement::{self, TilePlacementErr},
        sets::TileDef,
    },
    world::object::Spawner,
};

pub mod anim;
pub mod config;
pub mod harvester;
pub mod navigation;
pub mod patrol;
pub mod runner;
pub mod task;

mod inventory;
pub(crate) use inventory::UnitInventory;

// ----------------------------------------------
// UnitDebug
// ----------------------------------------------

game_object_debug_options! {
    UnitDebug,
}

// ----------------------------------------------
// Unit
// ----------------------------------------------

pub type UnitId = GenerationalIndex;

// Common Unit Behavior:
// - Spawn and despawn dynamically.
// - Moves across the tile map, so map cell can change.
// - Transports resources from A to B (has a start point and a destination).
// - Patrols an area around its building to provide a service to households.
// - Most units will only walk on paved roads. Some units may go off-road.
// - Has an inventory that can cary a single ResourceKind at a time, any amount.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Unit {
    id: UnitId,
    map_cell: Cell,
    tile_index: TilePoolIndex,
    config_key: UnitConfigKey,
    direction: UnitDirection,
    anim_sets: UnitAnimSets,
    inventory: UnitInventory,
    navigation: UnitNavigation,
    current_task_id: UnitTaskId, // invalid if no task.
    path_is_blocked: bool,
    // Its health, from its config's max_health when it spawns (docs/plans/defence.md, §3).
    health: u16,

    #[serde(skip)]
    config: Option<&'static UnitConfig>, // patched on post_load.

    #[serde(skip)]
    debug: UnitDebug,
}

impl GameObject for Unit {
    // ----------------------
    // GameObject Interface:
    // ----------------------

    #[inline]
    fn id(&self) -> UnitId {
        self.id
    }

    #[inline]
    fn update(&mut self, cmds: &mut SimCmds, context: &SimContext) {
        debug_assert!(self.config.is_some());
        // Under a raider's attack it stands where it is, its task waiting (docs/plans/defence.md, Q15).
        if context.defence().is_held(self.id) {
            return;
        }
        self.update_tasks(cmds, context);
    }

    #[inline]
    fn tally(&self, stats: &mut WorldStats) {
        if !self.is_spawned() {
            return;
        }

        if let Some(item) = self.inventory.peek() {
            stats.add_unit_resources(item.kind, item.count);

            // Tax Collector / TaxOffice patrol.
            if item.kind == ResourceKind::Gold && self.is(UnitConfigKey::TaxCollector) {
                stats.treasury.tax_collected += item.count;
            }
        }
    }

    fn post_load(&mut self, _context: &mut PostLoadContext) {
        debug_assert!(self.is_spawned());
        debug_assert!(self.tile_index.is_valid());

        self.config = Some(UnitConfigs::get().find_config_by_key(self.config_key));
    }

    fn draw_debug_ui(&mut self, cmds: &mut SimCmds, context: &SimContextMut, ui_sys: &UiSystem, mode: DebugUiMode) {
        // Debug-UI drawing lives in `crate::debug::unit`.
        self.draw_debug_ui_dispatch(cmds, context, ui_sys, mode);
    }

    fn draw_debug_popups(
        &mut self,
        context: &SimContext,
        ui_sys: &UiSystem,
        transform: WorldToScreenTransform,
        visible_range: CellRange,
    ) {
        debug_assert!(self.is_spawned());
        self.debug.draw_popup_messages(self.find_tile(context), ui_sys, transform, visible_range, context.delta_time_secs());
    }
}

impl Unit {
    // ----------------------
    // Spawning / Despawning:
    // ----------------------

    pub fn spawned(&mut self, tile: &mut Tile, config: &'static UnitConfig, id: UnitId) {
        debug_assert!(!self.is_spawned());
        debug_assert!(tile.is_valid());
        debug_assert!(id.is_valid());
        debug_assert!(config.key_hash() != hash::NULL_HASH);

        self.id = id;
        self.map_cell = tile.base_cell();
        self.tile_index = tile.index();
        self.config = Some(config);
        self.config_key = config.key();
        self.direction = UnitDirection::Idle;
        self.path_is_blocked = false;
        self.health = config.max_health;

        self.anim_sets.set_anim(tile, UnitAnimSets::IDLE);
        self.navigation.set_traversable_node_kinds(config.traversable_node_kinds);
        self.navigation.set_movement_speed(config.movement_speed);
        self.debug.set_show_popups(crate::debug::show_popup_messages());
    }

    pub fn despawned(&mut self, context: &SimContextMut) {
        debug_assert!(self.is_spawned());

        self.id = UnitId::default();
        self.map_cell = Cell::default();
        self.tile_index = TilePoolIndex::default();
        self.config = None;
        self.config_key = UnitConfigKey::default();
        self.direction = UnitDirection::default();
        self.health = 0;

        self.anim_sets.clear();
        self.inventory.clear();
        self.navigation.reset_path_and_goal(None, None);
        self.navigation.set_traversable_node_kinds(PathNodeKind::default());
        self.debug.clear_popups();

        context.task_manager_mut().free_task(self.current_task_id);
        self.current_task_id = UnitTaskId::default();
    }

    // ----------------------
    // Utilities:
    // ----------------------

    #[inline]
    pub fn name(&self) -> &str {
        debug_assert!(self.is_spawned());
        &self.config.unwrap().name
    }

    #[inline]
    pub fn cell(&self) -> Cell {
        debug_assert!(self.is_spawned());
        self.map_cell
    }

    #[inline]
    pub fn tile_index(&self) -> TilePoolIndex {
        debug_assert!(self.is_spawned());
        self.tile_index
    }

    // Accessors for the debug UI (see `crate::debug::unit`).
    #[inline]
    pub(crate) fn config(&self) -> &'static UnitConfig {
        self.config.expect("Unit config not set!")
    }

    #[inline]
    pub fn direction(&self) -> UnitDirection {
        self.direction
    }

    // Its health, 0 to its config's max_health (docs/plans/defence.md, §3).
    #[inline]
    pub fn health(&self) -> u16 {
        self.health
    }

    #[inline]
    pub fn max_health(&self) -> u16 {
        self.config().max_health
    }

    // Sets its health, at most its max_health (automation; the raids' strikes and arrows later).
    #[inline]
    pub fn set_health(&mut self, health: u16) {
        self.health = health.min(self.max_health());
    }

    #[inline]
    pub fn current_anim_name(&self) -> &'static str {
        self.anim_sets.current_anim_name()
    }

    // Its path and how far along it is (automation, tests, the inspector).
    // Where it stands, in continuous cells (its cell's centre at whole numbers), as it's drawn.
    #[inline]
    pub fn position(&self, context: &SimContext) -> common::coords::CellF32 {
        tile::unit_position(self.find_tile(context))
    }

    // Where it will stand `secs` from now if it keeps to its path (where it stands, if it's not
    // moving or is held where it is).
    pub fn position_after(&self, context: &SimContext, secs: common::time::Seconds) -> common::coords::CellF32 {
        if context.defence().is_held(self.id) {
            return self.position(context);
        }
        self.navigation.position_after(context.graph(), secs, self.config().flies).unwrap_or_else(|| self.position(context))
    }

    #[inline]
    pub fn navigation(&self) -> &UnitNavigation {
        &self.navigation
    }

    #[inline]
    pub(crate) fn navigation_mut(&mut self) -> &mut UnitNavigation {
        &mut self.navigation
    }

    #[inline]
    pub(crate) fn inventory_mut(&mut self) -> &mut UnitInventory {
        &mut self.inventory
    }

    #[inline]
    pub(crate) fn debug_mut(&mut self) -> &mut UnitDebug {
        &mut self.debug
    }

    // Moves its tile to `cell` and nothing else: where it's drawn and the way it faces stay, so a
    // flying unit stepping aside for a tile placed under it flies on as it was (make_way_for_tile).
    fn move_tile_aside(&mut self, tile_map: &mut TileMap, cell: Cell) -> bool {
        let iso_coords = tile_map.tile_at_index(self.tile_index, TileMapLayerKind::Objects).iso_coords_f32();
        if !tile_map.try_move_tile_with_stacking(self.tile_index, self.map_cell, cell, TileMapLayerKind::Objects) {
            return false;
        }
        tile_map.tile_at_index_mut(self.tile_index, TileMapLayerKind::Objects).set_iso_coords_f32(iso_coords);
        self.map_cell = cell;
        true
    }

    // Teleports to new tile cell and updates direction and animation.
    pub fn teleport(&mut self, tile_map: &mut TileMap, destination_cell: Cell) -> bool {
        debug_assert!(self.is_spawned());
        if self.map_cell == destination_cell {
            return true;
        }

        if tile_map.try_move_tile_with_stacking(self.tile_index, self.map_cell, destination_cell, TileMapLayerKind::Objects)
        {
            let tile = tile_map.tile_at_index_mut(self.tile_index, TileMapLayerKind::Objects);
            debug_assert!(tile.is(TileKind::Unit));

            let new_direction = direction_between(self.map_cell, destination_cell);
            self.update_direction_and_anim(tile, new_direction);

            debug_assert!(tile.base_cell() == destination_cell);
            self.map_cell = destination_cell;
            return true;
        }

        false
    }

    // Faces `toward` and plays its strike there (docs/plans/defence.md, §3), or stands if it has no
    // strike for that way. Its walk picks its own set up again once it moves.
    pub fn strike_toward(&mut self, context: &SimContextMut, toward: Cell) {
        let direction = if toward == self.map_cell { UnitDirection::SE } else { direction_between(self.map_cell, toward) };
        let tile = self.find_tile_mut(context);
        if !self.anim_sets.set_anim(tile, UnitAnimSets::strike_for_direction(direction)) {
            self.anim_sets.set_anim(tile, UnitAnimSets::IDLE);
        }
        self.direction = UnitDirection::Idle;
    }

    // Faces `toward` and plays its shot there from its first frame (an archer's, each arrow:
    // docs/plans/defence.md, §5), else its strike, else stands.
    pub fn shoot_toward(&mut self, context: &SimContextMut, toward: Cell) {
        let direction = if toward == self.map_cell { UnitDirection::SE } else { direction_between(self.map_cell, toward) };
        let tile = self.find_tile_mut(context);
        if self.anim_sets.set_anim(tile, UnitAnimSets::shoot_for_direction(direction))
            || self.anim_sets.set_anim(tile, UnitAnimSets::strike_for_direction(direction))
        {
            tile.restart_anim();
        } else {
            self.anim_sets.set_anim(tile, UnitAnimSets::IDLE);
        }
        self.direction = UnitDirection::Idle;
    }

    // Faces `toward` and works there, its work set looping (a specialist on a monument's site:
    // docs/plans/monuments.md, §4), or stands if it has none. Its walk picks its own set up again once
    // it moves.
    pub fn work_toward(&mut self, context: &SimContextMut, toward: Cell) {
        let direction = if toward == self.map_cell { UnitDirection::SE } else { direction_between(self.map_cell, toward) };
        let tile = self.find_tile_mut(context);
        if !self.anim_sets.set_anim(tile, UnitAnimSets::work_for_direction(direction)) {
            self.anim_sets.set_anim(tile, UnitAnimSets::IDLE);
        }
        self.direction = UnitDirection::Idle;
    }

    // Falls: its fall played once, lying on its last frame (or its idle, without one).
    pub fn fall_down(&mut self, context: &SimContextMut) {
        self.follow_path(None);
        let tile = self.find_tile_mut(context);
        if !self.anim_sets.set_anim(tile, UnitAnimSets::FALL) {
            self.anim_sets.set_anim(tile, UnitAnimSets::IDLE);
        }
        self.direction = UnitDirection::Idle;
    }

    pub fn set_animation(&mut self, context: &SimContextMut, new_anim_set_key: UnitAnimSetKey) {
        let tile = self.find_tile_mut(context);
        self.anim_sets.set_anim(tile, new_anim_set_key);
    }

    pub fn set_depth_sort_override(&mut self, context: &SimContextMut, depth_sort_override: TileDepthSortOverride) {
        let tile = self.find_tile_mut(context);
        tile.set_depth_sort_override(depth_sort_override);
    }

    #[inline]
    pub fn patrol_task_origin_building<'game>(&self, context: &'game SimContextMut) -> Option<&'game mut Building> {
        debug_assert!(self.is_spawned());
        if let Some(task) = self.current_task_as::<UnitTaskRandomizedPatrol>(context.task_manager()) {
            return context.find_building_mut(task.origin_building.kind, task.origin_building.id);
        }
        None
    }

    #[inline]
    pub fn patrol_task_building_kind(&self, context: &SimContext) -> Option<BuildingKind> {
        debug_assert!(self.is_spawned());
        if let Some(task) = self.current_task_as::<UnitTaskRandomizedPatrol>(context.task_manager()) {
            return Some(task.origin_building.kind);
        }
        None
    }

    #[inline]
    pub fn is(&self, config_key: UnitConfigKey) -> bool {
        debug_assert!(self.is_spawned());
        self.config_key == config_key
    }

    #[inline]
    pub fn is_settler(&self) -> bool {
        self.is(UnitConfigKey::Settler)
    }

    #[inline]
    pub fn settler_population(&self, context: &SimContext) -> u32 {
        debug_assert!(self.is_settler());
        let task = self
            .current_task_as::<UnitTaskSettler>(context.task_manager())
            .expect("Expected unit to be running a UnitTaskSettler!");
        task.population_to_add
    }

    #[inline]
    pub fn is_market_vendor(&self, context: &SimContext) -> bool {
        self.is(UnitConfigKey::Vendor)
            && self.patrol_task_building_kind(context).is_some_and(|kind| kind == BuildingKind::Market)
    }

    #[inline]
    pub fn is_tax_collector(&self, context: &SimContext) -> bool {
        self.is(UnitConfigKey::TaxCollector)
            && self.patrol_task_building_kind(context).is_some_and(|kind| kind == BuildingKind::TaxOffice)
    }

    // ----------------------
    // Path Navigation:
    // ----------------------

    #[inline]
    pub fn traversable_node_kinds(&self) -> PathNodeKind {
        debug_assert!(self.is_spawned());
        self.navigation.traversable_node_kinds()
    }

    #[inline]
    pub fn set_traversable_node_kinds(&mut self, traversable_node_kinds: PathNodeKind) {
        debug_assert!(self.is_spawned());
        self.navigation.set_traversable_node_kinds(traversable_node_kinds);
    }

    #[inline]
    pub fn follow_path(&mut self, path: Option<&Path>) {
        debug_assert!(self.is_spawned());
        self.navigation.reset_path_and_goal(path, None);
        self.path_is_blocked = false;
        if path.is_some() {
            debug_popup_msg!(self.debug, "New Path");
        }
    }

    #[inline]
    pub fn is_following_path(&self) -> bool {
        debug_assert!(self.is_spawned());
        self.navigation.is_following_path()
    }

    #[inline]
    pub fn path_is_blocked(&self) -> bool {
        self.path_is_blocked
    }

    #[inline]
    pub fn move_to_goal(&mut self, path: &Path, goal: UnitNavGoal) {
        debug_assert!(self.is_spawned());
        debug_assert_eq!(path.last().unwrap().cell, goal.destination_cell());

        self.navigation.reset_path_and_goal(Some(path), Some(goal));
        self.path_is_blocked = false;
        self.log_going_to(&goal);
    }

    #[inline]
    pub fn goal(&self) -> Option<&UnitNavGoal> {
        debug_assert!(self.is_spawned());
        self.navigation.goal()
    }

    #[inline]
    pub fn has_reached_goal(&self) -> bool {
        debug_assert!(self.is_spawned());
        self.navigation.goal().is_some_and(|goal| self.cell() == goal.destination_cell())
    }

    pub fn update_navigation(&mut self, context: &SimContextMut) {
        debug_assert!(self.is_spawned());

        // Under a raider's attack it stands where it is (docs/plans/defence.md, Q15).
        if context.defence().is_held(self.id) {
            self.idle(context);
            return;
        }

        // Path following and movement:
        match self.navigation.update(context.graph(), context.delta_time_secs(), self.config().flies) {
            UnitNavResult::Idle => {
                // Nothing.
            }
            UnitNavResult::Moving(from_cell, to_cell, progress, direction) => {
                let tile = self.find_tile_mut(context);

                let draw_size = tile.draw_size();
                let from_iso = tile::calc_unit_iso_coords(from_cell, draw_size);
                let to_iso = tile::calc_unit_iso_coords(to_cell, draw_size);

                let new_iso_coords = IsoPointF32(common::lerp(from_iso.0, to_iso.0, progress));
                tile.set_iso_coords_f32(new_iso_coords);

                self.update_direction_and_anim(tile, direction);
            }
            UnitNavResult::AdvancedCell(cell, direction) => {
                if !self.teleport(context.tile_map_mut(), cell) {
                    // This would normally happen if two units try to move to the
                    // same tile, so they will bump into each other for one frame.
                    // Not a critical failure, the unit can recover next update.
                    debug_popup_msg_color!(self.debug, Color::yellow(), "Bump!");
                }

                self.update_direction_and_anim(self.find_tile_mut(context), direction);
            }
            UnitNavResult::ReachedGoal(cell, _) => {
                self.teleport(context.tile_map_mut(), cell);

                if cell == self.cell() {
                    // Goal reached, clear current path.
                    // NOTE: Not using follow_path(None) here to preserve the nav goal for unit tasks.
                    self.navigation.reset_path_only();
                    debug_popup_msg_color!(self.debug, Color::green(), "Reached Goal!");
                } else {
                    // Path was blocked, retry task.
                    self.follow_path(None);
                    self.path_is_blocked = true;
                    debug_popup_msg_color!(self.debug, Color::red(), "Goal Blocked!");
                }

                self.idle(context);
            }
            UnitNavResult::PathBlocked => {
                // Failed to move to another tile, possibly because it has been
                // blocked since we've traced the path. Clear the navigation and stop.
                // If a task is running it should now re-route the path and retry.
                self.follow_path(None);
                self.idle(context);
                self.path_is_blocked = true;
                debug_popup_msg_color!(self.debug, Color::red(), "Path Blocked!");
            }
        }
    }

    // ----------------------
    // Unit Behavior / Tasks:
    // ----------------------

    #[inline]
    fn update_tasks(&mut self, cmds: &mut SimCmds, context: &SimContext) {
        debug_assert!(self.is_spawned());
        let task_manager = context.task_manager_mut();
        task_manager.run_unit_tasks(self, cmds, context);
    }

    #[inline]
    pub fn is_running_task<Task>(&self, task_manager: &UnitTaskManager) -> bool
    where
        Task: UnitTask + 'static,
    {
        debug_assert!(self.is_spawned());
        task_manager.is_task::<Task>(self.current_task_id)
    }

    #[inline]
    pub fn current_task_as<'task, Task>(&self, task_manager: &'task UnitTaskManager) -> Option<&'task Task>
    where
        Task: UnitTask + 'static,
    {
        debug_assert!(self.is_spawned());
        task_manager.try_get_task::<Task>(self.current_task_id)
    }

    #[inline]
    pub fn current_task_as_mut<'task, Task>(&mut self, task_manager: &'task mut UnitTaskManager) -> Option<&'task mut Task>
    where
        Task: UnitTask + 'static,
    {
        debug_assert!(self.is_spawned());
        task_manager.try_get_task_mut::<Task>(self.current_task_id)
    }

    #[inline]
    pub fn current_task(&self) -> Option<UnitTaskId> {
        debug_assert!(self.is_spawned());
        if self.current_task_id.is_valid() { Some(self.current_task_id) } else { None }
    }

    #[inline]
    pub fn assign_task(&mut self, task_manager: &mut UnitTaskManager, task_id: Option<UnitTaskId>) {
        debug_assert!(self.is_spawned());
        task_manager.free_task(self.current_task_id);
        self.current_task_id = task_id.unwrap_or_default();
    }

    // Deferred spawn, pushes a command into the sim command queue.
    // Returns a promise that must be polled for completion.
    // Can be called while the world is locked for update.
    pub fn try_spawn_with_task_deferred_promise<Task, F>(
        cmds: &mut SimCmds,
        context: &SimContext,
        unit_origin: Cell,
        unit_config: UnitConfigKey,
        task: Task,
        on_spawned: F,
    ) -> SpawnPromise<Unit>
    where
        Task: UnitTask,
        UnitTaskArchetype: From<Task>,
        F: Fn(&SimContextMut, Result<&mut Unit, TilePlacementErr>) + 'static,
    {
        debug_assert!(unit_origin.is_valid());
        let task_id = context.task_manager_mut().new_task(task);

        cmds.spawn_unit_with_config_promise(unit_origin, unit_config, move |context, result| {
            let unit = match result {
                Ok(unit) => unit,
                error @ Err(_) => {
                    context.task_manager_mut().free_task(task_id.unwrap());
                    // SpawnPromise also contains a copy of the error.
                    on_spawned(context, error);
                    return;
                }
            };

            // This will start the task chain and might take some time to complete.
            unit.assign_task(context.task_manager_mut(), task_id);
            on_spawned(context, Ok(unit));
        })
    }

    // Deferred spawn, pushes a command into the sim command queue.
    // Receives a callback to be invoked when the command is executed.
    // Can be called while the world is locked for update.
    pub fn try_spawn_with_task_deferred_cb<Task, F>(
        cmds: &mut SimCmds,
        context: &SimContext,
        unit_origin: Cell,
        unit_config: UnitConfigKey,
        task: Task,
        on_spawned: F,
    ) where
        Task: UnitTask,
        UnitTaskArchetype: From<Task>,
        F: Fn(&SimContextMut, Result<&mut Unit, TilePlacementErr>) + 'static,
    {
        debug_assert!(unit_origin.is_valid());
        let task_id = context.task_manager_mut().new_task(task);

        cmds.spawn_unit_with_config_cb(unit_origin, unit_config, move |context, result| {
            let unit = match result {
                Ok(unit) => unit,
                error @ Err(_) => {
                    context.task_manager_mut().free_task(task_id.unwrap());
                    on_spawned(context, error);
                    return;
                }
            };

            // This will start the task chain and might take some time to complete.
            unit.assign_task(context.task_manager_mut(), task_id);
            on_spawned(context, Ok(unit));
        });
    }

    // ----------------------
    // Inventory / Resources:
    // ----------------------

    #[inline]
    pub fn peek_inventory(&self) -> Option<StockItem> {
        debug_assert!(self.is_spawned());
        self.inventory.peek()
    }

    #[inline]
    pub fn inventory_is_empty(&self) -> bool {
        debug_assert!(self.is_spawned());
        self.inventory.is_empty()
    }

    pub fn clear_inventory(&mut self) {
        debug_assert!(self.is_spawned());
        self.inventory.clear();
    }

    // Returns number of resources it was able to accommodate.
    // Unit inventories can always accommodate all resources received.
    pub fn receive_resources(&mut self, kind: ResourceKind, count: u32) -> u32 {
        debug_assert!(self.is_spawned());
        debug_assert!(kind.is_single_resource());

        let received_count = self.inventory.receive_resources(kind, count);
        self.debug.log_resources_gained(kind, received_count);
        received_count
    }

    // Tries to relinquish up to `count` resources. Returns the number of
    // resources it was able to relinquish, which can be less or equal to `count`.
    pub fn remove_resources(&mut self, kind: ResourceKind, count: u32) -> u32 {
        debug_assert!(self.is_spawned());
        debug_assert!(kind.is_single_resource());

        let removed_count = self.inventory.remove_resources(kind, count);
        self.debug.log_resources_lost(kind, removed_count);
        removed_count
    }

    // ----------------------
    // Callbacks:
    // ----------------------

    pub fn register_callbacks() {
        Self::register_debug_callbacks();
        Patrol::register_callbacks();
    }

    // ----------------------
    // Internal helpers:
    // ----------------------

    #[inline]
    pub(crate) fn find_tile<'game>(&self, context: &'game SimContext) -> &'game Tile {
        let tile = context.tile_at_index(self.tile_index, TileMapLayerKind::Objects);
        debug_assert!(tile.is(TileKind::Unit));
        tile
    }

    #[inline]
    fn find_tile_mut<'game>(&self, context: &'game SimContextMut) -> &'game mut Tile {
        let tile = context.tile_at_index_mut(self.tile_index, TileMapLayerKind::Objects);
        debug_assert!(tile.is(TileKind::Unit));
        tile
    }

    pub(crate) fn idle(&mut self, context: &SimContextMut) {
        if self.direction != UnitDirection::Idle {
            let tile = self.find_tile_mut(context);
            // A diagonal direction without its own idle stands as its walk was drawn (axis_fallback),
            // and a unit with no directional idle takes the generic one.
            let drawn_as = self.anim_sets.current_direction();
            let anim_sets = &mut self.anim_sets;
            let idle_anim_set_key = navigation::idle_anim_set(self.direction, drawn_as, |key| anim_sets.has_anim(tile, key));
            self.anim_sets.set_anim(tile, idle_anim_set_key);

            self.direction = UnitDirection::Idle;
        }
    }

    fn update_direction_and_anim(&mut self, tile: &mut Tile, new_direction: UnitDirection) {
        if self.direction != new_direction {
            // A diagonal direction the unit has no art for is drawn as the axis direction beside it.
            let anim_sets = &mut self.anim_sets;
            let (new_anim_set_key, _) =
                navigation::walk_anim_set(new_direction, self.direction, |key| anim_sets.has_anim(tile, key));
            self.anim_sets.set_anim(tile, new_anim_set_key);
            self.direction = new_direction;
        }
    }

    fn log_going_to(&mut self, goal: &UnitNavGoal) {
        debug_popup_msg!(self.debug, "Goto: {} -> {}", goal.origin_debug_name(), goal.destination_debug_name());
    }
}

// ----------------------------------------------
// Flying units and placement
// ----------------------------------------------

// How much further than a footprint's size make_way_for_tile looks for a cell to move a flying unit to.
const MAKE_WAY_REACH: i32 = 4;

// Flying units (the bird: placement::is_flyer) fly over whatever stands below them, so they don't keep
// `tile_def` from being placed at `target_cell`: each whose tile is in its footprint moves it to the
// nearest cell outside it that takes a unit, flying on as it was (drawn along its flight, as over a
// building), or leaves the map if none is near. Only once nothing else is in the way and the ground
// takes the tile, so a placement that fails anyway leaves them be. Walkers aren't moved: they keep
// a tile from being placed. The Spawner calls it before it places an object.
pub fn make_way_for_tile(context: &SimContextMut, target_cell: Cell, tile_def: &'static TileDef) {
    if tile_def.is(TileKind::Unit) || tile_def.layer_kind() != TileMapLayerKind::Objects {
        return;
    }

    let tile_map = context.tile_map();
    let layers = tile_map.layers();
    let objects = layers.get(TileMapLayerKind::Objects);
    let footprint = tile_def.cell_range(target_cell);
    let mut flyers: SmallVec<[UnitId; 4]> = SmallVec::new();

    for cell in &footprint {
        let Some(head) = objects.try_tile(cell) else {
            continue;
        };
        if placement::occupant(objects, cell).is_some() {
            return; // Something else is in the way.
        }
        let mut gather = |tile: &Tile| {
            if let Some(unit) = context.world().find_unit_for_tile(tile) {
                flyers.push(unit.id());
            }
        };
        gather(head);
        tile_map.visit_next_tiles(head, gather);
    }

    if flyers.is_empty()
        || placement::internal::is_placement_on_terrain_valid(layers, target_cell, tile_def).is_err()
        || placement::internal::is_placement_on_heights_valid(layers, tile_map.elevation(), target_cell, tile_def).is_err()
    {
        return;
    }

    for id in flyers {
        let Some(unit) = context.find_unit_mut(id) else {
            continue;
        };
        match cell_aside(context.tile_map(), footprint, unit.cell()) {
            Some(cell) if unit.move_tile_aside(context.tile_map_mut(), cell) => {}
            _ => Spawner::new(context).despawn_unit(unit),
        }
    }
}

// The cell nearest `from` outside `footprint`, on the playable area, that a unit's tile can move to
// (empty, or with units only), looked for ring by ring around `from` in a fixed order.
fn cell_aside(tile_map: &TileMap, footprint: CellRange, from: Cell) -> Option<Cell> {
    const ALLOW_STACKING: bool = true;
    let reach = footprint.width().max(footprint.height()) + MAKE_WAY_REACH;
    for radius in 1..=reach {
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                if dx.abs().max(dy.abs()) != radius {
                    continue;
                }
                let cell = Cell::new(from.x + dx, from.y + dy);
                if !footprint.contains(cell)
                    && tile_map.is_cell_within_playable_area(cell)
                    && tile_map.can_move_tile(from, cell, TileMapLayerKind::Objects, ALLOW_STACKING)
                {
                    return Some(cell);
                }
            }
        }
    }
    None
}

// ----------------------------------------------
// UnitSpawnState
// ----------------------------------------------

#[derive(Clone, Debug, Default)]
pub enum UnitSpawnState {
    #[default]
    Unset, // Invalid UnitId
    Failed,                      // Invalid UnitId
    Pending(SpawnPromise<Unit>), // Invalid UnitId
    Spawned(UnitId),             // Valid UnitId
}

// ----------------------------------------------
// UnitTaskHelper
// ----------------------------------------------

pub trait UnitTaskHelper: Sized {
    fn reset(&mut self);

    fn get_pending_promise(&mut self) -> Option<SpawnPromise<Unit>>;
    fn set_spawn_state(&mut self, state: UnitSpawnState);

    fn spawn_state(&self) -> &UnitSpawnState;
    fn unit_id(&self) -> UnitId;

    #[inline]
    fn failed_to_spawn(&self) -> bool {
        matches!(self.spawn_state(), UnitSpawnState::Failed)
    }

    #[inline]
    fn is_pending_spawn(&self) -> bool {
        matches!(self.spawn_state(), UnitSpawnState::Pending(_))
    }

    #[inline]
    fn is_spawned(&self) -> bool {
        matches!(self.spawn_state(), UnitSpawnState::Spawned(_))
    }

    #[inline]
    fn is_spawned_or_pending_spawn(&self) -> bool {
        matches!(self.spawn_state(), UnitSpawnState::Spawned(_) | UnitSpawnState::Pending(_))
    }

    #[inline]
    fn try_unit<'game>(&self, context: &'game SimContext) -> Option<&'game Unit> {
        context.find_unit(self.unit_id())
    }

    #[inline]
    fn try_unit_mut<'game>(&mut self, context: &'game SimContextMut) -> Option<&'game mut Unit> {
        context.find_unit_mut(self.unit_id())
    }

    #[inline]
    fn unit<'game>(&self, context: &'game SimContext) -> &'game Unit {
        self.try_unit(context).unwrap()
    }

    #[inline]
    fn unit_mut<'game>(&mut self, context: &'game SimContextMut) -> &'game mut Unit {
        self.try_unit_mut(context).unwrap()
    }

    #[inline]
    fn is_running_task<Task>(&self, context: &SimContext) -> bool
    where
        Task: UnitTask + 'static,
    {
        self.try_unit(context).is_some_and(|unit| unit.is_running_task::<Task>(context.task_manager()))
    }

    #[inline]
    fn try_spawn_with_task<Task>(
        &mut self,
        spawner_name: &'static str,
        cmds: &mut SimCmds,
        context: &SimContext,
        unit_origin: Cell,
        unit_config: UnitConfigKey,
        task: Task,
    ) where
        Task: UnitTask,
        UnitTaskArchetype: From<Task>,
    {
        debug_assert!(!self.is_spawned_or_pending_spawn(), "Unit already spawned! reset() first.");

        let promise = Unit::try_spawn_with_task_deferred_promise(
            cmds,
            context,
            unit_origin,
            unit_config,
            task,
            move |_context, result| {
                if let Err(err) = result {
                    log::error!(log::channel!("unit"), "{}: {}", spawner_name, err.message);
                }
            },
        );

        self.set_spawn_state(UnitSpawnState::Pending(promise));
    }

    #[inline]
    fn update(&mut self, cmds: &mut SimCmds) {
        if let Some(promise) = self.get_pending_promise() {
            debug_assert!(self.is_pending_spawn());

            match cmds.query_promise(promise) {
                SpawnQueryResult::InvalidPromise | SpawnQueryResult::Failed(_) => {
                    self.set_spawn_state(UnitSpawnState::Failed);
                }
                SpawnQueryResult::Pending(promise) => {
                    self.set_spawn_state(UnitSpawnState::Pending(promise));
                }
                SpawnQueryResult::Ready(result) => {
                    if let SpawnReadyResult::GameObject(id) = result {
                        self.set_spawn_state(UnitSpawnState::Spawned(id));
                    } else {
                        panic!("Unit: Expected SpawnReadyResult::GameObject id!");
                    }
                }
            }
        } else {
            debug_assert!(matches!(
                self.spawn_state(),
                UnitSpawnState::Spawned(_) | UnitSpawnState::Failed | UnitSpawnState::Unset
            ));
        }
    }

    #[inline]
    fn pre_save(&mut self, cmds: &mut SimCmds) {
        // Resolve spawn promise before saving, in case it is still pending.
        self.update(cmds);
    }

    #[inline]
    fn post_save(&mut self) {
        // Check post save invariants.
        debug_assert!(matches!(
            self.spawn_state(),
            UnitSpawnState::Spawned(_) | UnitSpawnState::Failed | UnitSpawnState::Unset
        ));
        debug_assert!(self.get_pending_promise().is_none());
    }

    #[inline]
    fn post_load(&mut self) {
        // Check post load invariants.
        debug_assert!(matches!(
            self.spawn_state(),
            UnitSpawnState::Spawned(_) | UnitSpawnState::Failed | UnitSpawnState::Unset
        ));
        debug_assert!(self.get_pending_promise().is_none());
    }

    #[inline]
    fn discard_spawn_promise(&mut self, cmds: &mut SimCmds) {
        if let Some(promise) = self.get_pending_promise() {
            self.set_spawn_state(UnitSpawnState::Unset);
            cmds.discard_promise(promise);
        }
    }
}

// ----------------------------------------------
// SpawnedUnitWithTask
// ----------------------------------------------

#[derive(Clone, Default)]
pub struct SpawnedUnitWithTask {
    spawn_state: UnitSpawnState,
}

impl UnitTaskHelper for SpawnedUnitWithTask {
    #[inline]
    fn reset(&mut self) {
        self.spawn_state = UnitSpawnState::default();
    }

    #[inline]
    fn get_pending_promise(&mut self) -> Option<SpawnPromise<Unit>> {
        if let UnitSpawnState::Pending(promise) = &mut self.spawn_state { Some(std::mem::take(promise)) } else { None }
    }

    #[inline]
    fn set_spawn_state(&mut self, state: UnitSpawnState) {
        self.spawn_state = state;
    }

    #[inline]
    fn spawn_state(&self) -> &UnitSpawnState {
        &self.spawn_state
    }

    #[inline]
    fn unit_id(&self) -> UnitId {
        if let UnitSpawnState::Spawned(unit_id) = self.spawn_state { unit_id } else { UnitId::invalid() }
    }
}

#[cfg(debug_assertions)]
impl Drop for SpawnedUnitWithTask {
    fn drop(&mut self) {
        debug_assert!(!self.is_pending_spawn(), "SpawnedUnitWithTask dropped while holding a pending SpawnPromise!",);
    }
}

// `SpawnedUnitWithTask` persists only its unit id; the spawn promise and
// transient spawn states are not saved.
#[derive(Serialize, Deserialize)]
struct SpawnedUnitWithTaskSerializedData {
    unit_id: UnitId,
}

impl Serialize for SpawnedUnitWithTask {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        // Ensure spawn promise is resolved by now.
        debug_assert!(!self.is_pending_spawn(), "SpawnedUnitWithTask should have completed spawning before serialization!",);

        // Serialize unit id only.
        let unit_id = self.unit_id();
        SpawnedUnitWithTaskSerializedData { unit_id }.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SpawnedUnitWithTask {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let ser_data = SpawnedUnitWithTaskSerializedData::deserialize(deserializer)?;

        let spawn_state = {
            if ser_data.unit_id.is_valid() {
                UnitSpawnState::Spawned(ser_data.unit_id)
            } else {
                // Assume unset if the unit id was invalid. Could also mean Failed,
                // both states are effectively equivalent, so we choose the most likely one.
                UnitSpawnState::Unset
            }
        };

        Ok(Self { spawn_state })
    }
}
