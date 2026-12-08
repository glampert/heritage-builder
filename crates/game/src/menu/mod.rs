#![allow(clippy::too_many_arguments)]

use std::any::Any;

use common::{
    self,
    Vec2,
    coords::{Cell, CellRange},
    hash::SmallSet,
};
use engine::{
    app::input::{InputAction, InputKey, InputModifiers, MouseButton},
    log,
    ui::{
        UiInputEvent,
        UiString,
        UiStyleSource,
        widgets::{UiTextButton, UiTooltipText, UiWidgetContext},
    },
};
use strum::EnumProperty;

use crate::{
    building::construction::ConstructionMode,
    cheats,
    defence,
    farms,
    floods,
    save_context::{Load, Save},
    sim::SimContextMut,
    tile::{
        Tile,
        TileFlags,
        TileKind,
        TileMapLayerKind,
        bridge::{self, BridgeRefusal},
        elevation::{self, HeightTool},
        placement::{self, TilePlacementErrReason, TilePlacementOp},
        rendering::TileMapRenderFlags,
        road::{self, RoadKind, RoadSegment},
        rubble,
        sets::{PresetTiles, TileDef, TileDefHandle, TileSets},
        wall,
        water,
    },
    trade,
    ui_context::GameUiContext,
    undo_redo::{self, EditAction, EditedLayer, ElevationEdit},
    world::object::{Spawner, SpawnerResult},
};

pub(crate) mod dialog;
pub mod gallery;
pub mod home;
pub mod in_game;
pub mod refusals;
pub mod skin;
mod skin_hud;
pub mod stele;

use skin::ButtonRole;

// ----------------------------------------------
// Helper types
// ----------------------------------------------

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum GameMenusMode {
    DevEditor,
    InGame,
    Home,
}

#[derive(Copy, Clone)]
pub enum GameMenusInputArgs {
    Key { key: InputKey, action: InputAction, modifiers: InputModifiers },
    Mouse { button: MouseButton, action: InputAction, modifiers: InputModifiers },
    Scroll { amount: Vec2 },
}

// ----------------------------------------------
// Internal helper functions
// ----------------------------------------------

fn selection_handle_mouse_button(context: &mut GameUiContext, button: MouseButton, action: InputAction) -> bool {
    if button != MouseButton::Left {
        return false;
    }

    context
        .tile_selection
        .on_mouse_button(button, action, context.tile_map, context.cursor_screen_pos, context.camera.transform())
        .is_handled()
}

fn update_selection(context: &mut GameUiContext, placement_op: TilePlacementOp) {
    context.tile_map.update_selection(
        context.tile_selection,
        context.cursor_screen_pos,
        context.camera.transform(),
        placement_op,
    );
}

fn range_selection_cells(context: &GameUiContext) -> Option<(Cell, Cell)> {
    context.tile_selection.range_selection_cells(context.tile_map, context.cursor_screen_pos, context.camera.transform())
}

// The cells of a monument's site, those on the map.
fn site_cells(site: crate::campaign::config::MonumentSiteDef) -> impl Iterator<Item = Cell> {
    (site.from[1]..=site.to[1]).flat_map(move |y| (site.from[0]..=site.to[0]).map(move |x| Cell::new(x, y)))
}

fn clear_selection(context: &mut GameUiContext) {
    context.tile_map.clear_selection(context.tile_selection);
}

// While an area is dragged for fields, marks the cells beyond every farmstead's reach, and those
// under the flood, invalid: the selection checks the terrain and the objects, not the farmsteads.
fn mark_area_out_of_reach(context: &mut GameUiContext, tile_def: &'static TileDef) {
    if !context.tile_selection.is_selecting_area() {
        return;
    }
    let cells: Vec<Cell> = context.tile_selection.cells().iter().copied().collect();
    for cell in cells {
        if farms::farmstead_for_field(context.world, context.tile_map, tile_def, cell).is_none()
            || context.sim.floods().is_flooded(cell)
        {
            context.tile_map.set_tile_flags(cell, TileKind::Terrain, TileFlags::Highlighted, false);
            context.tile_map.set_tile_flags(cell, TileKind::Terrain, TileFlags::Invalidated, true);
        }
    }
}

// What a flooded cell refuses: every object (buildings, fields, props), roads and canals. Plain land
// and water (the developer editor's terrain) can still be painted.
fn placement_refused_under_water(tile_def: &TileDef) -> bool {
    !tile_def.is(TileKind::Terrain) || tile_def.is_road() || water::is_canal_def(tile_def)
}

// Whether placing or clearing a tile may change what water reaches (crate::farms::irrigation):
// terrain (water, a canal, a dyke), a field or a sluice gate.
fn changes_irrigation(tile_def: &TileDef) -> bool {
    tile_def.is(TileKind::Terrain) || farms::is_field_def(tile_def) || tile_def.requires_dyke
}

// Tells the player why a placement failed (menu::refusals) in a toast. The same reason again while
// its toast shows (a click held down, or tried again) keeps that one up rather than stacking more.
fn show_refusal(context: &GameUiContext, text: Option<String>) {
    if let Some(text) = text {
        context.ui_sys.show_toast_once(text);
    }
}

fn can_afford_cost(context: &GameUiContext, cost: u32) -> bool {
    context.sim.finance().can_afford(cost)
}

// ----------------------------------------------
// GameMenusSystem
// ----------------------------------------------

pub trait GameMenusSystem: Any + Save + Load {
    fn as_any(&self) -> &dyn Any;
    fn mode(&self) -> GameMenusMode;

    fn tile_placement(&mut self) -> Option<&mut TilePlacement>;
    fn tile_palette(&mut self) -> Option<&mut dyn TilePalette>;
    fn tile_inspector(&mut self) -> Option<&mut dyn TileInspector>;

    #[inline]
    fn placement(&mut self) -> &mut TilePlacement {
        self.tile_placement().unwrap()
    }

    #[inline]
    fn palette(&mut self) -> &mut dyn TilePalette {
        self.tile_palette().unwrap()
    }

    fn selected_render_flags(&self) -> TileMapRenderFlags {
        TileMapRenderFlags::DrawTerrainAndObjects
    }

    // Whether something covers the HUD and the city, so they take no pointer input that skips
    // the UI's own hit tests: the minimap's click and hover tooltip, the camera's edge scrolling.
    fn covers_hud(&self) -> bool {
        false
    }

    // Whether something covers the whole window (a full-screen dialog), so the city under it isn't
    // drawn.
    fn covers_window(&self) -> bool {
        false
    }

    // Called before begin_frame every frame: the retail menus follow the UI realm's skin here,
    // rebuilding what it changed (skin::follow, dialog::sync).
    fn sync_skin(&mut self, _context: &mut GameUiContext) {}

