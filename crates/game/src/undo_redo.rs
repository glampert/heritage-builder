use std::{any::Any, collections::VecDeque};

use bitflags::bitflags;
use common::coords::Cell;
use engine::log;

use crate::{
    building::construction::ConstructionMode,
    menu::TilePlacement,
    pathfind::NodeKind as PathNodeKind,
    sim::SimContextMut,
    tile::{Tile, TileFlags, TileKind, TileMap, TileMapLayerKind, sets::TileDef},
    world::World,
};

// ----------------------------------------------
// Constants
// ----------------------------------------------

const UNDO_REDO_STACK_MAX_SIZE: usize = 16;

// We can undo/redo placing/deleting of roads and vacant lots.
const SUPPORTED_TERRAIN_KINDS: PathNodeKind =
    PathNodeKind::from_bits_retain(PathNodeKind::Road.bits() | PathNodeKind::VacantLot.bits());

// We can undo/redo placing/deleting of buildings, props, fields and wall pieces.
const SUPPORTED_OBJECT_KINDS: TileKind = TileKind::from_bits_retain(
    TileKind::Building.bits()
        | TileKind::Rocks.bits()
        | TileKind::Vegetation.bits()
        | TileKind::Field.bits()
        | TileKind::Wall.bits(),
);

// ----------------------------------------------
// Macros
// ----------------------------------------------

macro_rules! game_object_undo_redo_state {
    (
        $struct_name:ident,
        $($field_name:ident : $field_type:ty),* $(,)?
    ) => {
        struct $struct_name {
            $(
                $field_name: $field_type,
            )*
        }

        impl $crate::undo_redo::GameObjectSavedState for $struct_name {
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
        }

        impl $struct_name {
            fn new_state(instance: $struct_name) -> Option<Box<dyn $crate::undo_redo::GameObjectSavedState>> {
                Some(Box::new(instance))
            }
            fn downcast(state: &dyn $crate::undo_redo::GameObjectSavedState) -> &$struct_name {
                state.as_any()
                     .downcast_ref::<$struct_name>()
                     .unwrap_or_else(|| panic!("Expected an {} instance!", stringify!($struct_name)))
            }
        }
    };
}

pub(crate) use game_object_undo_redo_state;

// ----------------------------------------------
// Helper types
// ----------------------------------------------

pub trait GameObjectSavedState: Any {
    fn as_any(&self) -> &dyn Any;
}

struct TileSavedState {
    tile_base_cell: Cell,
    tile_def: &'static TileDef,
    tile_flags: TileFlags,
    tile_variation_index: u32,
}

#[derive(Default)]
struct SavedState {
    terrain_tile_state: Option<TileSavedState>,
    object_tile_state: Option<TileSavedState>,
    game_object_state: Option<Box<dyn GameObjectSavedState>>,
}

impl SavedState {
    fn is_empty(&self) -> bool {
        self.terrain_tile_state.is_none() && self.object_tile_state.is_none() && self.game_object_state.is_none()
    }
}

// The supported tiles in `layers` at each cell, as they are now.
fn saved_states<I, C>(cells: I, layers: EditedLayer, tile_map: &TileMap, world: &World) -> Vec<SavedState>
where
    I: IntoIterator<Item = C>,
    C: CellKey,
{
    let mut saved_states = Vec::new();

    for cell_key in cells {
        let cell = *cell_key.to_cell();
        let mut saved_state = SavedState::default();

        if layers.intersects(EditedLayer::Terrain)
            && let Some(terrain_tile) = tile_map.try_tile_from_layer(cell, TileMapLayerKind::Terrain)
            && terrain_tile.path_kind().intersects(SUPPORTED_TERRAIN_KINDS)
        {
            saved_state.terrain_tile_state = record_tile_state(terrain_tile);
        }

        if layers.intersects(EditedLayer::Objects)
            && let Some(object_tile) = tile_map.try_tile_from_layer(cell, TileMapLayerKind::Objects)
            && object_tile.is(SUPPORTED_OBJECT_KINDS)
        {
            saved_state.object_tile_state = record_tile_state(object_tile);

            if let Some(game_object) = world.find_game_object_for_tile(object_tile) {
                saved_state.game_object_state = game_object.undo_redo_record();
            }
        }

        if !saved_state.is_empty() {
            saved_states.push(saved_state);
        }
    }

    saved_states
}