    fn begin_frame(&mut self, context: &mut GameUiContext) {
        // Bail if we're hovering over a UI menu...
        if context.ui_sys.is_handling_mouse_input() {
            return;
        }

        // Tile hovering and selection:
        let selection = self.palette().current_selection();
        let placement_op = self.placement().placement_operation(selection, context);

        update_selection(context, placement_op);

        // A monument's site, while the monument is picked (crate::monuments).
        let site = selection.as_tile_def().and_then(|tile_def| crate::monuments::site_for_tile(context.sim, tile_def));
        self.placement().show_monument_site(context, site);

        // A tile laid over an area (a farmstead's fields): drag a rectangle, placed on release.
        let area_tile = selection.as_tile_def().filter(|tile_def| farms::is_field_def(tile_def));
        if let Some(tile_def) = area_tile {
            mark_area_out_of_reach(context, tile_def);
        }

        // Incrementally build road segment (drag and draw segment):
        let is_road_tile_selected = self.palette().is_road_tile_selected();
        if is_road_tile_selected && let Some((start, end)) = range_selection_cells(context) {
            let road_kind = self.palette().selected_road_kind();
            self.placement().update_road_segment(road_kind, start, end, context);
        }

        // Place a regular (non-road) tile or clear a tile:
        if !is_road_tile_selected && area_tile.is_none() && self.palette().wants_to_place_or_clear_tile() {
            enum PlacementResult {
                ClearedTile,
                PlacedTile,
                PlacedBuildingOrUnit,
                Failed { placement_attempt_tile_def: Option<&'static TileDef>, reason: Option<TilePlacementErrReason> },
            }

            let construction_mode = self.placement().construction_mode();
            let result = match TilePlacement::try_place_or_clear_tile(selection, construction_mode, context) {
                PlaceOrClearResult::ClearedTile(_tile_def) => PlacementResult::ClearedTile,
                PlaceOrClearResult::Elevated => PlacementResult::PlacedTile,
                PlaceOrClearResult::PlacedTile(tile_def) => {
                    if tile_def.is(TileKind::Building | TileKind::Unit) {
                        PlacementResult::PlacedBuildingOrUnit
                    } else {
                        PlacementResult::PlacedTile
                    }
                }
                PlaceOrClearResult::Failed { placement_attempt_tile_def, reason, .. } => {
                    PlacementResult::Failed { placement_attempt_tile_def, reason }
                }
            };

            // Exit tile placement mode if we've placed a building|unit. Keep current selection otherwise.
            match result {
                PlacementResult::Failed { placement_attempt_tile_def, reason } => {
                    let mut fail_placement = true;

                    // If attempting to place vacant lot over existing vacant lot, ignore.
                    if let Some(tile_to_place) = placement_attempt_tile_def
                        && let Some(obstruction) = reason.and_then(TilePlacementErrReason::obstruction)
                        && tile_to_place.is_vacant_lot()
                        && obstruction.is_vacant_lot()
                    {
                        fail_placement = false;
                    }

                    if fail_placement {
                        // Why, in a toast.
                        if let Some(tile_def) = placement_attempt_tile_def
                            && let Some(reason) = reason
                        {
                            let text = refusals::placement(&context.new_sim_context(), reason, tile_def);
                            show_refusal(context, text);
                        }
                        self.palette().on_tile_placement_failed(context);
                    }
                }
                PlacementResult::ClearedTile => {
                    self.palette().on_tile_cleared(context);
                }
                PlacementResult::PlacedTile => {
                    self.palette().on_tile_placed(context);
                }
                PlacementResult::PlacedBuildingOrUnit => {
                    self.palette().on_tile_placed(context);
                    self.palette().clear_current_selection(context);
                }
            }
        }
    }

    fn end_frame(&mut self, _context: &mut GameUiContext, _visible_range: CellRange) {
        // Nothing here. Should implement the menu rendering logic.
    }

    fn handle_input(&mut self, context: &mut GameUiContext, args: GameMenusInputArgs) -> UiInputEvent {
        if self.handle_custom_input(context, args).is_handled() {
            return UiInputEvent::Handled;
        }

        match args {
            GameMenusInputArgs::Key { key, action, modifiers } => {
                if action == InputAction::Press {
                    // [ESCAPE]: Clear current selection / close tile inspector.
                    if key == InputKey::Escape {
                        self.palette().on_tile_placement_canceled(context);
                        clear_selection(context);
                        if let Some(tile_inspector) = self.tile_inspector() {
                            tile_inspector.on_escape(context);
                        }
                        return UiInputEvent::Handled;
                    }

                    let shift = modifiers.intersects(InputModifiers::Shift);
                    let ctrl_or_cmd = modifiers.intersects(InputModifiers::Control | InputModifiers::Super);

                    // [SHIFT]+[CTRL]+[Z] / [SHIFT]+[CMD]+[Z] (MacOS): Redo last action.
                    if key == InputKey::Z && ctrl_or_cmd && shift {
                        undo_redo::redo(&context.new_sim_context());
                        return UiInputEvent::Handled;
                    }

                    // [CTRL]+[Z] / [CMD]+[Z] (MacOs): Undo last action.
                    if key == InputKey::Z && ctrl_or_cmd {
                        undo_redo::undo(&context.new_sim_context());
                        return UiInputEvent::Handled;
                    }
                }
            }
            GameMenusInputArgs::Mouse { button, action, .. } => {
                let is_road_tile_selected = self.palette().is_road_tile_selected();
                let is_clear_selected = self.palette().current_selection().is_clear();
                let area_tile =
                    self.palette().current_selection().as_tile_def().filter(|tile_def| farms::is_field_def(tile_def));

                if !is_road_tile_selected && !is_clear_selected && area_tile.is_none() && self.palette().has_selection() {
                    let input_event = self.palette().on_mouse_button(button, action);
                    if input_event.not_handled() {
                        // Mouse button click other than [LEFT_BTN], clear selection state.
                        self.palette().on_tile_placement_canceled(context);
                        clear_selection(context);
                    }
                    return input_event;
                }

                if selection_handle_mouse_button(context, button, action) {
                    // Handle road placement (drag and draw segment).
                    if is_road_tile_selected {
                        // Place road segment if valid & we can afford it.
                        let result = self.placement().try_place_road_segment(context);
                        match result {
                            PlaceRoadSegmentResult::Placed => self.palette().on_road_segment_placed(context),
                            PlaceRoadSegmentResult::Failed => self.palette().on_tile_placement_failed(context),
                            PlaceRoadSegmentResult::Empty => {}
                        }
                    } else if let Some(tile_def) = area_tile {
                        // Lay the area's tiles on release: every cell that can take one.
                        if action == InputAction::Release && !context.tile_selection.cells().is_empty() {
                            let cells: Vec<Cell> = context.tile_selection.cells().iter().copied().collect();
                            clear_selection(context);
                            let placed = TilePlacement::place_area(&context.new_sim_context(), &cells, tile_def, true);
                            if placed.placed.is_empty() {
                                // Why the first cell refused it, in a toast.
                                if let Some(reason) = placed.first_refusal {
                                    let text = refusals::placement(&context.new_sim_context(), reason, tile_def);
                                    show_refusal(context, text);
                                }
                                self.palette().on_tile_placement_failed(context);
                            } else {
                                self.palette().on_tile_placed(context);
                            }
                        }
                    } else if is_clear_selected && !context.tile_selection.cells().is_empty() {
                        // Clear batch of selected tiles:
                        //
                        // Ensure each cell is unique with a hash set.
                        let mut clearable_cells: SmallSet<64, Cell> = SmallSet::new();
                        let mut layers = EditedLayer::empty();

                        for &cell in context.tile_selection.cells() {
                            if let Some(tile) = context.tile_map.try_tile_from_layer(cell, TileMapLayerKind::Objects) {
                                if TilePlacement::can_clear(tile) {
                                    clearable_cells.insert(cell);
                                    layers |= EditedLayer::Objects;
                                }
                            } else if let Some(tile) = context.tile_map.try_tile_from_layer(cell, TileMapLayerKind::Terrain)
                                && TilePlacement::can_clear(tile)
                            {
                                clearable_cells.insert(cell);
                                layers |= EditedLayer::Terrain;
                            }
                        }

                        if !clearable_cells.is_empty() {
                            undo_redo::record(
                                EditAction::ClearingTiles,
                                clearable_cells.iter(),
                                layers,
                                context.tile_map,
                                context.world,
                            );

                            let mut cleared_any = false;
                            {
                                let sim_context = context.new_sim_context();

                                for (&cell, _) in clearable_cells.iter() {
                                    if layers.intersects(EditedLayer::Objects)
                                        && let Some(tile) = sim_context.try_tile_from_layer(cell, TileMapLayerKind::Objects)
                                    {
                                        cleared_any |= TilePlacement::clear(&sim_context, tile, false, false).is_ok();
                                    }

                                    if layers.intersects(EditedLayer::Terrain)
                                        && let Some(tile) = sim_context.try_tile_from_layer(cell, TileMapLayerKind::Terrain)
                                    {
                                        cleared_any |= TilePlacement::clear(&sim_context, tile, false, false).is_ok();
                                    }
                                }
                            }

                            if cleared_any {
                                self.palette().on_tile_cleared(context);
                            }

                            clear_selection(context);
                        }
                    }
                } else {
                    // Mouse button click other than [LEFT_BTN], clear selection state.
                    self.palette().on_tile_placement_canceled(context);
                    clear_selection(context);
                }

                // Left click on a tile can open the TileInspector:
                if action == InputAction::Press && button == MouseButton::Left {
                    // Open inspector only if we're not in road, area placement or clear mode.
                    if !is_road_tile_selected
                        && !is_clear_selected
                        && area_tile.is_none()
                        && let Some(tile_inspector) = self.tile_inspector()
                        && context.topmost_selected_tile().is_some()
                    {
                        tile_inspector.open(context);
                        context.tile_selection.reset();
                        return UiInputEvent::Handled;
                    }
                }
            }
            _ => {}
        }

        UiInputEvent::NotHandled
    }

    // Optional override to add extended input handling behavior on top of the default handle_input().
    // This is called before handle_input(), so returning UiInputEvent::Handled will stop handle_input() logic from running.
    fn handle_custom_input(&mut self, _context: &mut GameUiContext, _args: GameMenusInputArgs) -> UiInputEvent {
        UiInputEvent::NotHandled
    }
}

// ----------------------------------------------
// TilePlacement & Helper Types
// ----------------------------------------------

pub enum PlaceOrClearResult {
    PlacedTile(&'static TileDef),
    ClearedTile(&'static TileDef),
    Elevated, // A height brush changed some cells (TilePalette's Height tools).
    Failed {
        placement_attempt_tile_def: Option<&'static TileDef>, // Tile we've failed to place. None for a tile clear op.
        reason: Option<TilePlacementErrReason>, /* Why a placement failed, for the player (menu::refusals); None for a clear. */
        message: String,                        // Why it failed, for the log and automation.
    },
}

impl PlaceOrClearResult {
    #[inline]
    pub fn is_ok(&self) -> bool {
        !self.failed()
    }

    #[inline]
    pub fn failed(&self) -> bool {
        matches!(self, Self::Failed { .. })
    }
}

// What TilePlacement::set_elevation changed and refused.
#[derive(Default)]
pub struct ElevationPlacement {
    pub changed: Vec<Cell>,
    pub refused: Vec<(Cell, ElevationRefusal)>,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum ElevationRefusal {
    OutsideMap,
    Building, // A building, field or blocker stands there: clear it first (Q6).
    Water,    // Water and canals stay flat at level 0 (Q3).
}

impl ElevationRefusal {
    pub fn name(self) -> &'static str {
        match self {
            Self::OutsideMap => "outside_map",
            Self::Building => "building",
            Self::Water => "water",
        }
    }
}

// What TilePlacement::place_area laid and refused.
#[derive(Default)]
pub struct AreaPlacement {
    pub placed: Vec<Cell>,
    pub refused: Vec<Cell>,
    pub first_refusal: Option<TilePlacementErrReason>, // Why the first cell refused was refused.
}

enum PlaceRoadSegmentResult {
    Placed,
    Failed,
    Empty,
}

#[derive(Debug)]
pub enum RoadSegmentError {
    Empty,
    Blocked,
    UnderWater,
    CannotAffordCost(u32),
    // Why a bridge can't be built there (tile::bridge), in words for the player.
    Bridge(BridgeRefusal),
    Locked, // A road kind the campaign mission doesn't offer yet.
}

impl std::fmt::Display for RoadSegmentError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Empty => write!(f, "The road segment is empty."),
            Self::Blocked => write!(f, "Something blocks every route for the road segment."),
            Self::UnderWater => write!(f, "The road segment crosses land under the flood."),
            Self::CannotAffordCost(cost) => write!(f, "Cannot afford the road segment. Cost: {cost} gold"),
            Self::Bridge(refusal) => write!(f, "{refusal}"),
            Self::Locked => write!(f, "The campaign mission doesn't offer that kind of road yet."),
        }
    }
}