fn record_tile_state(tile: &Tile) -> Option<TileSavedState> {
    Some(TileSavedState {
        tile_base_cell: tile.base_cell(),
        tile_def: tile.tile_def(),
        tile_flags: tile.flags(),
        tile_variation_index: tile.variation_index().try_into().unwrap(),
    })
}

pub trait CellKey {
    fn to_cell(&self) -> &Cell;
}

impl CellKey for &Cell {
    #[inline]
    fn to_cell(&self) -> &Cell {
        self
    }
}

// Allows us to get Cells from HashMap pairs.
impl<T> CellKey for (&Cell, T) {
    #[inline]
    fn to_cell(&self) -> &Cell {
        self.0
    }
}

#[derive(Copy, Clone)]
enum Command {
    Undo,
    Redo,
}

struct Record {
    action: EditAction,
    saved_states: Vec<SavedState>,
    replaced: Vec<SavedState>,     // What a placement took away first (Replaced).
    elevation: Vec<ElevationEdit>, // EditAction::Elevation's cells.
}

// A cell's height before and after an edit, as ElevationMap stores it (tile::elevation).
#[derive(Copy, Clone, Debug)]
pub struct ElevationEdit {
    pub cell: Cell,
    pub before: u8,
    pub after: u8,
}

impl Record {
    // Undo:
    // - Place Tiles: Delete tiles added, then place back the tiles they replaced.
    // - Clear Tiles: Place back deleted tiles.
    //
    // Redo:
    // - Place Tiles: Delete the tiles they replaced again, then place back deleted tiles.
    // - Clear Tiles: Delete tiles added.
    //
    // The tiles a placement replaced come and go free: it took them without a refund.
    fn apply_action(&self, command: Command, context: &SimContextMut) {
        match command {
            Command::Undo => match self.action {
                EditAction::PlacedTiles => {
                    Self::clear_tiles(context, &self.saved_states, true);
                    Self::place_tiles(context, &self.replaced, false);
                }
                EditAction::ClearingTiles => Self::place_tiles(context, &self.saved_states, false),
                EditAction::Elevation => self.set_elevation(context, |edit| edit.before),
            },
            Command::Redo => match self.action {
                EditAction::PlacedTiles => {
                    Self::clear_tiles(context, &self.replaced, false);
                    Self::place_tiles(context, &self.saved_states, true);
                }
                EditAction::ClearingTiles => Self::clear_tiles(context, &self.saved_states, false),
                EditAction::Elevation => self.set_elevation(context, |edit| edit.after),
            },
        }
    }

    // Puts each edited cell's height back to `byte`'s pick of its record (refused, as any height
    // edit is, where a building now stands).
    fn set_elevation(&self, context: &SimContextMut, byte: impl Fn(&ElevationEdit) -> u8) {
        let bytes: Vec<(Cell, u8)> = self.elevation.iter().map(|edit| (edit.cell, byte(edit))).collect();
        TilePlacement::set_elevation(context, &bytes, false);
    }

    fn len(&self) -> usize {
        self.saved_states.len() + self.replaced.len() + self.elevation.len()
    }

    fn place_tiles(context: &SimContextMut, states: &[SavedState], subtract_tile_cost: bool) {
        for state in states {
            if let Some(terrain_tile_state) = &state.terrain_tile_state {
                Self::place_tile(context, TileMapLayerKind::Terrain, terrain_tile_state, subtract_tile_cost);
            }

            let maybe_object_tile = {
                if let Some(object_tile_state) = &state.object_tile_state {
                    Self::place_tile(context, TileMapLayerKind::Objects, object_tile_state, subtract_tile_cost)
                } else {
                    None
                }
            };

            if let Some(object_tile) = maybe_object_tile
                && let Some(game_object_state) = &state.game_object_state
                && let Some(game_object) = context.find_game_object_for_tile_mut(object_tile)
            {
                game_object.undo_redo_apply(game_object_state.as_ref());
            }
        }
    }