pub struct TilePlacement {
    current_road_segment: RoadSegment,                            // For road placement.
    builds_sites: bool,                                           // Placed buildings start as construction sites.
    shown_site: Option<crate::campaign::config::MonumentSiteDef>, // A monument's site highlighted while it's picked.
}

impl TilePlacement {
    // The player's placement: buildings start as construction sites.
    pub fn new() -> Self {
        Self { current_road_segment: RoadSegment::default(), builds_sites: true, shown_site: None }
    }

    // The developer editor's placement: finished buildings, unless the build_sites_in_editor
    // cheat is on.
    pub fn for_editor() -> Self {
        Self { current_road_segment: RoadSegment::default(), builds_sites: false, shown_site: None }
    }

    // Highlights the site a picked monument must stand in (crate::monuments, Q7), or takes the last
    // one's highlight away once it's dropped. The footprint under the cursor keeps its own look.
    fn show_monument_site(&mut self, context: &mut GameUiContext, site: Option<crate::campaign::config::MonumentSiteDef>) {
        if self.shown_site != site
            && let Some(old) = self.shown_site.take()
        {
            for cell in site_cells(old) {
                context.tile_map.set_tile_flags(cell, TileKind::Terrain, TileFlags::Highlighted, false);
            }
        }
        let Some(site) = site else {
            return;
        };
        let selected: Vec<Cell> = context.tile_selection.cells().iter().copied().collect();
        for cell in site_cells(site) {
            if !selected.contains(&cell) {
                context.tile_map.set_tile_flags(cell, TileKind::Terrain, TileFlags::Highlighted, true);
            }
        }
        self.shown_site = Some(site);
    }

    fn construction_mode(&self) -> ConstructionMode {
        if self.builds_sites || cheats::get().build_sites_in_editor {
            ConstructionMode::Site
        } else {
            ConstructionMode::Finished
        }
    }

    fn try_place_road_segment(&mut self, context: &mut GameUiContext) -> PlaceRoadSegmentResult {
        let road_segment_is_empty = self.current_road_segment.is_empty();

        // Place road segment if valid & we can afford it:
        let placement = Self::place_road_segment(&context.new_sim_context(), &self.current_road_segment, true);
        // Why, in a toast.
        if let Err(err) = &placement
            && !road_segment_is_empty
        {
            log::info!("Road segment refused: {err}");
            let text = refusals::road_segment(&context.new_sim_context(), err);
            show_refusal(context, text);
        }
        let is_valid_road_placement = placement.is_ok();

        // Clear road segment highlight:
        if !road_segment_is_empty {
            road::mark_tiles(context.tile_map, &self.current_road_segment, false, false);
            self.current_road_segment.clear();
            clear_selection(context);
        }

        if road_segment_is_empty {
            PlaceRoadSegmentResult::Empty
        } else if is_valid_road_placement {
            PlaceRoadSegmentResult::Placed
        } else {
            PlaceRoadSegmentResult::Failed
        }
    }

    // Places a road segment from road::build_segment, as a player's drag does: every cell of the
    // segment, or none of them if it's blocked or the treasury can't pay for all of it.
    pub fn place_road_segment(
        context: &SimContextMut,
        segment: &RoadSegment,
        undo_redo: bool,
    ) -> Result<(), RoadSegmentError> {
        if segment.is_empty() {
            return Err(RoadSegmentError::Empty);
        }
        if let Some(refusal) = segment.refusal {
            return Err(RoadSegmentError::Bridge(refusal));
        }
        if !crate::campaign::BuildingAvailability::current().allows(road::tile_name(segment.kind).string) {
            return Err(RoadSegmentError::Locked);
        }
        if !segment.is_valid {
            return Err(RoadSegmentError::Blocked);
        }
        // Ships can't pass under a wooden bridge (docs/plans/defence.md, Q13).
        if segment.kind == RoadKind::Bridge && trade::ships::docks_cut_off(context, &segment.path) {
            return Err(RoadSegmentError::Bridge(BridgeRefusal::CutsOffDocks));
        }
        if segment.path.iter().any(|cell| floods::is_flooded(context, *cell)) {
            return Err(RoadSegmentError::UnderWater);
        }
        if !context.finance().can_afford(segment.cost()) {
            return Err(RoadSegmentError::CannotAffordCost(segment.cost()));
        }

        let mut spawner = Spawner::new(context);
        spawner.set_subtract_tile_cost(true);

        // Place tiles. A wall drawn over a piece of a weaker tier replaces it (nothing refunded;
        // undo puts it back), and over one as strong or stronger leaves it, uncharged (tile::wall).
        // A road through a gatehouse leaves the road under it as it is.
        let wall_tier = segment.kind.wall_tier();
        let mut placed: Vec<Cell> = Vec::with_capacity(segment.path.len());
        let mut replaced: Vec<Cell> = Vec::new();
        for cell in &segment.path {
            if wall_tier.is_none() && wall::is_gatehouse(context.tile_map(), *cell) {
                continue;
            }
            if let Some(tier) = wall_tier
                && let Some(existing) = wall::tier_at(context.tile_map(), *cell)
            {
                if existing >= tier {
                    continue;
                }
                replaced.push(*cell);
            }
            placed.push(*cell);
        }
        let replaced = if undo_redo {
            undo_redo::Replaced::capture(&replaced, EditedLayer::Objects, context.tile_map(), context.world())
        } else {
            undo_redo::Replaced::default()
        };
        for cell in &placed {
            if wall_tier.is_some()
                && let Some(tile) = context.tile_map().try_tile_from_layer(*cell, TileMapLayerKind::Objects)
            {
                spawner.despawn_tile(tile);
            }
            // A bridge over a canal or a moat is that water's bridge (tile::bridge).
            let tile_def = if segment.kind == RoadKind::Bridge {
                let Some(under) = context
                    .tile_map()
                    .try_tile_from_layer(*cell, TileMapLayerKind::Terrain)
                    .and_then(|tile| bridge::Under::of_water(tile.tile_def()))
                else {
                    continue;
                };
                under.bridge_def()
            } else {
                segment.tile_def()
            };
            spawner.try_spawn_tile_with_def(*cell, tile_def);
        }

        // A bridge's pieces run along its axis.
        if segment.kind == RoadKind::Bridge {
            let axis = segment.axis.unwrap_or(bridge::Axis::NorthSouth);
            for cell in &placed {
                bridge::set_axis(context.tile_map_mut(), *cell, axis);
            }
        }

        // Update road junctions (each junction is a different variation of the same tile), or a
        // canal's shores and those of the water beside it, or the wall's pieces, or a bridge's parts
        // and the roads that join its ends.
        for cell in &segment.path {
            if segment.kind.is_canal() {
                water::update_transitions(context.tile_map_mut(), *cell);
            } else if segment.kind.is_wall() {
                wall::update_variations(context.tile_map_mut(), *cell);
            } else if segment.kind == RoadKind::Bridge {
                bridge::update_pieces(context.tile_map_mut(), *cell);
                road::update_junctions(context.tile_map_mut(), *cell);
            } else {
                road::update_junctions(context.tile_map_mut(), *cell);
            }
        }

        // A wall drawn: its records follow (crate::defence).
        if segment.kind.is_wall() {
            defence::walls_changed(context);
        }

        // A canal, a moat, a dyke or a bridge laid: what water reaches may change, and a canal under a
        // bridge is drawn dry or wet with the rest (crate::farms::irrigation).
        if matches!(segment.kind, RoadKind::Canal | RoadKind::Moat | RoadKind::Dyke | RoadKind::Bridge) {
            farms::irrigation::network_changed();
        }

        // A dyke laid, or a road over one: the dykes' wear records follow (crate::floods).
        context.floods_mut().sync_dykes(context.tile_map());

        if undo_redo {
            let layers = if segment.kind.is_wall() { EditedLayer::Objects } else { EditedLayer::Terrain };
            undo_redo::record_placement(&placed, layers, context.tile_map(), context.world(), replaced);
        }

        Ok(())
    }

    fn update_road_segment(&mut self, road_kind: RoadKind, start: Cell, end: Cell, context: &mut GameUiContext) {
        // Clear previous segment highlight:
        road::mark_tiles(context.tile_map, &self.current_road_segment, false, false);

        self.current_road_segment = road::build_segment(context.tile_map, start, end, road_kind);

        // Ships can't pass under a wooden bridge (docs/plans/defence.md, Q13).
        if road_kind == RoadKind::Bridge && self.current_road_segment.is_valid {
            let cut_off = trade::ships::docks_cut_off(&context.new_sim_context(), &self.current_road_segment.path);
            if cut_off {
                self.current_road_segment.refuse(BridgeRefusal::CutsOffDocks);
            }
        }

        let floods = context.sim.floods();
        let is_valid_road_placement = self.current_road_segment.is_valid
            && !self.current_road_segment.path.iter().any(|cell| floods.is_flooded(*cell))
            && can_afford_cost(context, self.current_road_segment.cost());

        // Highlight new segment:
        road::mark_tiles(context.tile_map, &self.current_road_segment, true, is_valid_road_placement);
    }

    // Sets cells' heights (each a byte as tile::elevation::encode writes it), as the developer
    // editor's height tools do (docs/plans/terrain-height.md, §8): refused where a building, a field
    // or a building's blocker stands (clear it first, Q6), and on water and canals for anything but
    // flat at level 0 (Q3). Keeps the minimap and the search graph in step, and has the canals and
    // the farmsteads' fields looked at again; with `undo_redo`, the cells it changed are one undo
    // step.
    pub fn set_elevation(context: &SimContextMut, bytes: &[(Cell, u8)], undo_redo: bool) -> ElevationPlacement {
        let mut result = ElevationPlacement::default();
        let mut edits = Vec::new();

        for &(cell, byte) in bytes {
            let tile_map = context.tile_map();
            if !tile_map.is_cell_within_bounds(cell) {
                result.refused.push((cell, ElevationRefusal::OutsideMap));
                continue;
            }
            let before = tile_map.elevation().byte(cell);
            if before == byte {
                continue;
            }
            if tile_map.has_tile(cell, TileKind::Building | TileKind::Field | TileKind::Blocker) {
                result.refused.push((cell, ElevationRefusal::Building));
                continue;
            }
            if byte != 0 && water::is_water_or_bridge(tile_map, cell) {
                result.refused.push((cell, ElevationRefusal::Water));
                continue;
            }
            if context.tile_map_mut().set_elevation_byte(cell, byte) {
                result.changed.push(cell);
                edits.push(ElevationEdit { cell, before, after: byte });
            }
        }

        // Water and the farmsteads' reach follow heights (docs/plans/terrain-height.md, §9).
        if !result.changed.is_empty() {
            farms::irrigation::network_changed();
            farms::claim_fields(context);
        }

        if undo_redo {
            undo_redo::record_elevation(edits);
        }
        result
    }