    fn place_tile<'game>(
        context: &'game SimContextMut,
        layer: TileMapLayerKind,
        tile_state: &TileSavedState,
        subtract_tile_cost: bool,
    ) -> Option<&'game Tile> {
        let target_cell = tile_state.tile_base_cell;
        let tile_def = tile_state.tile_def;
        let tile_variation_index = tile_state.tile_variation_index;

        let mut tile_flags = tile_state.tile_flags;
        // Clear these. A building comes back with new risks, not burning, and a wall piece whole
        // (its record starts again at full strength: crate::defence).
        tile_flags.set(TileFlags::Highlighted | TileFlags::Invalidated | TileFlags::Burning | TileFlags::WallDamaged, false);

        // A construction site goes back as a new site, charged again: its cost was refunded when
        // it was cleared or undone. The new site sets its own flags.
        let was_site = tile_flags.intersects(TileFlags::UnderConstruction);
        tile_flags.set(TileFlags::UnderConstruction | TileFlags::ConstructionStage0 | TileFlags::ConstructionStage1, false);
        let (subtract_tile_cost, construction_mode) =
            if was_site { (true, ConstructionMode::Site) } else { (subtract_tile_cost, ConstructionMode::Finished) };

        debug_assert!(tile_def.layer_kind() == layer);

        if TilePlacement::place(context, target_cell, tile_def, subtract_tile_cost, false, construction_mode).is_ok()
            && let Some(tile) = context.find_tile_mut(target_cell, tile_def.kind())
        {
            tile.set_variation_index(tile_variation_index as usize);
            if !tile_flags.is_empty() {
                context.tile_map_mut().set_tile_flags(target_cell, tile_def.kind(), tile_flags, true);
            }
            // A bridge piece back in its span: the pieces beside it join it again (tile::bridge).
            if crate::tile::bridge::is_bridge_def(tile_def) {
                crate::tile::bridge::update_pieces(context.tile_map_mut(), target_cell);
            }
            return Some(tile);
        }

        None
    }

    // Objects first, then the terrain under them (a gatehouse, then the road laid with it), the
    // reverse of placing them.
    fn clear_tiles(context: &SimContextMut, states: &[SavedState], restore_tile_cost: bool) {
        for state in states {
            if let Some(object_tile_state) = &state.object_tile_state {
                Self::clear_tile(context, TileMapLayerKind::Objects, object_tile_state, restore_tile_cost);
            }

            if let Some(terrain_tile_state) = &state.terrain_tile_state {
                Self::clear_tile(context, TileMapLayerKind::Terrain, terrain_tile_state, restore_tile_cost);
            }
        }
    }

    fn clear_tile(context: &SimContextMut, layer: TileMapLayerKind, tile_state: &TileSavedState, restore_tile_cost: bool) {
        let tile_def = tile_state.tile_def;
        debug_assert!(tile_def.layer_kind() == layer);

        if let Some(tile) = context.find_tile(tile_state.tile_base_cell, tile_def.kind()) {
            TilePlacement::clear(context, tile, restore_tile_cost, false);
        }
    }
}

// ----------------------------------------------
// UndoRedoSingleton
// ----------------------------------------------

// Holds the undo/redo stacks.
struct UndoRedoSingleton {
    undo_stack: VecDeque<Record>,
    redo_stack: VecDeque<Record>,
}

impl UndoRedoSingleton {
    fn new() -> Self {
        Self { undo_stack: VecDeque::new(), redo_stack: VecDeque::new() }
    }

    fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    fn record(&mut self, action: EditAction, saved_states: Vec<SavedState>, replaced: Replaced) {
        if !saved_states.is_empty() || !replaced.0.is_empty() {
            self.push_undo_record(Record { action, saved_states, replaced: replaced.0, elevation: Vec::new() });
        }
    }

    fn record_elevation(&mut self, edits: Vec<ElevationEdit>) {
        if !edits.is_empty() {
            self.push_undo_record(Record {
                action: EditAction::Elevation,
                saved_states: Vec::new(),
                replaced: Vec::new(),
                elevation: edits,
            });
        }
    }