    // One stroke of a height brush under the cursor (the developer palette's Height tools): the
    // brush's cells around `centre`, with the stroke's level picked where it started. Its edits
    // gather into the stroke, one undo step once it ends (end_height_stroke).
    pub fn paint_height(context: &SimContextMut, brush: HeightBrush, centre: Cell) -> bool {
        let elevation_map = context.tile_map().elevation();
        let same_stroke = HEIGHT_STROKE.as_ref().as_ref().is_some_and(|stroke| stroke.tool == brush.tool);
        if !same_stroke {
            end_height_stroke();
            let level = brush.tool.stroke_level(elevation_map, centre);
            *HEIGHT_STROKE.as_mut() = Some(HeightStroke { tool: brush.tool, level, edits: Vec::new() });
        }
        let stroke = HEIGHT_STROKE.as_mut().as_mut().expect("a stroke was just started");

        let bytes = elevation::brush_edits(elevation_map, brush.tool, centre, brush.size, stroke.level);
        if bytes.is_empty() {
            return false;
        }
        let before: Vec<(Cell, u8)> = bytes.iter().map(|&(cell, _)| (cell, elevation_map.byte(cell))).collect();
        let placed = Self::set_elevation(context, &bytes, false);
        for cell in &placed.changed {
            let after = context.tile_map().elevation().byte(*cell);
            match stroke.edits.iter_mut().find(|edit| edit.cell == *cell) {
                Some(edit) => edit.after = after,
                None => {
                    let before = before.iter().find(|(edited, _)| edited == cell).map_or(0, |(_, byte)| *byte);
                    stroke.edits.push(ElevationEdit { cell: *cell, before, after });
                }
            }
        }
        !placed.changed.is_empty()
    }

    fn placement_operation(&self, selection: TilePaletteSelection, context: &mut GameUiContext) -> TilePlacementOp {
        if let Some(tile_def) = selection.as_tile_def() {
            // Land under the flood takes nothing new until the water goes.
            let target_cell = context.tile_map.find_exact_cell_for_point(
                tile_def.layer_kind(),
                context.cursor_screen_pos,
                context.camera.transform(),
            );
            let under_water = target_cell.is_valid()
                && placement_refused_under_water(tile_def)
                && tile_def.cell_range(target_cell).iter().any(|cell| context.sim.floods().is_flooded(cell));

            let sim_context = context.new_sim_context();
            // A monument the game doesn't offer, that stands already or that's off its site.
            let refused =
                target_cell.is_valid() && crate::monuments::placement_refusal(&sim_context, tile_def, target_cell).is_some();
            let mut spawner = Spawner::new(&sim_context);
            spawner.set_subtract_tile_cost(true);

            if !under_water && !refused && spawner.can_afford_tile(tile_def) {
                TilePlacementOp::Place(tile_def)
            } else {
                TilePlacementOp::Invalidate(tile_def)
            }
        } else if selection.is_clear() {
            TilePlacementOp::Clear
        } else {
            TilePlacementOp::None
        }
    }

    fn try_place_or_clear_tile(
        selection: TilePaletteSelection,
        construction_mode: ConstructionMode,
        context: &mut GameUiContext,
    ) -> PlaceOrClearResult {
        // If we have a selection, place it. Otherwise we want to try removing the tile
        // under the cursor. Do not remove terrain tiles though.
        if let Some(tile_def) = selection.as_tile_def() {
            let target_cell = context.tile_map.find_exact_cell_for_point(
                tile_def.layer_kind(),
                context.cursor_screen_pos,
                context.camera.transform(),
            );

            if target_cell.is_valid() {
                let sim_context = context.new_sim_context();
                return Self::place_variation(
                    &sim_context,
                    target_cell,
                    tile_def,
                    selection.variation(),
                    true,
                    true,
                    construction_mode,
                );
            }
        } else if let TilePaletteSelection::Height(brush) = selection {
            // A height brush: paint the cells around the one under the cursor.
            let target_cell = context.tile_map.find_exact_cell_for_point(
                TileMapLayerKind::Terrain,
                context.cursor_screen_pos,
                context.camera.transform(),
            );
            if target_cell.is_valid() && Self::paint_height(&context.new_sim_context(), brush, target_cell) {
                return PlaceOrClearResult::Elevated;
            }
        } else if selection.is_clear() {
            // Clear/remove tile:
            let cursor_screen_pos = context.cursor_screen_pos;
            let camera_transform = context.camera.transform();
            let sim_context = context.new_sim_context();

            if let Some(tile) = sim_context.topmost_tile_at_cursor(cursor_screen_pos, camera_transform) {
                return Self::clear(&sim_context, tile, false, true);
            }
        }

        PlaceOrClearResult::Failed {
            placement_attempt_tile_def: None,
            reason: None,
            message: "Nothing to place or clear under the cursor.".into(),
        }
    }

    // Places `tile_def` at `target_cell` as the player does: charges its cost if
    // `subtract_tile_cost`, and with ConstructionMode::Site, a building whose tier takes time
    // starts as a construction site.
    pub fn place(
        context: &SimContextMut,
        target_cell: Cell,
        tile_def: &'static TileDef,
        subtract_tile_cost: bool,
        undo_redo: bool,
        construction_mode: ConstructionMode,
    ) -> PlaceOrClearResult {
        Self::place_variation(context, target_cell, tile_def, None, subtract_tile_cost, undo_redo, construction_mode)
    }