    fn push_undo_record(&mut self, record: Record) {
        if self.undo_stack.len() >= UNDO_REDO_STACK_MAX_SIZE {
            self.undo_stack.pop_front();
        }
        self.undo_stack.push_back(record);
    }

    fn push_redo_record(&mut self, record: Record) {
        if self.redo_stack.len() >= UNDO_REDO_STACK_MAX_SIZE {
            self.redo_stack.pop_front();
        }
        self.redo_stack.push_back(record);
    }

    fn undo(&mut self, context: &SimContextMut) {
        if let Some(record) = self.undo_stack.pop_back() {
            log::info!(log::channel!("undo_redo"), "Undo: {:?} ({} items)", record.action, record.len());
            record.apply_action(Command::Undo, context);
            self.push_redo_record(record);
        }
    }

    fn redo(&mut self, context: &SimContextMut) {
        if let Some(record) = self.redo_stack.pop_back() {
            log::info!(log::channel!("undo_redo"), "Redo: {:?} ({} items)", record.action, record.len());
            record.apply_action(Command::Redo, context);
            self.push_undo_record(record);
        }
    }
}

// Global instance:
common::singleton_late_init! { UNDO_REDO_SINGLETON, UndoRedoSingleton }

// ----------------------------------------------
// Public API
// ----------------------------------------------

#[derive(Copy, Clone, Debug)]
pub enum EditAction {
    PlacedTiles,
    ClearingTiles,
    Elevation, // Cells' heights changed (TilePlacement::set_elevation).
}

bitflags! {
    #[derive(Copy, Clone)]
    pub struct EditedLayer: u32 {
        const Terrain = 1 << 0;
        const Objects = 1 << 1;
    }
}

pub fn initialize() {
    UndoRedoSingleton::initialize(UndoRedoSingleton::new());
}

pub fn clear() {
    UndoRedoSingleton::get_mut().clear();
}

pub fn record<I, C>(action: EditAction, affected_cells: I, layers: EditedLayer, tile_map: &TileMap, world: &World)
where
    I: IntoIterator<Item = C>,
    C: CellKey,
{
    let saved_states = saved_states(affected_cells, layers, tile_map, world);
    UndoRedoSingleton::get_mut().record(action, saved_states, Replaced::default());
}

// The tiles a placement takes away, without a refund, to place its own (the wall piece a gatehouse
// stands in, the weaker pieces a stronger wall replaces): read with `capture` before they go and
// handed to `record_placement`, so that undoing the placement puts them back.
#[derive(Default)]
pub struct Replaced(Vec<SavedState>);

impl Replaced {
    pub fn capture<I, C>(cells: I, layers: EditedLayer, tile_map: &TileMap, world: &World) -> Self
    where
        I: IntoIterator<Item = C>,
        C: CellKey,
    {
        Self(saved_states(cells, layers, tile_map, world))
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

// One undo step for tiles placed at `cells` in `layers` over the tiles `replaced`.
pub fn record_placement<I, C>(cells: I, layers: EditedLayer, tile_map: &TileMap, world: &World, replaced: Replaced)
where
    I: IntoIterator<Item = C>,
    C: CellKey,
{
    let saved_states = saved_states(cells, layers, tile_map, world);
    UndoRedoSingleton::get_mut().record(EditAction::PlacedTiles, saved_states, replaced);
}

// One undo step for a height edit: each cell's byte before and after (a brush stroke's cells).
pub fn record_elevation(edits: Vec<ElevationEdit>) {
    UndoRedoSingleton::get_mut().record_elevation(edits);
}

pub fn undo(context: &SimContextMut) {
    UndoRedoSingleton::get_mut().undo(context);
}

pub fn redo(context: &SimContextMut) {
    UndoRedoSingleton::get_mut().redo(context);
}

pub fn can_undo() -> bool {
    !UndoRedoSingleton::get().undo_stack.is_empty()
}

pub fn can_redo() -> bool {
    !UndoRedoSingleton::get().redo_stack.is_empty()
}