    // place(), building `variation` of the tile if one was picked (a shrine's patron, from the
    // build palette); None: a random one, of those offered in the game's realm for a tile whose
    // variations the player picks.
    pub fn place_variation(
        context: &SimContextMut,
        target_cell: Cell,
        tile_def: &'static TileDef,
        variation: Option<usize>,
        subtract_tile_cost: bool,
        undo_redo: bool,
        construction_mode: ConstructionMode,
    ) -> PlaceOrClearResult {
        // A tile the campaign mission doesn't offer yet (docs/plans/missions-1-5.md, §2).
        if !crate::campaign::BuildingAvailability::current().allows(&tile_def.name) {
            return PlaceOrClearResult::Failed {
                placement_attempt_tile_def: Some(tile_def),
                reason: Some(TilePlacementErrReason::Locked),
                message: format!("'{}' isn't offered in this mission.", tile_def.name),
            };
        }
        // Land under the flood takes nothing new until the water goes (crate::floods).
        if placement_refused_under_water(tile_def)
            && tile_def.cell_range(target_cell).iter().any(|cell| floods::is_flooded(context, cell))
        {
            return PlaceOrClearResult::Failed {
                placement_attempt_tile_def: Some(tile_def),
                reason: Some(TilePlacementErrReason::UnderFlood),
                message: format!("'{}' can't go on land under the flood until the water goes.", tile_def.name),
            };
        }

        // Ships can't pass river stakes: none that would cut every dock off from the sea
        // (docs/plans/defence.md, Q13).
        if tile_def.on_water && tile_def.is(TileKind::Building) {
            let cells: Vec<Cell> = tile_def.cell_range(target_cell).iter().collect();
            if trade::ships::docks_cut_off(context, &cells) {
                return PlaceOrClearResult::Failed {
                    placement_attempt_tile_def: Some(tile_def),
                    reason: Some(TilePlacementErrReason::CutsOffDocks),
                    message: format!("'{}' would cut the dock off from the sea: no ship passes them.", tile_def.name),
                };
            }
        }

        // A monument is placed once, if the game offers it, on its site (crate::monuments).
        if let Some(err) = crate::monuments::placement_refusal(context, tile_def, target_cell) {
            return PlaceOrClearResult::Failed {
                placement_attempt_tile_def: Some(tile_def),
                reason: Some(err.reason),
                message: err.message,
            };
        }

        // A field is laid only in a farmstead's reach (crate::farms).
        if farms::is_field_def(tile_def)
            && farms::farmstead_for_field(context.world(), context.tile_map(), tile_def, target_cell).is_none()
        {
            return PlaceOrClearResult::Failed {
                placement_attempt_tile_def: Some(tile_def),
                reason: Some(TilePlacementErrReason::FieldOutOfReach),
                message: format!("'{}' must lie within reach of a farmstead.", tile_def.name),
            };
        }

        // A gatehouse or a tower in a wall (tile::wall): the piece it's placed on makes way for it,
        // and a road is laid under a gatehouse where none runs.
        let opening = if tile_def.requires_wall || tile_def.on_or_beside_wall {
            match Self::open_wall(context, target_cell, tile_def, subtract_tile_cost, undo_redo) {
                Ok(opening) => opening,
                Err(failed) => return failed,
            }
        } else {
            WallOpening::default()
        };

        let mut spawner = Spawner::new(context);
        spawner.set_subtract_tile_cost(subtract_tile_cost);
        spawner.set_construction_mode(construction_mode);
        spawner.set_variation(variation);

        let spawn_result = spawner.try_spawn_tile_with_def(target_cell, tile_def);
        match &spawn_result {
            SpawnerResult::Tile(tile) if tile.is(TileKind::Terrain) => {
                let is_bridge = bridge::is_bridge_def(tile.tile_def());
                // In case we've replaced a road tile with terrain.
                road::update_junctions(context.tile_map_mut(), target_cell);
                // In case we've placed a water tile or replaced water with terrain.
                water::update_transitions(context.tile_map_mut(), target_cell);
                // A bridge piece runs along the bridge beside it, or across the water (tile::bridge).
                if is_bridge {
                    let axis = bridge::axis_for_cell(context.tile_map(), target_cell);
                    bridge::set_axis(context.tile_map_mut(), target_cell, axis);
                    bridge::update_pieces(context.tile_map_mut(), target_cell);
                }
            }
            SpawnerResult::Building(_) if water::is_port_or_wharf(tile_def) => {
                // If we've placed a port/wharf, select the correct
                // tile orientation in relation to the water.
                water::update_port_wharf_orientation(context.tile_map_mut(), target_cell);
            }
            SpawnerResult::Building(_)
                if tile_def.is(TileKind::Building) && crate::monuments::monument_for_tile(tile_def).is_some() =>
            {
                // A monument is recorded as placed, and shows its first stage (crate::monuments).
                crate::monuments::on_placed(context, tile_def, target_cell);
            }
            SpawnerResult::Building(_) if tile_def.requires_dyke => {
                // A sluice gate faces the dyke beside it.
                farms::face_dyke(context.tile_map_mut(), target_cell);
            }
            SpawnerResult::Building(_) if tile_def.requires_wall || tile_def.on_or_beside_wall => {
                // A gatehouse turns to its walls and they join it, the road under it runs through
                // its passage and the roads beside it join it; the walls join a tower, and it takes
                // their tier's look; and the walls' records follow.
                wall::update_variations(context.tile_map_mut(), target_cell);
                if tile_def.requires_wall {
                    road::update_junctions(context.tile_map_mut(), target_cell);
                }
                defence::walls_changed(context);
            }
            SpawnerResult::Tile(tile) if tile.is(TileKind::Wall) => {
                // A wall piece joins those beside it (undo, the editor), and its record follows.
                wall::update_variations(context.tile_map_mut(), target_cell);
                defence::walls_changed(context);
            }
            SpawnerResult::Tile(tile) if rubble::is_rubble_def(tile.tile_def()) => {
                // Rubble joins the pile around it (an undone clear, the editor).
                rubble::update_variations(context.tile_map_mut(), CellRange::new(target_cell, target_cell));
            }
            SpawnerResult::Err(err) => {
                // A gatehouse or tower that couldn't be placed after all gives its wall back.
                opening.close(context, target_cell);

                return PlaceOrClearResult::Failed {
                    placement_attempt_tile_def: Some(tile_def),
                    reason: Some(err.reason),
                    message: err.message.clone(),
                };
            }
            _ => {}
        }

        if spawn_result.is_ok() {
            if changes_irrigation(tile_def) {
                farms::irrigation::network_changed();
            }
            // A field joins its farmstead, and a farmstead claims the fields around it.
            let claims_fields =
                matches!(&spawn_result, SpawnerResult::Building(building) if farms::crop_of(building).is_some());
            if farms::is_field_def(tile_def) || claims_fields {
                farms::claim_fields(context);
            }
            if undo_redo {
                let mut layers = if tile_def.is(TileKind::Terrain) { EditedLayer::Terrain } else { EditedLayer::Objects };
                if opening.laid_road() {
                    layers |= EditedLayer::Terrain; // The road under a gatehouse, undone with it.
                }
                undo_redo::record_placement(&[target_cell], layers, context.tile_map(), context.world(), opening.replaced);
            }
            return PlaceOrClearResult::PlacedTile(tile_def);
        }

        // SpawnerResult::Err is already handled in the match above.
        unreachable!();
    }

    // Makes way for a gatehouse or a tower at `cell` (tile::wall), once its placement is checked: the
    // wall piece there goes (nothing refunded; undo puts it back), and a road is laid under a
    // gatehouse where none runs (charged as roads are), so it opens onto the roads either side of
    // the wall. Err where it can't stand there or the road can't be paid for, with nothing changed.
    // A tower is 1x1, so only the piece at `cell` makes way.
    fn open_wall(
        context: &SimContextMut,
        cell: Cell,
        tile_def: &'static TileDef,
        subtract_tile_cost: bool,
        undo_redo: bool,
    ) -> Result<WallOpening, PlaceOrClearResult> {
        let failed = |err: &placement::TilePlacementErr| PlaceOrClearResult::Failed {
            placement_attempt_tile_def: Some(tile_def),
            reason: Some(err.reason),
            message: err.message.clone(),
        };

        let tile_map = context.tile_map();
        placement::internal::is_placement_on_terrain_valid(tile_map.layers(), cell, tile_def)
            .and_then(|()| {
                placement::internal::is_placement_on_heights_valid(tile_map.layers(), tile_map.elevation(), cell, tile_def)
            })
            .map_err(|err| failed(&err))?;

        let mut opening = WallOpening::default();
        let road_kind = wall::gate_road(tile_map, cell);

        if let Some(piece) = tile_map
            .try_tile_from_layer(cell, TileMapLayerKind::Objects)
            .filter(|tile| wall::tier_of(tile.tile_def()).is_some())
        {
            if undo_redo {
                opening.replaced = undo_redo::Replaced::capture(&[cell], EditedLayer::Objects, tile_map, context.world());
            }
            opening.piece = Some((piece.tile_def(), piece.variation_index(), piece.flags()));
            Spawner::new(context).despawn_tile(piece);
        }

        if tile_def.requires_wall
            && let Some(ground) = context.tile_map().try_tile_from_layer(cell, TileMapLayerKind::Terrain)
            && !ground.path_kind().is_road()
        {
            let ground = (ground.tile_def(), ground.variation_index());
            let mut spawner = Spawner::new(context);
            spawner.set_subtract_tile_cost(subtract_tile_cost);
            if let SpawnerResult::Err(err) = spawner.try_spawn_tile_with_def(cell, road::tile_def(road_kind)) {
                opening.close(context, cell);
                return Err(failed(&err));
            }
            opening.ground = Some(ground);
        }

        Ok(opening)
    }

    // Lays `tile_def` on each of `cells` that can take it, as the area tool does (a farmstead's
    // fields; plain terrain from automation): each cell charged as it's placed, the others refused;
    // one undo step for them all.
    pub fn place_area(
        context: &SimContextMut,
        cells: &[Cell],
        tile_def: &'static TileDef,
        undo_redo: bool,
    ) -> AreaPlacement {
        let mut cells: Vec<Cell> = cells.to_vec();
        cells.sort_by_key(|cell| (cell.y, cell.x));
        cells.dedup();

        let mut result = AreaPlacement::default();
        for cell in cells {
            match Self::place(context, cell, tile_def, true, false, ConstructionMode::Finished) {
                PlaceOrClearResult::PlacedTile(_) => result.placed.push(cell),
                failed => {
                    if result.refused.is_empty()
                        && let PlaceOrClearResult::Failed { reason, .. } = failed
                    {
                        result.first_refusal = reason;
                    }
                    result.refused.push(cell);
                }
            }
        }
        if undo_redo && !result.placed.is_empty() {
            let layers = if tile_def.is(TileKind::Terrain) { EditedLayer::Terrain } else { EditedLayer::Objects };
            undo_redo::record(EditAction::PlacedTiles, &result.placed, layers, context.tile_map(), context.world());
        }
        result
    }

    pub fn clear(context: &SimContextMut, tile: &Tile, restore_tile_cost: bool, undo_redo: bool) -> PlaceOrClearResult {
        let tile_def = tile.tile_def();

        let is_terrain = tile.is(TileKind::Terrain);
        let is_road = is_terrain && tile_def.is_road(); // Not a gatehouse, whose path kind is a road's.
        let is_vacant_lot = tile_def.is_vacant_lot();
        let is_canal = water::is_canal_def(tile_def);
        let is_rubble = rubble::is_rubble_def(tile_def);
        let bridge_over = bridge::Under::of_bridge(tile_def);

        // Cannot explicit remove terrain tiles except for roads, canals and vacant lots.
        if !is_terrain || is_road || is_vacant_lot || is_canal {
            let target_cell = tile.base_cell();

            if undo_redo {
                let layers = if is_terrain { EditedLayer::Terrain } else { EditedLayer::Objects };
                undo_redo::record(EditAction::ClearingTiles, &[target_cell], layers, context.tile_map(), context.world());
            }

            // A construction site is refunded in full, cleared or undone; a finished building
            // only by undo (restore_tile_cost).
            let site = context
                .world_mut()
                .find_building_for_cell_mut(target_cell, context.tile_map())
                .filter(|building| tile.is(TileKind::Building) && building.base_cell() == target_cell)
                .and_then(|building| building.take_construction_site());

            let is_building = tile.is(TileKind::Building);
            let mut spawner = Spawner::new(context);
            spawner.set_restore_tile_cost(restore_tile_cost && site.is_none());

            spawner.despawn_tile(tile);

            // A monument's record goes with its building (crate::monuments).
            if is_building {
                crate::monuments::on_cleared(context, tile_def, target_cell);
            }

            if let Some(site) = &site {
                spawner.refund_construction_site(site, &tile_def.name);
            }

            if let Some(under) = bridge_over {
                // A bridge cleared: its water comes back, the rest of its span closes over the gap,
                // and the water's shores and the roads that joined it follow (tile::bridge).
                let water_def = under.water_def();
                if let SpawnerResult::Err(err) = spawner.try_spawn_tile_with_def(target_cell, water_def) {
                    log::error!("Failed to place tile '{}': {}", water_def.name, err.message);
                }
                water::update_transitions(context.tile_map_mut(), target_cell);
                bridge::update_pieces(context.tile_map_mut(), target_cell);
                road::update_junctions(context.tile_map_mut(), target_cell);
            } else if is_road || is_vacant_lot || is_canal {
                // Replace removed road tile with a regular terrain tile.
                if let Some(terrain_tile_def) = PresetTiles::Grass.find_tile_def() {
                    if let SpawnerResult::Err(err) = spawner.try_spawn_tile_with_def(target_cell, terrain_tile_def) {
                        log::error!("Failed to place tile '{}': {}", terrain_tile_def.name, err.message);
                    }
                } else {
                    log::error!("Cannot find TileDef '{}' to replace removed tile!", PresetTiles::Grass);
                }

                // Update road junctions around the removed tile cell.
                if is_road {
                    road::update_junctions(context.tile_map_mut(), target_cell);
                }
                // A dyke cleared: its wear record goes (crate::floods).
                if tile_def.blocks_floods {
                    context.floods_mut().sync_dykes(context.tile_map());
                }
                // A canal cleared: the water beside it draws its shore again.
                if is_canal {
                    water::update_transitions(context.tile_map_mut(), target_cell);
                }
            }

            if changes_irrigation(tile_def) {
                farms::irrigation::network_changed();
            }

            // A wall piece, a gatehouse or a tower cleared: the pieces beside it close up, and the
            // walls' records follow (crate::defence). A gatehouse leaves the road under it, a road
            // through the gap.
            if tile_def.is(TileKind::Wall) || tile_def.requires_wall || tile_def.on_or_beside_wall {
                wall::update_variations(context.tile_map_mut(), target_cell);
                if tile_def.requires_wall {
                    road::update_junctions(context.tile_map_mut(), target_cell);
                }
                defence::walls_changed(context);
            }

            if is_rubble {
                // The rest of the pile closes over the gap, and the fire or collapse is dealt with.
                rubble::update_variations(context.tile_map_mut(), CellRange::new(target_cell, target_cell));
                context.minimap_mut().resolve_alerts(target_cell);
            }

            if farms::is_field_def(tile_def) {
                // Its farmstead lets it go.
                farms::claim_fields(context);
            }

            return PlaceOrClearResult::ClearedTile(tile_def);
        }

        PlaceOrClearResult::Failed {
            placement_attempt_tile_def: None,
            reason: None,
            message: format!("Terrain tile '{}' can't be cleared. Only roads and vacant lots can.", tile_def.name),
        }
    }

    pub fn can_clear(tile: &Tile) -> bool {
        let tile_def = tile.tile_def();

        let is_terrain = tile.is(TileKind::Terrain);
        let is_road = tile_def.is_road();
        let is_vacant_lot = tile_def.is_vacant_lot();

        !is_terrain || is_road || is_vacant_lot || water::is_canal_def(tile_def)
    }
}

// What a gatehouse or tower placed in a wall changed to stand there (TilePlacement::open_wall):
// the wall piece it took the place of and the ground the road under it was laid over, to put back
// if it can't be placed after all, and the piece for undo.
#[derive(Default)]
struct WallOpening {
    piece: Option<(&'static TileDef, usize, TileFlags)>, // The piece's def, variation and flags.
    ground: Option<(&'static TileDef, usize)>,           // The ground's def and variation.
    replaced: undo_redo::Replaced,
}

impl WallOpening {
    #[inline]
    fn laid_road(&self) -> bool {
        self.ground.is_some()
    }

    // Puts the cell back as it was: the road laid goes (refunded) and the piece comes back, its
    // record and condition kept, as they were never synced without it.
    fn close(&self, context: &SimContextMut, cell: Cell) {
        if let Some((ground_def, ground_variation)) = self.ground {
            let mut spawner = Spawner::new(context);
            spawner.set_restore_tile_cost(true);
            if let Some(road) = context.tile_map().try_tile_from_layer(cell, TileMapLayerKind::Terrain) {
                spawner.despawn_tile(road);
            }
            spawner.set_restore_tile_cost(false);
            spawner.try_spawn_tile_with_def(cell, ground_def);
            if let Some(ground) = context.tile_map_mut().try_tile_from_layer_mut(cell, TileMapLayerKind::Terrain) {
                ground.set_variation_index(ground_variation);
            }
            road::update_junctions(context.tile_map_mut(), cell);
        }
        if let Some((piece_def, piece_variation, piece_flags)) = self.piece {
            Spawner::new(context).try_spawn_tile_with_def(cell, piece_def);
            if let Some(piece) = context.tile_map_mut().try_tile_from_layer_mut(cell, TileMapLayerKind::Objects) {
                piece.set_variation_index(piece_variation);
            }
            if !piece_flags.is_empty() {
                context.tile_map_mut().set_tile_flags(cell, TileKind::Wall, piece_flags, true);
            }
        }
    }
}

impl Default for TilePlacement {
    fn default() -> Self {
        Self::new()
    }
}

// ----------------------------------------------
// TilePaletteSelection
// ----------------------------------------------

// A height brush of the developer palette (docs/plans/terrain-height.md, §8): a tool and its
// width in cells (1, 3, 5).
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct HeightBrush {
    pub tool: HeightTool,
    pub size: i32,
}

// A height brush's stroke under way: what it changed, one undo step once the button is released.
struct HeightStroke {
    tool: HeightTool,
    level: Option<u8>, // HeightTool::stroke_level, from where the stroke started.
    edits: Vec<ElevationEdit>,
}

static HEIGHT_STROKE: common::mem::SingleThreadStatic<Option<HeightStroke>> = common::mem::SingleThreadStatic::new(None);

// Ends the height brush's stroke, if one is under way: its edits become one undo step.
pub fn end_height_stroke() {
    if let Some(stroke) = HEIGHT_STROKE.as_mut().take() {
        let edits: Vec<ElevationEdit> = stroke.edits.into_iter().filter(|edit| edit.before != edit.after).collect();
        undo_redo::record_elevation(edits);
    }
}

#[derive(Copy, Clone, Default)]
pub enum TilePaletteSelection {
    #[default]
    None,
    Clear,
    Height(HeightBrush), // A height tool (the developer palette's).
    // A tile, and the variation picked for it, if the player picks its variations (a shrine's
    // patron): placement builds that one.
    Tile(TileDefHandle, Option<usize>),
}

impl TilePaletteSelection {
    pub fn is_some(&self) -> bool {
        !self.is_none()
    }

    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    pub fn is_clear(&self) -> bool {
        matches!(self, Self::Clear)
    }

    pub fn height_brush(&self) -> Option<HeightBrush> {
        match self {
            Self::Height(brush) => Some(*brush),
            _ => None,
        }
    }

    pub fn is_tile(&self) -> bool {
        matches!(self, Self::Tile(..))
    }

    pub fn is_tile_kind(&self, kinds: TileKind) -> bool {
        if let Some(tile_def) = self.as_tile_def() {
            return tile_def.is(kinds);
        }
        false
    }

    pub fn as_tile_def(&self) -> Option<&'static TileDef> {
        match self {
            Self::Tile(handle, _) => TileSets::get().handle_to_tile_def(*handle),
            _ => None,
        }
    }

    // The variation picked for the tile, if one was.
    pub fn variation(&self) -> Option<usize> {
        match self {
            Self::Tile(_, variation) => *variation,
            _ => None,
        }
    }
}

// ----------------------------------------------
// TilePalette
// ----------------------------------------------

pub trait TilePalette {
    fn on_mouse_button(&mut self, button: MouseButton, action: InputAction) -> UiInputEvent;

    fn on_tile_placed(&mut self, _context: &mut GameUiContext) {}
    fn on_tile_cleared(&mut self, _context: &mut GameUiContext) {}
    fn on_road_segment_placed(&mut self, _context: &mut GameUiContext) {}
    fn on_tile_placement_failed(&mut self, _context: &mut GameUiContext) {}
    fn on_tile_placement_canceled(&mut self, _context: &mut GameUiContext);

    fn clear_current_selection(&mut self, context: &mut GameUiContext);
    fn current_selection(&self) -> TilePaletteSelection;
    fn wants_to_place_or_clear_tile(&self) -> bool;

    fn has_selection(&self) -> bool {
        !self.current_selection().is_none()
    }

    // A tile drawn as a segment is selected: a road, a dyke or a canal (road::try_kind).
    fn is_road_tile_selected(&self) -> bool {
        self.current_selection().as_tile_def().is_some_and(|tile_def| road::try_kind(tile_def).is_some())
    }

    fn selected_road_kind(&self) -> RoadKind {
        if let Some(tile_def) = self.current_selection().as_tile_def()
            && let Some(kind) = road::try_kind(tile_def)
        {
            return kind;
        }
        panic!("No road tile selected!");
    }
}

// ----------------------------------------------
// TileInspector
// ----------------------------------------------

pub trait TileInspector {
    fn open(&mut self, context: &mut GameUiContext);
    fn close(&mut self, context: &mut GameUiContext);

    // Escape: closes the inspector, or first a popup it has open.
    fn on_escape(&mut self, context: &mut GameUiContext) {
        self.close(context);
    }
}

// ----------------------------------------------
// UI themes
// ----------------------------------------------

// The UI styles the game loads at boot (UiSystem::load_styles), each naming its theme: the
// developer UI's first, as the engine requires, then each realm skin's (skin::style_sources).
pub fn ui_style_sources() -> Vec<UiStyleSource> {
    skin::style_sources().unwrap_or_else(|err| panic!("Can't read the UI skins: {err}"))
}

// ----------------------------------------------
// Internal Shared Widget Helpers
// ----------------------------------------------

// A tooltip in the retail style: the skin's (skin::tooltip). Also the minimap's buttons'.
pub(crate) fn make_tooltip(context: &mut dyn UiWidgetContext, text: impl Into<UiString>) -> UiTooltipText {
    skin::tooltip(context, text)
}

// A text button in the retail style, as the skin draws `role` (skin::button).
fn make_text_button<F>(
    context: &mut dyn UiWidgetContext,
    role: ButtonRole,
    label: impl Into<UiString>,
    on_pressed: F,
) -> UiTextButton
where
    F: for<'a> Fn(&'a UiTextButton, &mut dyn UiWidgetContext) + 'static,
{
    skin::button(context, role, label, on_pressed)
}

// ----------------------------------------------
// ButtonDef
// ----------------------------------------------

trait ButtonDef: Sized + Copy + Clone + EnumProperty {
    fn label_str(self) -> &'static str {
        self.get_str("Label").unwrap_or_default()
    }

    fn label(self) -> String {
        self.get_str("Label").map_or(String::new(), |prop| prop.to_string())
    }

    fn tooltip(self) -> String {
        if let Some(tooltip) = self.get_str("Tooltip") {
            tooltip.to_string()
        } else {
            // Fallback to button display name.
            self.display_name()
        }
    }

    fn has_custom_tooltip(self) -> bool {
        self.get_str("Tooltip").is_some()
    }

    fn name(self) -> String {
        let label = self.label();
        if !label.is_empty() {
            // If we have a sprite path, take the base sprite name following last separator.
            if let Some(last_path_separator) = label.rfind('/') {
                label.split_at(last_path_separator + 1).1.to_string()
            } else {
                label
            }
        } else {
            String::new()
        }
    }

    fn display_name(self) -> String {
        common::fixed_string::snake_case_to_title::<128>(&self.name()).to_string()
    }

    fn is_enabled(self) -> bool {
        self.get_bool("Enabled").unwrap_or(true)
    }

    fn new_text_button<F>(self, context: &mut GameUiContext, role: ButtonRole, on_pressed: F) -> UiTextButton
    where
        F: for<'a> Fn(&'a UiTextButton, &mut dyn UiWidgetContext) + 'static,
    {
        let mut button = make_text_button(context, role, self.label(), on_pressed).with_enabled(self.is_enabled());

        // Only give it a tooltip if we have a Tooltip property.
        if self.has_custom_tooltip() {
            button = button.with_tooltip(make_tooltip(context, self.tooltip()));
        }

        button
    }

    fn on_pressed(self, _context: &mut GameUiContext) -> bool {
        false
    }
}
