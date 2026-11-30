use std::ops::{Index, IndexMut};

use arrayvec::ArrayVec;
use common::{
    Color,
    Rect,
    Size,
    Vec2,
    bitflags_with_display,
    constants::*,
    coords::{self, Cell, CellRange, IsoPoint, IsoPointF32, WorldToScreenTransform},
    hash::StringHash,
    mem::RawPtr,
    time::Seconds,
};
use engine::{file_sys::paths::PathRef, log, save::*};
use enum_dispatch::enum_dispatch;
use minimap::Minimap;
use num_enum::TryFromPrimitive;
use placement::{Clearing, Placement, TileClearingErr, TilePlacementErr, TilePlacementOp};
use rand::Rng;
use selection::TileSelection;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sets::{SerializableTileDefHandle, TileAnimSet, TileDef, TileIconSprite, TileSets, TileTexInfo};
use slab::Slab;
use strum::{Display, EnumCount, EnumIter, EnumProperty, IntoEnumIterator, VariantArray, VariantNames};

use crate::{
    pathfind::{Graph, GraphUpdateAction, NodeKind as PathNodeKind},
    save_context::*,
};

pub mod bridge;
pub mod elevation;
pub mod height_pieces;
pub mod minimap;
pub mod placement;
pub mod rendering;
pub mod road;
pub mod rubble;
pub mod selection;
pub mod sets;
pub mod wall;
pub mod water;

// Internal:
mod atlas;

// ----------------------------------------------
// Constants / Enums
// ----------------------------------------------

#[repr(u8)]
#[derive(Copy, Clone, Default, VariantArray, VariantNames, Serialize, Deserialize)]
pub enum TileDepthSortOverride {
    #[default]
    None,
    Topmost,
    Bottommost,
}

pub type TileVariationIndex = u8;

// ----------------------------------------------
// TileKind
// ----------------------------------------------

bitflags_with_display! {
    #[derive(Copy, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
    pub struct TileKind: u16 {
        // Base Archetypes:
        const Terrain    = 1 << 0;
        const Object     = 1 << 1;
        const Blocker    = 1 << 2; // Draws nothing; blocker for multi-tile buildings, placed in the Objects layer.

        // Specialized tile kinds (Object Archetype & Objects Layer):
        const Building   = 1 << 3;
        const Unit       = 1 << 4;
        const Rocks      = 1 << 5;
        const Vegetation = 1 << 6;
        const Field      = 1 << 7; // A farmstead's rice field (crate::farms): a plain tile, no game object.
        const Wall       = 1 << 8; // A wall piece (crate::defence): a plain tile, no game object, drawn like a road.

        // Aliases:
        const Prop = Self::Vegetation.bits(); // Only harvestable trees for now.

        // All Object Layer kinds.
        const AllObjectKinds = Self::Object.bits()
                             | Self::Blocker.bits()
                             | Self::Building.bits()
                             | Self::Unit.bits()
                             | Self::Rocks.bits()
                             | Self::Vegetation.bits()
                             | Self::Field.bits()
                             | Self::Wall.bits();
    }
}

impl TileKind {
    #[inline]
    pub fn layer_kind(self) -> TileMapLayerKind {
        if self.intersects(Self::Terrain) {
            debug_assert!(!self.intersects(Self::AllObjectKinds));
            TileMapLayerKind::Terrain
        } else if self.intersects(Self::AllObjectKinds) {
            debug_assert!(!self.intersects(Self::Terrain));
            TileMapLayerKind::Objects
        } else {
            panic!("Unknown TileKind!");
        }
    }

    #[inline]
    fn specialized_kind_for_category(category_hash: StringHash) -> Self {
        if category_hash == sets::OBJECTS_BUILDINGS_CATEGORY.hash {
            TileKind::Building
        } else if category_hash == sets::OBJECTS_UNITS_CATEGORY.hash {
            TileKind::Unit
        } else if category_hash == sets::OBJECTS_ROCKS_CATEGORY.hash {
            TileKind::Rocks
        } else if category_hash == sets::OBJECTS_VEGETATION_CATEGORY.hash {
            TileKind::Vegetation
        } else if category_hash == sets::OBJECTS_FIELDS_CATEGORY.hash {
            TileKind::Field
        } else if category_hash == sets::OBJECTS_WALLS_CATEGORY.hash {
            TileKind::Wall
        } else if category_hash == sets::OBJECTS_OVERLAYS_CATEGORY.hash {
            TileKind::empty() // Drawn by the renderer only; never placed (see OBJECTS_OVERLAYS_CATEGORY).
        } else {
            panic!("Unknown Tile Category hash!");
        }
    }
}

// ----------------------------------------------
// TileFlags
// ----------------------------------------------

bitflags_with_display! {
    #[derive(Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct TileFlags: u32 {
        const Hidden             = 1 << 0;
        const Highlighted        = 1 << 1;
        const Invalidated        = 1 << 2;
        const OccludesTerrain    = 1 << 3;
        const BuildingRoadLink   = 1 << 4;
        const SettlersSpawnPoint = 1 << 5;
        const DirtRoadPlacement  = 1 << 6;
        const PavedRoadPlacement = 1 << 7;
        const RandomizePlacement = 1 << 8;

        // Debug flags:
        const DrawDebugInfo      = 1 << 9;
        const DrawDebugBounds    = 1 << 10;
        const DrawBlockerInfo    = 1 << 11;

        // Construction site (building::set_construction_tile_flags): drawn unfinished, at the
        // stage in the two stage bits (0 to 3).
        const UnderConstruction  = 1 << 12;
        const ConstructionStage0 = 1 << 13;
        const ConstructionStage1 = 1 << 14;

        // A house being renovated before an upgrade (HouseUpgradeState).
        const Renovating         = 1 << 15;

        // A building on fire (building::risks): drawn darkened, with flames over its cells.
        const Burning            = 1 << 16;

        // A sick house (building::risks): drawn with a sickly tint, a yellow cloth and incense
        // smoke over its cells.
        const Diseased           = 1 << 17;

        // A festival square during a festival's month (faith::festivals): drawn dressed for it.
        const Festive            = 1 << 18;

        // A terrain cell under the river's flood (crate::floods): drawn with silty water over it.
        const Flooded            = 1 << 19;

        // A dyke segment's preview (tile::road), as the two road kinds' above.
        const DykePlacement      = 1 << 20;

        // A canal segment's preview (tile::road), drawn with the water's shores.
        const CanalPlacement     = 1 << 21;

        // A canal no water reaches (crate::farms::irrigation): drawn dry.
        const DryCanal           = 1 << 22;

        // A wall segment's preview (tile::road), one per tier, as the roads' above.
        const PalisadePlacement  = 1 << 23;
        const RampartPlacement   = 1 << 24;
        const CityWallPlacement  = 1 << 25;

        // A wall piece battered below half its strength (crate::defence): drawn with cracks over it.
        const WallDamaged        = 1 << 26;

        // A gatehouse shut while raiders are near (crate::defence, decision Q5): its passage is no
        // road then, so nothing walks through it and raiders must break it.
        const GateClosed         = 1 << 27;

        // A bridge's and a moat's segment previews (tile::road, tile::bridge), as the roads' above.
        const BridgePlacement    = 1 << 28;
        const MoatPlacement      = 1 << 29;
    }
}

// ----------------------------------------------
// TileGameObjectHandle
// ----------------------------------------------

// Index into associated GameObject.
#[derive(Copy, Clone, Debug, Serialize, Deserialize)]
pub struct TileGameObjectHandle {
    // Index into SpawnPool.
    index: u32,
    // For buildings this holds the BuildingKind's bits (a u64 since defence's kinds: a save made
    // before holds a u32's, the same number), for Units the generation count.
    kind_or_generation: u64,
}

// The reserved value an invalid handle holds in both fields: u32::MAX, as saves before the kind
// widened to a u64 hold it (a building kind is a single bit, never this; a generation stays below).
const INVALID_HANDLE_KIND: u64 = u32::MAX as u64;

impl TileGameObjectHandle {
    #[inline]
    pub fn new_building(index: usize, kind: u64) -> Self {
        // Reserved value for invalid.
        debug_assert!(index < u32::MAX as usize);
        debug_assert!(kind.count_ones() == 1, "A building's handle holds one BuildingKind");
        Self { index: index.try_into().expect("Index cannot fit into u32!"), kind_or_generation: kind }
    }

    #[inline]
    pub fn new_unit(index: usize, generation: u32) -> Self {
        // Reserved value for invalid.
        debug_assert!(index < u32::MAX as usize);
        debug_assert!(generation < u32::MAX);
        Self { index: index.try_into().expect("Index cannot fit into u32!"), kind_or_generation: u64::from(generation) }
    }

    #[inline]
    pub fn new_prop(index: usize, generation: u32) -> Self {
        // Reserved value for invalid.
        debug_assert!(index < u32::MAX as usize);
        debug_assert!(generation < u32::MAX);
        Self { index: index.try_into().expect("Index cannot fit into u32!"), kind_or_generation: u64::from(generation) }
    }

    #[inline]
    pub const fn invalid() -> Self {
        Self { index: u32::MAX, kind_or_generation: INVALID_HANDLE_KIND }
    }

    #[inline]
    pub fn is_valid(self) -> bool {
        self.index < u32::MAX && self.kind_or_generation != INVALID_HANDLE_KIND
    }

    #[inline]
    pub fn index(self) -> usize {
        debug_assert!(self.index < u32::MAX);
        self.index as usize
    }

    #[inline]
    pub fn kind(self) -> u64 {
        debug_assert!(self.kind_or_generation != INVALID_HANDLE_KIND);
        self.kind_or_generation
    }

    #[inline]
    pub fn generation(self) -> u32 {
        debug_assert!(self.kind_or_generation < INVALID_HANDLE_KIND);
        self.kind_or_generation as u32
    }
}

impl Default for TileGameObjectHandle {
    #[inline]
    fn default() -> Self {
        TileGameObjectHandle::invalid()
    }
}

// ----------------------------------------------
// TileAnimState
// ----------------------------------------------

#[derive(Copy, Clone, Default, Serialize, Deserialize)]
struct TileAnimState {
    anim_set_index: u16,
    frame_index: u16,
    frame_play_time_secs: Seconds,
}

impl TileAnimState {
    const DEFAULT: Self = Self { anim_set_index: 0, frame_index: 0, frame_play_time_secs: 0.0 };
}

// ----------------------------------------------
// TileMapLayerPtr
// ----------------------------------------------

#[derive(Copy, Clone, Default)]
struct TileMapLayerPtr {
    opt_ptr: Option<RawPtr<TileMapLayer>>,
}

impl TileMapLayerPtr {
    #[inline]
    fn new(layer: &TileMapLayer) -> Self {
        Self { opt_ptr: Some(RawPtr::from_ref(layer)) }
    }

    #[inline]
    fn as_ref(&self) -> &TileMapLayer {
        self.opt_ptr.as_ref().expect("TileMapLayer reference is unset! Missing post_load()?")
    }

    #[inline]
    fn as_mut(&mut self) -> &mut TileMapLayer {
        self.opt_ptr.as_mut().expect("TileMapLayer reference is unset! Missing post_load()?")
    }
}

// ----------------------------------------------
// TileDefRef
// ----------------------------------------------

#[derive(Copy, Clone)]
enum TileDefRef {
    Ref(&'static TileDef),
    Handle(SerializableTileDefHandle),
}

impl TileDefRef {
    #[inline]
    fn new(def: &'static TileDef) -> Self {
        Self::Ref(def)
    }

    #[inline]
    fn as_ref(&self) -> &'static TileDef {
        match self {
            Self::Ref(def) => def,
            _ => panic!("TileDefRef does not hold a TileDef reference! Check deserialization/post_load()..."),
        }
    }

    #[inline]
    fn as_handle(&self) -> SerializableTileDefHandle {
        match self {
            Self::Handle(handle) => *handle,
            _ => panic!("TileDefRef does not hold a SerializableTileDefHandle! Check deserialization/post_load()..."),
        }
    }

    #[inline]
    fn post_load(&mut self) {
        let handle = self.as_handle();
        let def = TileSets::get()
            .serializable_handle_to_tile_def(handle)
            .expect("Invalid SerializableTileDefHandle! Check serialization code...");
        *self = Self::Ref(def);
    }
}

impl Serialize for TileDefRef {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let handle: SerializableTileDefHandle = match self {
            Self::Ref(def) => SerializableTileDefHandle::from_tile_def(def),
            Self::Handle(handle) => *handle,
        };

        // Serialize as handle and fix-up back to reference on post_load().
        handle.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for TileDefRef {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        // Always deserialize as handle. post_load() converts back to reference.
        let handle = SerializableTileDefHandle::deserialize(deserializer)?;
        Ok(TileDefRef::Handle(handle))
    }
}

// ----------------------------------------------
// Tile / TileArchetype
// ----------------------------------------------

// Tile is tied to the lifetime of the TileSets that owns the underlying
// TileDef. We also may keep a reference to the owning TileMapLayer inside
// TileArchetype for building blockers and objects.
#[derive(Serialize, Deserialize)]
pub struct Tile {
    kind: TileKind,
    flags: TileFlags,
    variation_index: TileVariationIndex,
    depth_sort_override: TileDepthSortOverride,
    self_index: TilePoolIndex,
    next_index: TilePoolIndex,
    archetype: TileArchetype,
}

#[enum_dispatch]
#[derive(Serialize, Deserialize)]
#[allow(clippy::enum_variant_names)]
enum TileArchetype {
    TerrainTile(TerrainTile),
    ObjectTile(ObjectTile),
    BlockerTile(BlockerTile),
}

// ----------------------------------------------
// TileBehavior
// ----------------------------------------------

// Common behavior for all Tile archetypes.
#[enum_dispatch(TileArchetype)]
trait TileBehavior {
    fn post_load(&mut self, layer: TileMapLayerPtr);

    fn set_flags(&mut self, current_flags: &mut TileFlags, new_flags: TileFlags, value: bool);
    fn set_base_cell(&mut self, cell: Cell);
    fn set_iso_coords_f32(&mut self, iso_coords: IsoPointF32);
    fn set_variation_index(&mut self, index: usize);

    fn game_object_handle(&self) -> TileGameObjectHandle;
    fn set_game_object_handle(&mut self, handle: TileGameObjectHandle);

    fn iso_coords_f32(&self) -> IsoPointF32;
    fn actual_base_cell(&self) -> Cell;
    fn cell_range(&self) -> CellRange;

    fn tile_def(&self) -> &'static TileDef;
    fn is_valid(&self) -> bool;

    // Animations:
    fn anim_state(&self) -> &TileAnimState;
    fn anim_state_mut(&mut self) -> &mut TileAnimState;
}

// ----------------------------------------------
// TerrainTile
// ----------------------------------------------

// NOTES:
//  - Terrain tiles do not store game object handles.
//  - Terrain tile are always 1x1.
//  - Terrain tile logical size is fixed (BASE_TILE_SIZE).
//  - Terrain tile draw size can be customized.
//  - No variations or animations.
//
#[derive(Copy, Clone, Serialize, Deserialize)]
struct TerrainTile {
    def: TileDefRef,

    // Terrain tiles always occupy a single cell (of BASE_TILE_SIZE size).
    cell: Cell,

    // Cached on construction.
    iso_coords_f32: IsoPointF32,
}

impl TerrainTile {
    fn new(cell: Cell, tile_def: &'static TileDef) -> Self {
        Self {
            def: TileDefRef::new(tile_def),
            cell,
            iso_coords_f32: IsoPointF32::from_integer_iso(coords::cell_to_iso(cell)),
        }
    }
}

impl TileBehavior for TerrainTile {
    #[inline]
    fn post_load(&mut self, _layer: TileMapLayerPtr) {
        debug_assert!(self.cell.is_valid());
        self.def.post_load();
    }

    #[inline]
    fn set_flags(&mut self, current_flags: &mut TileFlags, new_flags: TileFlags, value: bool) {
        current_flags.set(new_flags, value);
    }

    #[inline]
    fn set_base_cell(&mut self, cell: Cell) {
        self.cell = cell;
        self.iso_coords_f32 = IsoPointF32::from_integer_iso(coords::cell_to_iso(cell));
    }

    #[inline]
    fn set_iso_coords_f32(&mut self, iso_coords: IsoPointF32) {
        self.iso_coords_f32 = iso_coords;
    }

    #[inline]
    fn set_variation_index(&mut self, _index: usize) {}

    #[inline]
    fn game_object_handle(&self) -> TileGameObjectHandle {
        TileGameObjectHandle::invalid()
    }

    #[inline]
    fn set_game_object_handle(&mut self, _handle: TileGameObjectHandle) {}

    #[inline]
    fn iso_coords_f32(&self) -> IsoPointF32 {
        self.iso_coords_f32
    }

    #[inline]
    fn actual_base_cell(&self) -> Cell {
        self.cell
    }

    #[inline]
    fn cell_range(&self) -> CellRange {
        CellRange::new(self.cell, self.cell)
    }

    #[inline]
    fn tile_def(&self) -> &'static TileDef {
        self.def.as_ref()
    }

    #[inline]
    fn is_valid(&self) -> bool {
        self.cell.is_valid() && self.def.as_ref().is_valid()
    }

    // No support for animations on Terrain.
    #[inline]
    fn anim_state(&self) -> &TileAnimState {
        // Return a valid dummy value for Tile::anim_set_index(),
        // Tile::anim_frame_index(), etc that has all fields set to defaults.
        &TileAnimState::DEFAULT
    }

    #[inline]
    fn anim_state_mut(&mut self) -> &mut TileAnimState {
        // This is method is only called from Tile::update_anim() and
        // Tile::set_anim_set_index(), so should never be used for Terrain.
        unimplemented!("Terrain Tiles are not animated! Do not call this on a Terrain Tile.");
    }
}

// ----------------------------------------------
// ObjectTile
// ----------------------------------------------

#[derive(Copy, Clone, Serialize, Deserialize)]
struct ObjectTile {
    def: TileDefRef,

    // Owning layer so we can propagate flags from a building to all of its blocker tiles.
    // SAFETY: This ref will always be valid as long as the Tile instance is, since the Tile
    // belongs to its parent layer.
    #[serde(skip)]
    layer: TileMapLayerPtr,

    // Buildings can occupy multiple cells. `cell_range.start` is the start or "base" cell.
    cell_range: CellRange,
    game_object_handle: TileGameObjectHandle,
    anim_state: TileAnimState,

    // Cached on construction.
    iso_coords_f32: IsoPointF32,
}

impl ObjectTile {
    fn new(cell: Cell, tile_def: &'static TileDef, layer: &TileMapLayer) -> Self {
        Self {
            def: TileDefRef::new(tile_def),
            layer: TileMapLayerPtr::new(layer),
            cell_range: tile_def.cell_range(cell),
            game_object_handle: TileGameObjectHandle::default(),
            anim_state: TileAnimState::default(),
            iso_coords_f32: calc_object_iso_coords(tile_def.kind(), cell, tile_def.logical_size, tile_def.draw_size),
        }
    }
}

impl TileBehavior for ObjectTile {
    #[inline]
    fn post_load(&mut self, layer: TileMapLayerPtr) {
        debug_assert!(self.cell_range.is_valid());
        self.def.post_load();
        self.layer = layer;
    }

    #[inline]
    fn set_flags(&mut self, _current_flags: &mut TileFlags, new_flags: TileFlags, value: bool) {
        let layer = self.layer.as_mut();

        // Propagate flags to any child blockers in its cell range (including self).
        for cell in &self.cell_range {
            let next_tile_index = {
                let tile = layer.tile_mut(cell);
                tile.flags.set(new_flags, value);
                tile.next_index
            };

            layer.visit_next_tiles_mut(next_tile_index, |next_tile| next_tile.flags.set(new_flags, value));
        }
    }

    #[inline]
    fn set_base_cell(&mut self, cell: Cell) {
        let def = self.def.as_ref();
        self.cell_range = def.cell_range(cell);
        self.iso_coords_f32 = calc_object_iso_coords(def.kind(), cell, def.logical_size, def.draw_size);
    }

    #[inline]
    fn set_iso_coords_f32(&mut self, iso_coords: IsoPointF32) {
        self.iso_coords_f32 = iso_coords;
    }

    #[inline]
    fn set_variation_index(&mut self, _index: usize) {}

    #[inline]
    fn game_object_handle(&self) -> TileGameObjectHandle {
        self.game_object_handle
    }

    #[inline]
    fn set_game_object_handle(&mut self, handle: TileGameObjectHandle) {
        self.game_object_handle = handle;
    }

    #[inline]
    fn iso_coords_f32(&self) -> IsoPointF32 {
        self.iso_coords_f32
    }

    #[inline]
    fn actual_base_cell(&self) -> Cell {
        self.cell_range.start
    }

    #[inline]
    fn cell_range(&self) -> CellRange {
        self.cell_range
    }

    #[inline]
    fn tile_def(&self) -> &'static TileDef {
        self.def.as_ref()
    }

    #[inline]
    fn is_valid(&self) -> bool {
        self.cell_range.is_valid() && self.def.as_ref().is_valid()
    }

    // Animations:
    #[inline]
    fn anim_state(&self) -> &TileAnimState {
        &self.anim_state
    }

    #[inline]
    fn anim_state_mut(&mut self) -> &mut TileAnimState {
        &mut self.anim_state
    }
}

// Where a walker stands in continuous cell space (its cell's centre at whole numbers), from the
// position its navigation set (calc_unit_iso_coords, blended between cells).
pub fn unit_position(tile: &Tile) -> coords::CellF32 {
    let draw_size = tile.draw_size();
    let mut iso = tile.iso_coords_f32();
    iso.0.x -= (HALF_BASE_TILE_WIDTH_I32 - (draw_size.width / 2)) as f32;
    iso.0.y += (draw_size.height - HALF_BASE_TILE_HEIGHT_I32) as f32;
    coords::iso_to_cell_f32(iso)
}

#[inline]
pub fn calc_unit_iso_coords(base_cell: Cell, draw_size: Size) -> IsoPointF32 {
    calc_object_iso_coords(TileKind::Unit, base_cell, BASE_TILE_SIZE_I32, draw_size)
}

#[inline]
pub fn calc_object_iso_coords(kind: TileKind, base_cell: Cell, logical_size: Size, draw_size: Size) -> IsoPointF32 {
    // Convert the anchor (bottom tile for buildings) to isometric coordinates:
    let mut tile_iso_coords = coords::cell_to_iso(base_cell);

    if kind.intersects(TileKind::Building | TileKind::Field | TileKind::Wall) {
        // Center the sprite horizontally:
        tile_iso_coords.x += HALF_BASE_TILE_WIDTH_I32 - (logical_size.width / 2);

        // Vertical offset: move up the full sprite height *minus* 1 tile's height.
        // Since the anchor is the bottom tile, and cell_to_iso gives us the *bottom*,
        // we must offset up by (image_height - one_tile_height).
        tile_iso_coords.y -= draw_size.height - BASE_TILE_HEIGHT_I32;
    } else if kind.intersects(TileKind::Unit) {
        // Adjust to center the unit sprite to the tile:
        tile_iso_coords.x += HALF_BASE_TILE_WIDTH_I32 - (draw_size.width / 2);
        tile_iso_coords.y -= draw_size.height - HALF_BASE_TILE_HEIGHT_I32;
    } else if kind.intersects(TileKind::Rocks | TileKind::Vegetation) {
        // Adjust to center the prop sprite to the tile:
        tile_iso_coords.x += HALF_BASE_TILE_WIDTH_I32 - (draw_size.width / 2);
        tile_iso_coords.y -= draw_size.height - HALF_BASE_TILE_HEIGHT_I32 - (BASE_TILE_HEIGHT_I32 / 4);
    }

    IsoPointF32::from_integer_iso(tile_iso_coords)
}

// ----------------------------------------------
// BlockerTile
// ----------------------------------------------

// Buildings have an origin tile and zero or more associated Blocker Tiles
// if they occupy multiple tiles.
//
// For instance, a 2x2 house tile `H` will have the house at its origin
// cell, and 3 other blocker tiles `B` that backreference the house tile.
//  +---+---+
//  | B | B |
//  +---+---+
//  | B | H | <-- origin tile, AKA base tile
//  +---+---+
//
#[derive(Copy, Clone, Serialize, Deserialize)]
struct BlockerTile {
    // Weak reference to owning map layer so we can seamlessly resolve blockers into buildings.
    // SAFETY: This ref will always be valid as long as the Tile instance is, since the Tile
    // belongs to its parent layer.
    #[serde(skip)]
    layer: TileMapLayerPtr,

    // Building blocker tiles occupy a single cell and have a backreference to the owner start
    // cell. `owner_cell` must be always valid.
    cell: Cell,
    owner_cell: Cell,
}

impl BlockerTile {
    fn new(blocker_cell: Cell, owner_cell: Cell, layer: &TileMapLayer) -> Self {
        Self { layer: TileMapLayerPtr::new(layer), cell: blocker_cell, owner_cell }
    }

    #[inline]
    fn owner(&self) -> &Tile {
        let layer = self.layer.as_ref();
        layer.find_blocker_owner(self.owner_cell)
    }

    #[inline]
    fn owner_mut(&mut self) -> &mut Tile {
        let layer = self.layer.as_mut();
        layer.find_blocker_owner_mut(self.owner_cell)
    }
}

impl TileBehavior for BlockerTile {
    #[inline]
    fn post_load(&mut self, layer: TileMapLayerPtr) {
        debug_assert!(self.cell.is_valid());
        debug_assert!(self.owner_cell.is_valid());
        self.layer = layer;
    }

    #[inline]
    fn set_flags(&mut self, _current_flags: &mut TileFlags, new_flags: TileFlags, value: bool) {
        // Propagate back to owner tile:
        self.owner_mut().set_flags(new_flags, value);
    }

    #[inline]
    fn set_base_cell(&mut self, _cell: Cell) {
        unimplemented!("Not implemented for BlockerTile!");
    }

    #[inline]
    fn set_iso_coords_f32(&mut self, _iso_coords: IsoPointF32) {
        unimplemented!("Not implemented for BlockerTile!");
    }

    #[inline]
    fn set_variation_index(&mut self, index: usize) {
        // Propagate back to owner tile:
        self.owner_mut().set_variation_index(index);
    }

    #[inline]
    fn game_object_handle(&self) -> TileGameObjectHandle {
        self.owner().game_object_handle()
    }

    #[inline]
    fn set_game_object_handle(&mut self, handle: TileGameObjectHandle) {
        self.owner_mut().set_game_object_handle(handle);
    }

    #[inline]
    fn iso_coords_f32(&self) -> IsoPointF32 {
        self.owner().iso_coords_f32()
    }

    #[inline]
    fn actual_base_cell(&self) -> Cell {
        self.cell
    }

    #[inline]
    fn cell_range(&self) -> CellRange {
        self.owner().cell_range()
    }

    #[inline]
    fn tile_def(&self) -> &'static TileDef {
        self.owner().tile_def()
    }

    #[inline]
    fn is_valid(&self) -> bool {
        self.cell.is_valid() && self.owner_cell.is_valid() && self.owner().is_valid()
    }

    // Animations:
    #[inline]
    fn anim_state(&self) -> &TileAnimState {
        self.owner().anim_state()
    }

    #[inline]
    fn anim_state_mut(&mut self) -> &mut TileAnimState {
        self.owner_mut().anim_state_mut()
    }
}

// ----------------------------------------------
// Tile impl
// ----------------------------------------------

impl Tile {
    fn new(cell: Cell, index: TilePoolIndex, tile_def: &'static TileDef, layer: &TileMapLayer) -> Self {
        let archetype = match layer.kind() {
            TileMapLayerKind::Terrain => {
                debug_assert!(tile_def.kind() == TileKind::Terrain); // Only Terrain.
                let terrain = TerrainTile::new(cell, tile_def);
                TileArchetype::from(terrain)
            }
            TileMapLayerKind::Objects => {
                debug_assert!(tile_def.kind().intersects(TileKind::Object)); // Object | Building, Prop, etc...
                let object = ObjectTile::new(cell, tile_def, layer);
                TileArchetype::from(object)
            }
        };

        Self {
            kind: tile_def.kind(),
            flags: tile_def.flags(),
            variation_index: 0,
            depth_sort_override: TileDepthSortOverride::default(),
            self_index: index,
            next_index: TilePoolIndex::invalid(),
            archetype,
        }
    }

    fn new_blocker(
        blocker_cell: Cell,
        index: TilePoolIndex,
        owner_cell: Cell,
        owner_kind: TileKind,
        owner_flags: TileFlags,
        layer: &TileMapLayer,
    ) -> Self {
        debug_assert!(owner_kind == TileKind::Object | TileKind::Building);
        Self {
            kind: TileKind::Object | TileKind::Blocker,
            flags: owner_flags,
            variation_index: 0,                                    // unused
            depth_sort_override: TileDepthSortOverride::default(), // unused
            self_index: index,
            next_index: TilePoolIndex::invalid(),
            archetype: TileArchetype::from(BlockerTile::new(blocker_cell, owner_cell, layer)),
        }
    }

    #[inline]
    fn set_flags(&mut self, new_flags: TileFlags, value: bool) {
        self.archetype.set_flags(&mut self.flags, new_flags, value);
        debug_assert!(self.has_flags(new_flags) == value);
    }

    #[inline]
    pub fn has_flags(&self, flags: TileFlags) -> bool {
        self.flags.intersects(flags)
    }

    #[inline]
    pub fn flags(&self) -> TileFlags {
        self.flags
    }

    #[inline]
    pub fn index(&self) -> TilePoolIndex {
        self.self_index
    }

    #[inline]
    pub fn is(&self, kinds: TileKind) -> bool {
        self.kind.intersects(kinds)
    }

    #[inline]
    pub fn is_valid(&self) -> bool {
        !self.kind.is_empty() && self.archetype.is_valid() && self.self_index.is_valid()
    }

    #[inline]
    pub fn kind(&self) -> TileKind {
        self.kind
    }

    #[inline]
    pub fn layer_kind(&self) -> TileMapLayerKind {
        TileMapLayerKind::from_tile_kind(self.kind)
    }

    #[inline]
    pub fn game_object_handle(&self) -> TileGameObjectHandle {
        self.archetype.game_object_handle()
    }

    #[inline]
    pub fn set_game_object_handle(&mut self, handle: TileGameObjectHandle) {
        self.archetype.set_game_object_handle(handle);
    }

    #[inline]
    pub fn tile_def(&self) -> &'static TileDef {
        self.archetype.tile_def()
    }

    #[inline]
    pub fn path_kind(&self) -> PathNodeKind {
        let mut path_kind = self.tile_def().path_kind;

        path_kind.set(PathNodeKind::BuildingRoadLink, self.has_flags(TileFlags::BuildingRoadLink));
        path_kind.set(PathNodeKind::SettlersSpawnPoint, self.has_flags(TileFlags::SettlersSpawnPoint));

        path_kind.set(PathNodeKind::Building, self.is(TileKind::Building | TileKind::Blocker));
        path_kind.set(PathNodeKind::Rocks, self.is(TileKind::Rocks));
        path_kind.set(PathNodeKind::Vegetation, self.is(TileKind::Vegetation));
        path_kind.set(PathNodeKind::Field, self.is(TileKind::Field));
        path_kind.set(PathNodeKind::Wall, self.is(TileKind::Wall));
        if self.has_flags(TileFlags::GateClosed) {
            path_kind.remove(PathNodeKind::Road);
        }

        path_kind
    }

    #[inline]
    pub fn is_harvestable_prop(&self) -> bool {
        self.is(TileKind::Prop) && self.tile_def().is_harvestable_prop()
    }

    #[inline]
    pub fn name(&self) -> &'static str {
        &self.tile_def().name
    }

    #[inline]
    pub fn logical_size(&self) -> Size {
        self.tile_def().logical_size
    }

    #[inline]
    pub fn draw_size(&self) -> Size {
        self.tile_def().draw_size
    }

    #[inline]
    pub fn size_in_cells(&self) -> Size {
        self.tile_def().size_in_cells()
    }

    #[inline]
    pub fn tint_color(&self) -> Color {
        self.tile_def().color
    }

    #[inline]
    pub fn occupies_multiple_cells(&self) -> bool {
        self.tile_def().occupies_multiple_cells()
    }

    #[inline]
    pub fn depth_sort_override(&self) -> TileDepthSortOverride {
        self.depth_sort_override
    }

    #[inline]
    pub fn set_depth_sort_override(&mut self, depth_sort_override: TileDepthSortOverride) {
        self.depth_sort_override = depth_sort_override;
    }

    #[inline]
    pub fn iso_coords(&self) -> IsoPoint {
        let coords_f32 = self.iso_coords_f32();
        coords_f32.to_integer_iso()
    }

    #[inline]
    pub fn iso_coords_f32(&self) -> IsoPointF32 {
        self.archetype.iso_coords_f32()
    }

    #[inline]
    pub fn set_iso_coords(&mut self, iso_coords: IsoPoint) {
        let coords_f32 = IsoPointF32::from_integer_iso(iso_coords);
        self.set_iso_coords_f32(coords_f32);
    }

    #[inline]
    pub fn set_iso_coords_f32(&mut self, iso_coords: IsoPointF32) {
        // Native internal format is f32.
        self.archetype.set_iso_coords_f32(iso_coords);
    }

    #[inline]
    pub fn screen_rect(&self, transform: WorldToScreenTransform, apply_variation_offset: bool) -> Rect {
        let draw_size = self.draw_size();
        let mut iso_position = self.iso_coords_f32();
        if apply_variation_offset {
            iso_position.0 += self.variation_offset();
        }
        coords::iso_to_screen_rect_f32(iso_position, draw_size, transform)
    }

    #[inline]
    pub fn is_stacked(&self) -> bool {
        self.next_index != INVALID_TILE_INDEX
    }

    // Base cell without resolving blocker tiles into their owner cell.
    #[inline]
    pub fn actual_base_cell(&self) -> Cell {
        self.archetype.actual_base_cell()
    }

    #[inline]
    pub fn base_cell(&self) -> Cell {
        self.cell_range().start
    }

    #[inline]
    pub fn cell_range(&self) -> CellRange {
        self.archetype.cell_range()
    }

    #[inline]
    pub fn for_each_cell<F>(&self, reverse: bool, mut visitor_fn: F)
    where
        F: FnMut(Cell),
    {
        if reverse {
            for cell in self.cell_range().iter_rev() {
                visitor_fn(cell);
            }
        } else {
            for cell in &self.cell_range() {
                visitor_fn(cell);
            }
        }
    }

    pub fn is_screen_point_inside_base_cell(&self, screen_point: Vec2, transform: WorldToScreenTransform) -> bool {
        let cell = self.actual_base_cell();
        let tile_size = self.logical_size();
        coords::is_screen_point_inside_cell(screen_point, cell, tile_size, transform)
    }

    pub fn category_name(&self) -> &'static str {
        TileSets::get().find_category_for_tile_def(self.tile_def()).map_or("<none>", |cat| &cat.name)
    }

    pub fn try_get_editable_tile_def(&self) -> Option<&'static mut TileDef> {
        TileSets::get().try_get_editable_tile_def(self.tile_def())
    }

    pub fn icon_sprite(&self) -> TileIconSprite {
        self.tile_def().icon_sprite(self.variation_index())
    }

    // ----------------------
    // Variations:
    // ----------------------

    #[inline]
    pub fn has_variations(&self) -> bool {
        self.tile_def().has_variations()
    }

    #[inline]
    pub fn variation_count(&self) -> usize {
        self.tile_def().variations.len()
    }

    #[inline]
    pub fn variation_name(&self) -> &'static str {
        self.tile_def().variation_name(self.variation_index())
    }

    #[inline]
    pub fn variation_offset(&self) -> Vec2 {
        let tile_def = self.tile_def();
        let variation_index = self.variation_index();
        if variation_index < tile_def.variations.len() {
            let variation = &tile_def.variations[variation_index];
            variation.iso_offset
        } else {
            Vec2::zero()
        }
    }

    #[inline]
    pub fn variation_index(&self) -> usize {
        self.variation_index.into()
    }

    #[inline]
    pub fn set_variation_index(&mut self, index: usize) {
        self.variation_index =
            index.min(self.variation_count() - 1).try_into().expect("Value cannot fit into a TileVariationIndex!");

        // Propagate to owner tile in case this is a blocker.
        self.archetype.set_variation_index(self.variation_index());
    }

    #[inline]
    pub fn set_random_variation_index<R: Rng>(&mut self, rng: &mut R) {
        let variation_count = self.variation_count();
        if variation_count > 1 {
            let rand_variation_index = rng.random_range(0..variation_count);
            self.set_variation_index(rand_variation_index);
        }
    }

    // ----------------------
    // Animations:
    // ----------------------

    #[inline]
    pub fn has_animations(&self) -> bool {
        let anim_set_index = self.anim_set_index();
        let variation_index = self.variation_index();

        if let Some(anim_set) = self.tile_def().anim_set_by_index(variation_index, anim_set_index)
            && anim_set.frames.len() > 1
        {
            return true;
        }

        false
    }

    #[inline]
    pub fn anim_sets_count(&self) -> usize {
        self.tile_def().anim_sets_count(self.variation_index())
    }

    #[inline]
    pub fn anim_set_name(&self) -> &'static str {
        self.tile_def().anim_set_name(self.variation_index(), self.anim_set_index())
    }

    #[inline]
    pub fn anim_set(&self) -> &TileAnimSet {
        self.tile_def().anim_set_by_index(self.variation_index(), self.anim_set_index()).unwrap()
    }

    #[inline]
    pub fn anim_frames_count(&self) -> usize {
        self.tile_def().anim_frames_count(self.variation_index(), self.anim_set_index())
    }

    #[inline]
    pub fn set_anim_set_index(&mut self, index: usize) {
        let max_index = self.anim_sets_count() - 1;
        let anim_state = self.anim_state_mut();
        let new_anim_set_index: u16 = index.min(max_index).try_into().expect("Anim Set index must be <= u16::MAX!");
        if new_anim_set_index != anim_state.anim_set_index {
            anim_state.anim_set_index = new_anim_set_index;
            anim_state.frame_index = 0;
            anim_state.frame_play_time_secs = 0.0;
        }
    }

    #[inline]
    pub fn anim_set_index(&self) -> usize {
        self.anim_state().anim_set_index as usize
    }

    // Plays the current anim set again from its first frame (an archer's shot, each arrow).
    pub fn restart_anim(&mut self) {
        let anim_state = self.anim_state_mut();
        anim_state.frame_index = 0;
        anim_state.frame_play_time_secs = 0.0;
    }

    #[inline]
    pub fn anim_frame_index(&self) -> usize {
        self.anim_state().frame_index as usize
    }

    #[inline]
    pub fn anim_frame_play_time_secs(&self) -> f32 {
        self.anim_state().frame_play_time_secs
    }

    #[inline]
    pub fn anim_frame_tex_info(&self) -> Option<&'static TileTexInfo> {
        let anim_set_index = self.anim_set_index();
        let variation_index = self.variation_index();

        if let Some(anim_set) = self.tile_def().anim_set_by_index(variation_index, anim_set_index) {
            let anim_frame_index = self.anim_frame_index();
            if anim_frame_index < anim_set.frames.len() {
                return Some(&anim_set.frames[anim_frame_index].tex_info);
            }
        }

        None
    }

    #[inline]
    fn update_anim(&mut self, delta_time_secs: Seconds) {
        if !self.is_animated_archetype() {
            return; // Not animated.
        }

        let def = self.tile_def();
        let anim_set_index = self.anim_set_index();
        let variation_index = self.variation_index();

        if let Some(anim_set) = def.anim_set_by_index(variation_index, anim_set_index) {
            if anim_set.frames.len() <= 1 {
                // Single frame sprite, nothing to update.
                return;
            }

            let anim_state = self.anim_state_mut();
            anim_state.frame_play_time_secs += delta_time_secs;

            if anim_state.frame_play_time_secs >= anim_set.frame_duration_secs() {
                if (anim_state.frame_index as usize) < anim_set.frames.len() - 1 {
                    // Move to next frame.
                    anim_state.frame_index += 1;
                } else {
                    // Played the whole anim.
                    if anim_set.looping {
                        anim_state.frame_index = 0;
                    }
                }
                // Reset the clock.
                anim_state.frame_play_time_secs = 0.0;
            }
        }
    }

    // ----------------------
    // Internal helpers:
    // ----------------------

    // Update cached states when the underlying TileDef is edited.
    #[inline]
    fn on_tile_def_edited(&mut self) {
        // Re-setting the base cell takes care of updating cached iso coords.
        let base_cell = self.base_cell();
        self.archetype.set_base_cell(base_cell);
    }

    #[inline]
    fn is_animated_archetype(&self) -> bool {
        !self.is(TileKind::Terrain | TileKind::Blocker)
    }

    #[inline]
    fn anim_state(&self) -> &TileAnimState {
        self.archetype.anim_state()
    }

    #[inline]
    fn anim_state_mut(&mut self) -> &mut TileAnimState {
        self.archetype.anim_state_mut()
    }

    #[inline]
    fn set_base_cell(&mut self, cell: Cell) {
        // We would have to update all blocker cells here and point its owner cell back to the new cell.
        assert!(!self.occupies_multiple_cells(), "This does not support multi-cell tiles yet!");

        // This will also update the cached iso coords in the archetype.
        self.archetype.set_base_cell(cell);
    }

    #[inline]
    fn post_load(&mut self, layer: TileMapLayerPtr) {
        debug_assert!(!self.kind.is_empty());
        self.archetype.post_load(layer);
    }
}

// ----------------------------------------------
// TileMapLayerKind
// ----------------------------------------------

#[repr(u8)]
#[derive(
    Copy, Clone, PartialEq, Eq, Display, EnumCount, EnumIter, EnumProperty, TryFromPrimitive, Serialize, Deserialize,
)]
pub enum TileMapLayerKind {
    #[strum(props(AssetsPath = "tiles/terrain", Name = "terrain"))]
    Terrain,

    #[strum(props(AssetsPath = "tiles/objects", Name = "objects"))]
    Objects,
}

pub const TILE_MAP_LAYER_COUNT: usize = TileMapLayerKind::COUNT;

impl TileMapLayerKind {
    #[inline]
    pub fn assets_path(self) -> PathRef<'static> {
        PathRef::from_str(self.get_str("AssetsPath").unwrap())
    }

    #[inline]
    pub fn lowercase_name(self) -> &'static str {
        self.get_str("Name").unwrap()
    }

    #[inline]
    pub fn from_tile_kind(tile_kind: TileKind) -> Self {
        if tile_kind.intersects(TileKind::Terrain) {
            TileMapLayerKind::Terrain
        } else if tile_kind.intersects(TileKind::Object) {
            TileMapLayerKind::Objects
        } else {
            panic!("Unknown TileKind!");
        }
    }

    #[inline]
    pub fn to_tile_archetype_kind(self) -> TileKind {
        match self {
            TileMapLayerKind::Terrain => TileKind::Terrain,
            TileMapLayerKind::Objects => TileKind::Object,
        }
    }
}

// ----------------------------------------------
// TileMapLayerRefs / TileMapLayerMutRefs
// ----------------------------------------------

// These are bound to the TileMap's lifetime (which in turn is bound to the TileSets).
#[derive(Copy, Clone)]
pub struct TileMapLayerRefs {
    ptrs: [RawPtr<TileMapLayer>; TILE_MAP_LAYER_COUNT],
}

#[derive(Copy, Clone)]
pub struct TileMapLayerMutRefs {
    ptrs: [RawPtr<TileMapLayer>; TILE_MAP_LAYER_COUNT],
}

impl TileMapLayerRefs {
    #[inline(always)]
    pub fn get(&self, kind: TileMapLayerKind) -> &TileMapLayer {
        self.ptrs[kind as usize].as_ref()
    }

    #[inline]
    pub fn has_tile(&self, cell: Cell, tile_kinds: TileKind) -> bool {
        self.get(tile_kinds.layer_kind()).has_tile(cell, tile_kinds)
    }

    #[inline]
    pub fn find_tile(&self, cell: Cell, tile_kinds: TileKind) -> Option<&Tile> {
        self.get(tile_kinds.layer_kind()).find_tile(cell, tile_kinds)
    }

    #[inline]
    pub fn is_cell_within_bounds(&self, cell: Cell) -> bool {
        // Both layers share the same size, so checking either is sufficient.
        self.get(TileMapLayerKind::Terrain).is_cell_within_bounds(cell)
    }

    #[inline]
    pub fn for_each_tile<F>(&self, tile_kinds: TileKind, mut visitor_fn: F)
    where
        F: FnMut(TileMapLayerRefs, &Tile),
    {
        let layers = *self;
        self.get(tile_kinds.layer_kind()).for_each_tile(tile_kinds, |tile| {
            visitor_fn(layers, tile);
        });
    }
}

impl TileMapLayerMutRefs {
    #[inline(always)]
    pub fn get(&mut self, kind: TileMapLayerKind) -> &mut TileMapLayer {
        self.ptrs[kind as usize].as_mut()
    }

    // Mutable -> immutable conversion.
    #[inline]
    pub fn to_refs(self) -> TileMapLayerRefs {
        TileMapLayerRefs { ptrs: self.ptrs }
    }
}

// ----------------------------------------------
// TilePoolIndex
// ----------------------------------------------

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)] // Serialized as a newtype/tuple.
pub struct TilePoolIndex {
    value: u32,
}

impl TilePoolIndex {
    #[inline]
    fn new(index: usize) -> Self {
        debug_assert!(index < u32::MAX as usize);
        Self { value: index.try_into().expect("Index cannot fit into u32!") }
    }

    #[inline]
    const fn invalid() -> Self {
        Self { value: u32::MAX }
    }

    #[inline]
    pub fn is_valid(self) -> bool {
        self.value < u32::MAX
    }

    #[inline(always)]
    fn as_usize(self) -> usize {
        debug_assert!(self.is_valid());
        self.value as usize
    }
}

impl std::fmt::Display for TilePoolIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if self.is_valid() { write!(f, "[{}]", self.value) } else { write!(f, "[invalid]") }
    }
}

impl Default for TilePoolIndex {
    #[inline]
    fn default() -> Self {
        TilePoolIndex::invalid()
    }
}

const INVALID_TILE_INDEX: TilePoolIndex = TilePoolIndex::invalid();

#[derive(Copy, Clone)]
#[repr(transparent)]
struct CellIndex(usize);

impl CellIndex {
    #[inline(always)]
    fn as_usize(self) -> usize {
        self.0
    }
}

// ----------------------------------------------
// TilePool
// ----------------------------------------------

#[derive(Serialize, Deserialize)]
struct TilePool {
    layer_kind: TileMapLayerKind,
    layer_size_in_cells: Size,

    // WxH tiles, INVALID_TILE_INDEX if empty. Idx to 1st tile in the tiles Slab pool.
    cell_to_slab_idx: Vec<TilePoolIndex>,
    slab: Slab<Tile>,
}

impl TilePool {
    fn new(layer_kind: TileMapLayerKind, size_in_cells: Size) -> Self {
        debug_assert!(size_in_cells.is_valid());
        let tile_count = (size_in_cells.width * size_in_cells.height) as usize;

        Self {
            layer_kind,
            layer_size_in_cells: size_in_cells,
            cell_to_slab_idx: vec![INVALID_TILE_INDEX; tile_count],
            slab: Slab::new(),
        }
    }

    #[inline(always)]
    fn is_cell_within_bounds(&self, cell: Cell) -> bool {
        !((cell.x < 0 || cell.x >= self.layer_size_in_cells.width)
            || (cell.y < 0 || cell.y >= self.layer_size_in_cells.height))
    }

    #[inline(always)]
    fn cell_to_index(&self, cell: Cell) -> CellIndex {
        let cell_index = cell.x + (cell.y * self.layer_size_in_cells.width);
        CellIndex(cell_index as usize)
    }

    #[inline(always)]
    fn cell_index_to_slab(&self, cell_index: CellIndex) -> TilePoolIndex {
        self.cell_to_slab_idx[cell_index.as_usize()]
    }

    #[inline]
    fn try_get_tile(&self, cell: Cell) -> Option<&Tile> {
        if !self.is_cell_within_bounds(cell) {
            return None;
        }

        let cell_index = self.cell_to_index(cell);
        let slab_index = self.cell_index_to_slab(cell_index);

        if slab_index == INVALID_TILE_INDEX {
            return None; // empty cell.
        }

        let tile = self.tile_at_index(slab_index);
        debug_assert!(tile.actual_base_cell() == cell);
        Some(tile)
    }

    #[inline]
    fn try_get_tile_mut(&mut self, cell: Cell) -> Option<&mut Tile> {
        if !self.is_cell_within_bounds(cell) {
            return None;
        }

        let cell_index = self.cell_to_index(cell);
        let slab_index = self.cell_index_to_slab(cell_index);

        if slab_index == INVALID_TILE_INDEX {
            return None; // empty cell.
        }

        let tile_mut = self.tile_at_index_mut(slab_index);
        debug_assert!(tile_mut.actual_base_cell() == cell);
        Some(tile_mut)
    }

    #[inline]
    fn tile_at_index(&self, index: TilePoolIndex) -> &Tile {
        let tile = &self.slab[index.as_usize()];
        debug_assert!(tile.layer_kind() == self.layer_kind);
        tile
    }

    #[inline]
    fn tile_at_index_mut(&mut self, index: TilePoolIndex) -> &mut Tile {
        let tile = &mut self.slab[index.as_usize()];
        debug_assert!(tile.layer_kind() == self.layer_kind);
        tile
    }

    #[inline]
    fn next_index(&self) -> TilePoolIndex {
        TilePoolIndex::new(self.slab.vacant_key())
    }

    fn insert_tile(&mut self, cell: Cell, new_tile: Tile, allow_stacking: bool) -> bool {
        if !self.is_cell_within_bounds(cell) {
            return false;
        }

        let cell_index = self.cell_to_index(cell);
        let mut slab_index = self.cell_index_to_slab(cell_index);

        if slab_index == INVALID_TILE_INDEX {
            // Empty cell; allocate new tile.
            slab_index = TilePoolIndex::new(self.slab.insert(new_tile));
            self.cell_to_slab_idx[cell_index.as_usize()] = slab_index;
        } else {
            // Cell is already occupied.
            // Append to the head of the linked list if we allow stacking tiles, fail
            // otherwise.
            if allow_stacking {
                let new_tile_index = TilePoolIndex::new(self.slab.insert(new_tile));
                self.cell_to_slab_idx[cell_index.as_usize()] = new_tile_index;

                let new_tile = self.tile_at_index_mut(new_tile_index);
                new_tile.next_index = slab_index;
                return true;
            }

            return false;
        }

        true
    }

    fn remove_tile(&mut self, cell: Cell) -> bool {
        if !self.is_cell_within_bounds(cell) {
            return false;
        }

        let cell_index = self.cell_to_index(cell);
        let mut slab_index = self.cell_index_to_slab(cell_index);

        if slab_index == INVALID_TILE_INDEX {
            // Empty cell; do nothing.
            return false;
        }

        // Remove all tiles in this cell.
        while slab_index != INVALID_TILE_INDEX {
            let next_index = self.tile_at_index(slab_index).next_index;
            self.slab.remove(slab_index.as_usize());
            slab_index = next_index;
        }

        self.cell_to_slab_idx[cell_index.as_usize()] = INVALID_TILE_INDEX;

        true
    }

    fn remove_tile_by_index(&mut self, index_to_remove: TilePoolIndex, cell: Cell) -> bool {
        if index_to_remove == INVALID_TILE_INDEX || !self.is_cell_within_bounds(cell) {
            return false;
        }

        let cell_index = self.cell_to_index(cell);
        let slab_index = self.cell_index_to_slab(cell_index);

        if slab_index == INVALID_TILE_INDEX {
            // Empty cell; do nothing.
            return false;
        }

        // Find tile in the chained stack and remove it:
        let mut curr_tile_index = slab_index;
        let mut prev_tile_index = INVALID_TILE_INDEX;
        let mut found_tile = false;

        while curr_tile_index != INVALID_TILE_INDEX {
            if curr_tile_index == index_to_remove {
                if prev_tile_index == INVALID_TILE_INDEX {
                    // list head
                    self.cell_to_slab_idx[cell_index.as_usize()] = self.slab[curr_tile_index.as_usize()].next_index;
                } else {
                    // middle
                    self.slab[prev_tile_index.as_usize()].next_index = self.slab[curr_tile_index.as_usize()].next_index;
                }

                debug_assert!(self.slab[curr_tile_index.as_usize()].self_index == curr_tile_index);
                self.slab[curr_tile_index.as_usize()].self_index = INVALID_TILE_INDEX;
                self.slab[curr_tile_index.as_usize()].next_index = INVALID_TILE_INDEX;
                self.slab.remove(curr_tile_index.as_usize());
                found_tile = true;
                break;
            }

            prev_tile_index = curr_tile_index;
            curr_tile_index = self.slab[curr_tile_index.as_usize()].next_index;
        }

        debug_assert!(found_tile);
        found_tile
    }
}

// ----------------------------------------------
// TileMapLayer
// ----------------------------------------------

#[derive(Serialize, Deserialize)]
pub struct TileMapLayer {
    pool: TilePool,
}

impl TileMapLayer {
    fn new(
        layer_kind: TileMapLayerKind,
        size_in_cells: Size,
        playable_area: &TileMapPlayableArea,
        fill_with_def: Option<&'static TileDef>,
        allow_stacking: bool,
    ) -> Box<TileMapLayer> {
        let mut layer = Box::new(Self { pool: TilePool::new(layer_kind, size_in_cells) });

        // Optionally initialize all cells:
        if let Some(fill_tile_def) = fill_with_def {
            // Make sure TileDef is compatible with this layer.
            debug_assert!(fill_tile_def.layer_kind() == layer_kind);

            let tile_count = playable_area.tile_count(size_in_cells);
            debug_assert!(tile_count > 0 && tile_count <= (size_in_cells.width * size_in_cells.height) as usize);

            log::info!(
                log::channel!("tile"),
                "Trimming margin of {} tiles for layer {}, map size: {}, instantiated tiles: {} out of: {}.",
                playable_area.margin(),
                layer_kind,
                size_in_cells,
                tile_count,
                size_in_cells.width * size_in_cells.height
            );

            layer.pool.slab.reserve_exact(tile_count);

            for y in 0..size_in_cells.height {
                for x in 0..size_in_cells.width {
                    if !playable_area.contains(x, y) {
                        continue;
                    }

                    let did_insert_tile = layer.insert_tile(Cell::new(x, y), fill_tile_def, allow_stacking);
                    assert!(did_insert_tile);
                }
            }

            debug_assert!(layer.tile_count() == tile_count);
        } else {
            // Else layer is left empty. Pre-reserve some memory for future tile placements.
            layer.pool.slab.reserve(512);
        }

        layer
    }

    #[inline]
    pub fn memory_usage_estimate(&self) -> usize {
        let mut estimate = std::mem::size_of::<Self>();
        estimate += self.pool.cell_to_slab_idx.capacity() * std::mem::size_of::<usize>();
        estimate += self.pool.slab.capacity() * std::mem::size_of::<Tile>();
        estimate
    }

    #[inline]
    pub fn pool_capacity(&self) -> usize {
        self.pool.slab.capacity()
    }

    #[inline]
    pub fn tile_count(&self) -> usize {
        self.pool.slab.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.pool.slab.is_empty()
    }

    #[inline]
    pub fn size_in_cells(&self) -> Size {
        self.pool.layer_size_in_cells
    }

    #[inline]
    pub fn kind(&self) -> TileMapLayerKind {
        self.pool.layer_kind
    }

    #[inline]
    pub fn is_cell_within_bounds(&self, cell: Cell) -> bool {
        self.pool.is_cell_within_bounds(cell)
    }

    // Get tile or panic if the cell indices are not within bounds or if the tile
    // cell is empty.
    #[inline]
    pub fn tile(&self, cell: Cell) -> &Tile {
        self.pool.try_get_tile(cell).expect("TileMapLayer::tile(): Out of bounds cell or empty map cell!")
    }

    #[inline]
    pub fn tile_mut(&mut self, cell: Cell) -> &mut Tile {
        self.pool.try_get_tile_mut(cell).expect("TileMapLayer::tile_mut(): Out of bounds cell or empty map cell!")
    }

    // Fails with None if the cell indices are not within bounds or if the tile cell
    // is empty.
    #[inline]
    pub fn try_tile(&self, cell: Cell) -> Option<&Tile> {
        self.pool.try_get_tile(cell)
    }

    #[inline]
    pub fn try_tile_mut(&mut self, cell: Cell) -> Option<&mut Tile> {
        self.pool.try_get_tile_mut(cell)
    }

    // These test against a set of TileKinds and only succeed if
    // the tile at the give cell matches any of the TileKinds.
    #[inline]
    pub fn has_tile(&self, cell: Cell, tile_kinds: TileKind) -> bool {
        self.find_tile(cell, tile_kinds).is_some()
    }

    #[inline]
    pub fn find_tile(&self, cell: Cell, tile_kinds: TileKind) -> Option<&Tile> {
        if let Some(tile) = self.try_tile(cell)
            && tile.is(tile_kinds)
        {
            return Some(tile);
        }
        None
    }

    #[inline]
    pub fn find_tile_mut(&mut self, cell: Cell, tile_kinds: TileKind) -> Option<&mut Tile> {
        if let Some(tile) = self.try_tile_mut(cell)
            && tile.is(tile_kinds)
        {
            return Some(tile);
        }
        None
    }

    // Get the 8 neighboring tiles plus self cell (optionally).
    pub fn tile_neighbors(&self, cell: Cell, include_self: bool) -> ArrayVec<Option<&Tile>, 9> {
        let mut neighbors = ArrayVec::new();

        if include_self {
            neighbors.push(self.try_tile(cell));
        }

        // left/right
        neighbors.push(self.try_tile(Cell::new(cell.x, cell.y - 1)));
        neighbors.push(self.try_tile(Cell::new(cell.x, cell.y + 1)));

        // top
        neighbors.push(self.try_tile(Cell::new(cell.x + 1, cell.y)));
        neighbors.push(self.try_tile(Cell::new(cell.x + 1, cell.y + 1)));
        neighbors.push(self.try_tile(Cell::new(cell.x + 1, cell.y - 1)));

        // bottom
        neighbors.push(self.try_tile(Cell::new(cell.x - 1, cell.y)));
        neighbors.push(self.try_tile(Cell::new(cell.x - 1, cell.y + 1)));
        neighbors.push(self.try_tile(Cell::new(cell.x - 1, cell.y - 1)));

        neighbors
    }

    pub fn tile_neighbors_mut(&mut self, cell: Cell, include_self: bool) -> ArrayVec<Option<&mut Tile>, 9> {
        let mut neighbors: ArrayVec<_, 9> = ArrayVec::new();

        // Helper closure to get a raw pointer from try_tile_mut().
        let mut raw_tile_ptr = |c: Cell| {
            self.try_tile_mut(c).map(|tile| tile as *mut Tile) // Convert to raw
            // pointer
        };

        if include_self {
            neighbors.push(raw_tile_ptr(cell));
        }

        neighbors.push(raw_tile_ptr(Cell::new(cell.x, cell.y - 1)));
        neighbors.push(raw_tile_ptr(Cell::new(cell.x, cell.y + 1)));

        neighbors.push(raw_tile_ptr(Cell::new(cell.x + 1, cell.y)));
        neighbors.push(raw_tile_ptr(Cell::new(cell.x + 1, cell.y + 1)));
        neighbors.push(raw_tile_ptr(Cell::new(cell.x + 1, cell.y - 1)));

        neighbors.push(raw_tile_ptr(Cell::new(cell.x - 1, cell.y)));
        neighbors.push(raw_tile_ptr(Cell::new(cell.x - 1, cell.y + 1)));
        neighbors.push(raw_tile_ptr(Cell::new(cell.x - 1, cell.y - 1)));

        // SAFETY: We assume all cell coordinates are unique, so no aliasing.
        neighbors.into_iter().map(|opt_ptr| opt_ptr.map(|ptr| unsafe { &mut *ptr })).collect()
    }

    pub fn find_exact_cell_for_point(&self, screen_point: Vec2, transform: WorldToScreenTransform) -> Cell {
        let iso_point = coords::screen_to_iso_point(screen_point, transform);
        let approx_cell = coords::iso_to_cell(iso_point);

        if !self.is_cell_within_bounds(approx_cell) {
            return Cell::invalid();
        }

        // Get the 8 possible neighboring tiles + self and test cursor intersection
        // against each so we can know precisely which tile the cursor is hovering.
        let neighbor_cells = [
            // center
            approx_cell,
            // left/right
            Cell::new(approx_cell.x, approx_cell.y - 1),
            Cell::new(approx_cell.x, approx_cell.y + 1),
            // top
            Cell::new(approx_cell.x + 1, approx_cell.y),
            Cell::new(approx_cell.x + 1, approx_cell.y + 1),
            Cell::new(approx_cell.x + 1, approx_cell.y - 1),
            // bottom
            Cell::new(approx_cell.x - 1, approx_cell.y),
            Cell::new(approx_cell.x - 1, approx_cell.y + 1),
            Cell::new(approx_cell.x - 1, approx_cell.y - 1),
        ];

        for cell in neighbor_cells {
            if coords::is_screen_point_inside_cell(screen_point, cell, BASE_TILE_SIZE_I32, transform) {
                return cell;
            }
        }

        Cell::invalid()
    }

    #[inline]
    pub fn for_each_tile<F>(&self, tile_kinds: TileKind, mut visitor_fn: F)
    where
        F: FnMut(&Tile),
    {
        for (_, tile) in &self.pool.slab {
            if tile.is(tile_kinds) {
                visitor_fn(tile);
            }
        }
    }

    #[inline]
    pub fn for_each_tile_mut<F>(&mut self, tile_kinds: TileKind, mut visitor_fn: F)
    where
        F: FnMut(&mut Tile),
    {
        for (_, tile) in &mut self.pool.slab {
            if tile.is(tile_kinds) {
                visitor_fn(tile);
            }
        }
    }

    // ----------------------
    // Insertion/Removal:
    // ----------------------

    // NOTE: Inserting/removing a tile will not insert/remove any child blocker
    // tiles. Blocker insertion/removal is handled explicitly by the tile
    // placement code.

    pub fn insert_tile(&mut self, cell: Cell, tile_def: &'static TileDef, allow_stacking: bool) -> bool {
        debug_assert!(tile_def.layer_kind() == self.kind());
        let new_tile = Tile::new(cell, self.pool.next_index(), tile_def, self);
        self.pool.insert_tile(cell, new_tile, allow_stacking)
    }

    pub fn insert_blocker_tiles(&mut self, blocker_cells: CellRange, owner_cell: Cell) -> bool {
        // Only building blockers in the Objects layer for now.
        debug_assert!(self.kind() == TileMapLayerKind::Objects);

        for blocker_cell in &blocker_cells {
            if blocker_cell == owner_cell {
                continue;
            }

            let owner_tile = self.tile(owner_cell);
            let blocker_tile =
                Tile::new_blocker(blocker_cell, self.pool.next_index(), owner_cell, owner_tile.kind, owner_tile.flags, self);

            const ALLOW_STACKING: bool = false;
            if !self.pool.insert_tile(blocker_cell, blocker_tile, ALLOW_STACKING) {
                return false;
            }
        }

        true
    }

    #[inline]
    pub fn remove_tile(&mut self, cell: Cell) -> bool {
        self.pool.remove_tile(cell)
    }

    #[inline]
    pub fn remove_tile_by_index(&mut self, index: TilePoolIndex, cell: Cell) -> bool {
        self.pool.remove_tile_by_index(index, cell)
    }

    // ----------------------
    // Internal helpers:
    // ----------------------

    #[inline]
    fn visit_next_tiles<F>(&self, mut next_tile_index: TilePoolIndex, mut visitor_fn: F)
    where
        F: FnMut(&Tile),
    {
        while next_tile_index != INVALID_TILE_INDEX {
            let next_tile = &self[next_tile_index];
            visitor_fn(next_tile);
            next_tile_index = next_tile.next_index;
        }
    }

    #[inline]
    fn visit_next_tiles_mut<F>(&mut self, mut next_tile_index: TilePoolIndex, mut visitor_fn: F)
    where
        F: FnMut(&mut Tile),
    {
        while next_tile_index != INVALID_TILE_INDEX {
            let next_tile = &mut self[next_tile_index];
            visitor_fn(next_tile);
            next_tile_index = next_tile.next_index;
        }
    }

    #[inline]
    fn find_blocker_owner(&self, owner_cell: Cell) -> &Tile {
        // A blocker tile must always have a valid `owner_cell`. Panic if not.
        self.pool.try_get_tile(owner_cell).expect("Blocker tile must have a valid owner cell!")
    }

    #[inline]
    fn find_blocker_owner_mut(&mut self, owner_cell: Cell) -> &mut Tile {
        // A blocker tile must always have a valid `owner_cell`. Panic if not.
        self.pool.try_get_tile_mut(owner_cell).expect("Blocker tile must have a valid owner cell!")
    }

    #[inline]
    fn update_anims(&mut self, visible_range: CellRange, delta_time_secs: Seconds) {
        for cell in &visible_range {
            let next_tile_index = {
                if let Some(tile) = self.try_tile_mut(cell) {
                    tile.update_anim(delta_time_secs);
                    tile.next_index
                } else {
                    INVALID_TILE_INDEX
                }
            };

            // Update next tiles in the stack chain.
            self.visit_next_tiles_mut(next_tile_index, |next_tile| {
                next_tile.update_anim(delta_time_secs);
            });
        }
    }

    fn post_load(&mut self) {
        debug_assert!(self.pool.layer_size_in_cells.is_valid());

        // Fix up references:
        {
            let layer = TileMapLayerPtr::new(self);
            for (_, tile) in &mut self.pool.slab {
                tile.post_load(layer);
            }
        }

        // Check pool integrity:
        if cfg!(debug_assertions) {
            for (index, tile) in &self.pool.slab {
                debug_assert!(tile.is_valid());

                let cell = tile.actual_base_cell();
                let cell_index = self.pool.cell_to_index(cell);
                let slab_index = self.pool.cell_index_to_slab(cell_index);

                debug_assert!(slab_index != INVALID_TILE_INDEX);
                debug_assert!(self.pool.is_cell_within_bounds(cell));
                debug_assert!(tile.self_index.as_usize() == index);
                debug_assert!(std::ptr::eq(&self[tile.self_index], tile)); // Ensure addresses are the same.
            }
        }
    }
}

// Immutable indexing
impl Index<TilePoolIndex> for TileMapLayer {
    type Output = Tile;

    #[inline]
    fn index(&self, index: TilePoolIndex) -> &Self::Output {
        self.pool.tile_at_index(index)
    }
}

// Mutable indexing
impl IndexMut<TilePoolIndex> for TileMapLayer {
    #[inline]
    fn index_mut(&mut self, index: TilePoolIndex) -> &mut Self::Output {
        self.pool.tile_at_index_mut(index)
    }
}

// ----------------------------------------------
// TileMapPlayableArea
// ----------------------------------------------

#[derive(Copy, Clone, Default)]
enum TileMapPlayableArea {
    #[default]
    WholeMap, // Whole map is playable.

    // Map diamond margins are trimmed, only inner rect is playable.
    TrimmedMargins {
        min_sum: i32,
        max_sum: i32,
        min_diff: i32,
        max_diff: i32,
    },
}

impl TileMapPlayableArea {
    fn with_margin(map_size: Size, margin: i32) -> Self {
        debug_assert!(map_size.is_valid());
        debug_assert!(margin > 0);

        Self::TrimmedMargins {
            min_sum: margin,
            max_sum: ((map_size.width - 1) + (map_size.height - 1)) - margin,
            min_diff: -(map_size.height - 1) + margin,
            max_diff: (map_size.width - 1) - margin,
        }
    }

    fn with_inner_rect_margin(map_size: Size) -> Self {
        // Trim all tiles that fall outside the inner axis-aligned
        // rect that perfectly fits inside the map diamond.
        let margin_x = (map_size.width / 2) - 1;
        let margin_y = (map_size.height / 2) - 1;
        let margin = margin_x.min(margin_y);
        Self::with_margin(map_size, margin)
    }

    fn tile_count(&self, map_size: Size) -> usize {
        match self {
            Self::WholeMap => (map_size.width * map_size.height) as usize,
            Self::TrimmedMargins { min_sum, max_sum, min_diff, max_diff } => {
                let mut total: usize = 0;
                for x in 0..map_size.width {
                    let y_min = 0.max(*min_sum - x).max(x - *max_diff);

                    let y_max = (map_size.height - 1).min(*max_sum - x).min(x - *min_diff);

                    if y_max >= y_min {
                        total += (y_max - y_min + 1) as usize;
                    }
                }
                total
            }
        }
    }

    fn cell_range(&self, map_size: Size) -> CellRange {
        let max_cell_x = map_size.width - 1;
        let max_cell_y = map_size.height - 1;
        match self {
            Self::WholeMap => CellRange::new(Cell::new(0, 0), Cell::new(max_cell_x, max_cell_y)),
            Self::TrimmedMargins { min_sum, .. } => {
                let margin = *min_sum;
                let inset = margin / 2;
                let min = Cell::new(inset, inset);
                let max = Cell::new(max_cell_x - inset, max_cell_y - inset);
                CellRange::new(min, max)
            }
        }
    }

    fn margin(&self) -> i32 {
        match self {
            Self::WholeMap => 0,
            Self::TrimmedMargins { min_sum, .. } => *min_sum,
        }
    }

    fn contains(&self, x: i32, y: i32) -> bool {
        match self {
            Self::WholeMap => true,
            Self::TrimmedMargins { min_sum, max_sum, min_diff, max_diff } => {
                let sum = x + y;
                let diff = x - y;
                sum >= *min_sum && sum <= *max_sum && diff >= *min_diff && diff <= *max_diff
            }
        }
    }
}

// ----------------------------------------------
// TileStats
// ----------------------------------------------

#[derive(Copy, Clone, Default)]
pub struct TileStats {
    pub terrain_tiles: usize,
    pub building_tiles: usize,
    pub blocker_tiles: usize,
    pub unit_tiles: usize,
    pub vegetation_tiles: usize,
    pub rock_tiles: usize,
}

// ----------------------------------------------
// Optional callbacks used for editing and dev
// ----------------------------------------------

pub type TilePlacedCallback = fn(&mut Tile, bool);
pub type RemovingTileCallback = fn(&mut Tile);
pub type TileMapResetCallback = fn(&mut TileMap);

#[derive(Default)]
struct TileMapEditorCallbacks {
    // Called *after* a tile is placed with the new tile instance.
    on_tile_placed: Option<TilePlacedCallback>,

    // Called *before* the tile is removed with the instance about to be removed.
    on_removing_tile: Option<RemovingTileCallback>,

    // Called *after* the TileMap has been reset. Any existing tile references/cells
    // are invalidated.
    on_map_reset: Option<TileMapResetCallback>,
}

// ----------------------------------------------
// TileMap
// ----------------------------------------------

#[derive(Default, Serialize, Deserialize)]
pub struct TileMap {
    size_in_cells: Size,
    layers: ArrayVec<Box<TileMapLayer>, TILE_MAP_LAYER_COUNT>,

    // Each cell's level and shape (docs/plans/terrain-height.md), saved as runs since v15. Edit it
    // through set_elevation, which keeps the minimap in step.
    elevation: elevation::ElevationMap,

    // Not serialized. Prevents placing/clearing tiles while locked.
    #[serde(skip)]
    locked: bool,

    // Not serialized. PlayableArea is reconstructed on post_load().
    #[serde(skip)]
    playable_area: TileMapPlayableArea,

    // Not serialized. Minimap is reconstructed on post_load().
    #[serde(skip)]
    minimap: Minimap,

    // Not serialized. Search Graph is reconstructed on post_load().
    // Must be kept in sync with the tile map cell grid state.
    #[serde(skip)]
    graph: Graph,

    // NOTE: TileMap editor callbacks are *not* serialized. These must be
    // manually reset on the user's post_load() after deserialization.
    #[serde(skip)]
    callbacks: TileMapEditorCallbacks,

    // Not serialized. Simulated seconds of animation played, for the overlays the renderer draws
    // over tiles (a burning building's flames), which have no tile of their own to animate.
    #[serde(skip)]
    overlay_anim_secs: Seconds,
}

macro_rules! update_search_graph {
    // NOTE: Units are skipped here because Units do not alter the search graph.
    // `$layers` is a `TileMapLayerRefs` (Copy), forwarded to `Graph::update`.
    ($layers:expr, $graph:expr, $cells:expr, $layer_kind:expr, $tile_kind:expr,TileCleared) => {{
        if !$tile_kind.intersects(TileKind::Unit) {
            $graph.update($layers, GraphUpdateAction::TileCleared($cells, $layer_kind, $tile_kind));
        }
    }};
    ($layers:expr, $graph:expr, $tile:expr,TilePlaced) => {{
        if !$tile.is(TileKind::Unit) {
            let cells = $tile.cell_range();
            let layer_kind = $tile.layer_kind();
            let path_kind = $tile.path_kind();
            $graph.update($layers, GraphUpdateAction::TilePlaced(cells, layer_kind, path_kind));
        }
    }};
    ($layers:expr, $graph:expr, $tile:expr,TileDefEdited) => {{
        if !$tile.is(TileKind::Unit) {
            let cells = $tile.cell_range();
            let layer_kind = $tile.layer_kind();
            let tile_kind = $tile.kind();
            let path_kind = $tile.path_kind();
            $graph.update($layers, GraphUpdateAction::TileDefEdited(cells, layer_kind, tile_kind, path_kind));
        }
    }};
    ($layers:expr, $graph:expr, $tile:expr,TileMoved($from_cells:expr)) => {{
        if !$tile.is(TileKind::Unit) {
            let to_cells = $tile.cell_range();
            let layer_kind = $tile.layer_kind();
            let tile_kind = $tile.kind();
            let path_kind = $tile.path_kind();
            $graph.update($layers, GraphUpdateAction::TileMoved($from_cells, to_cells, layer_kind, tile_kind, path_kind));
        }
    }};
    ($layers:expr, $graph:expr, $tile:expr, $new_flags:expr,TileFlagsChanged) => {{
        if !$tile.is(TileKind::Unit) && Graph::tile_flags_affect_node_kind($new_flags) {
            let cells = $tile.cell_range();
            let path_kind = $tile.path_kind();
            $graph.update($layers, GraphUpdateAction::TileFlagsChanged(cells, $new_flags, path_kind));
        }
    }};
}

impl TileMap {
    pub fn new(size_in_cells: Size, fill_with_def: Option<&'static TileDef>) -> Self {
        debug_assert!(size_in_cells.is_valid());

        let mut tile_map = Self {
            size_in_cells,
            layers: ArrayVec::new(),
            elevation: elevation::ElevationMap::default(),
            locked: false,
            playable_area: TileMapPlayableArea::with_inner_rect_margin(size_in_cells),
            minimap: Minimap::new(size_in_cells),
            graph: Graph::default(),
            callbacks: TileMapEditorCallbacks::default(),
            overlay_anim_secs: 0.0,
        };

        tile_map.reset(fill_with_def, None);
        tile_map
    }

    pub fn with_terrain_tile(size_in_cells: Size, category_name_hash: StringHash, tile_name_hash: StringHash) -> Self {
        let fill_with_def =
            TileSets::get().find_tile_def_by_hash(TileMapLayerKind::Terrain, category_name_hash, tile_name_hash);

        Self::new(size_in_cells, fill_with_def)
    }

    pub fn reset(&mut self, fill_with_def: Option<&'static TileDef>, new_map_size: Option<Size>) {
        debug_assert!(!self.is_locked(), "Cannot mutate locked TileMap!");

        self.layers.clear();
        self.minimap.reset(fill_with_def, new_map_size);

        if let Some(callback) = self.callbacks.on_map_reset {
            callback(self);
        }

        if let Some(map_size) = new_map_size {
            self.playable_area = TileMapPlayableArea::with_inner_rect_margin(map_size);
            self.size_in_cells = map_size;
        }

        // A reset map is flat.
        self.elevation.reset(self.size_in_cells);

        for layer_kind in TileMapLayerKind::iter() {
            // Find which layer this tile belong to if we're not just setting everything to empty.
            let fill_opt = {
                if let Some(fill_tile_def) = fill_with_def {
                    if fill_tile_def.layer_kind() == layer_kind { fill_with_def } else { None }
                } else {
                    None
                }
            };

            const ALLOW_STACKING: bool = false;
            self.layers.push(TileMapLayer::new(
                layer_kind,
                self.size_in_cells,
                &self.playable_area,
                fill_opt,
                ALLOW_STACKING,
            ));
        }

        self.graph = Graph::from_tile_map(self);

        // The fill only covers the playable area: the minimap reads it from the layers.
        if fill_with_def.is_some() {
            let mut minimap = std::mem::take(&mut self.minimap);
            minimap.rebuild_from(self);
            self.minimap = minimap;
        }
    }

    pub fn memory_usage_estimate(&self) -> usize {
        let mut estimate = self.minimap.memory_usage_estimate() + self.graph.memory_usage_estimate();
        for layer in &self.layers {
            estimate += layer.memory_usage_estimate();
        }
        estimate
    }

    pub fn tile_count(&self) -> usize {
        let mut count = 0;
        for layer in &self.layers {
            count += layer.tile_count();
        }
        count
    }

    pub fn is_empty(&self) -> bool {
        for layer in &self.layers {
            if !layer.is_empty() {
                return false;
            }
        }
        true
    }

    pub fn stats(&self) -> TileStats {
        let mut stats = TileStats::default();

        if !self.layers.is_empty() {
            let terrain_layer = self.layer(TileMapLayerKind::Terrain);
            stats.terrain_tiles += terrain_layer.tile_count();

            let objects_layer = self.layer(TileMapLayerKind::Objects);
            objects_layer.for_each_tile(TileKind::Object, |tile| {
                if tile.is(TileKind::Building) {
                    stats.building_tiles += 1;
                } else if tile.is(TileKind::Blocker) {
                    stats.blocker_tiles += 1;
                } else if tile.is(TileKind::Unit) {
                    stats.unit_tiles += 1;
                } else if tile.is(TileKind::Vegetation) {
                    stats.vegetation_tiles += 1;
                } else if tile.is(TileKind::Rocks) {
                    stats.rock_tiles += 1;
                }
            });
        }

        stats
    }

    #[inline]
    pub fn lock(&mut self) {
        self.locked = true;
    }

    #[inline]
    pub fn unlock(&mut self) {
        self.locked = false;
    }

    #[inline]
    pub fn is_locked(&self) -> bool {
        self.locked
    }

    #[inline]
    pub fn size_in_cells(&self) -> Size {
        self.size_in_cells
    }

    #[inline]
    pub fn is_cell_within_bounds(&self, cell: Cell) -> bool {
        !((cell.x < 0 || cell.x >= self.size_in_cells.width) || (cell.y < 0 || cell.y >= self.size_in_cells.height))
    }

    #[inline]
    pub fn is_cell_within_playable_area(&self, cell: Cell) -> bool {
        self.is_cell_within_bounds(cell) && self.playable_area.contains(cell.x, cell.y)
    }

    #[inline]
    pub fn playable_area_cell_range(&self) -> CellRange {
        self.playable_area.cell_range(self.size_in_cells)
    }

    // ----------------------
    // Terrain height:
    // ----------------------

    // Each cell's level and shape (tile::elevation).
    #[inline]
    pub fn elevation(&self) -> &elevation::ElevationMap {
        &self.elevation
    }

    // Sets a cell's level and shape and keeps the minimap and the search graph in step. Returns whether it changed. The
    // player's and editor's tools go through TilePlacement::set_elevation, which checks what stands
    // there and records undo.
    pub fn set_elevation(&mut self, cell: Cell, level: u8, shape: elevation::Shape) -> bool {
        self.set_elevation_byte(cell, elevation::encode(level, shape))
    }

    // set_elevation(), with the byte as ElevationMap stores it (undo's records).
    pub fn set_elevation_byte(&mut self, cell: Cell, byte: u8) -> bool {
        debug_assert!(!self.is_locked(), "Cannot mutate locked TileMap!");
        if !self.elevation.set_byte(cell, byte) {
            return false;
        }
        self.graph.set_elevation_byte(cell, byte);
        self.minimap.on_height_changed(cell, self.elevation.centre_height(cell));
        true
    }

    #[inline]
    pub fn layers(&self) -> TileMapLayerRefs {
        TileMapLayerRefs {
            ptrs: [
                RawPtr::from_ref(self.layer(TileMapLayerKind::Terrain)),
                RawPtr::from_ref(self.layer(TileMapLayerKind::Objects)),
            ],
        }
    }

    #[inline]
    pub fn layers_mut(&mut self) -> TileMapLayerMutRefs {
        debug_assert!(!self.is_locked(), "Cannot mutate locked TileMap!");
        TileMapLayerMutRefs {
            ptrs: [
                RawPtr::from_ref(self.layer_mut(TileMapLayerKind::Terrain)),
                RawPtr::from_ref(self.layer_mut(TileMapLayerKind::Objects)),
            ],
        }
    }

    #[inline]
    pub fn layer(&self, kind: TileMapLayerKind) -> &TileMapLayer {
        debug_assert!(self.layers[kind as usize].kind() == kind);
        &self.layers[kind as usize]
    }

    #[inline]
    pub fn layer_mut(&mut self, kind: TileMapLayerKind) -> &mut TileMapLayer {
        debug_assert!(!self.is_locked(), "Cannot mutate locked TileMap!");
        debug_assert!(self.layers[kind as usize].kind() == kind);
        &mut self.layers[kind as usize]
    }

    #[inline]
    pub fn try_tile_from_layer(&self, cell: Cell, kind: TileMapLayerKind) -> Option<&Tile> {
        if self.layers.is_empty() {
            return None;
        }

        let layer = self.layer(kind);
        debug_assert!(layer.kind() == kind);
        layer.try_tile(cell)
    }

    #[inline]
    pub fn try_tile_from_layer_mut(&mut self, cell: Cell, kind: TileMapLayerKind) -> Option<&mut Tile> {
        debug_assert!(!self.is_locked(), "Cannot mutate locked TileMap!");

        if self.layers.is_empty() {
            return None;
        }

        let layer = self.layer_mut(kind);
        debug_assert!(layer.kind() == kind);
        layer.try_tile_mut(cell)
    }

    #[inline]
    pub fn has_tile(&self, cell: Cell, tile_kinds: TileKind) -> bool {
        if self.layers.is_empty() {
            return false;
        }

        self.layer(tile_kinds.layer_kind()).has_tile(cell, tile_kinds)
    }

    #[inline]
    pub fn find_tile(&self, cell: Cell, tile_kinds: TileKind) -> Option<&Tile> {
        if self.layers.is_empty() {
            return None;
        }

        self.layer(tile_kinds.layer_kind()).find_tile(cell, tile_kinds)
    }

    #[inline]
    pub fn find_tile_mut(&mut self, cell: Cell, tile_kinds: TileKind) -> Option<&mut Tile> {
        debug_assert!(!self.is_locked(), "Cannot mutate locked TileMap!");

        if self.layers.is_empty() {
            return None;
        }

        self.layer_mut(tile_kinds.layer_kind()).find_tile_mut(cell, tile_kinds)
    }

    // Sets the given flags on the tile at `cell` matching `tile_kinds`.
    // No-op if no matching tile exists.
    #[inline]
    pub fn set_tile_flags(&mut self, cell: Cell, tile_kinds: TileKind, flags: TileFlags, value: bool) {
        let layers = self.layers();
        let mut graph = RawPtr::from_ref(&self.graph);

        let mut changed = None;
        if let Some(tile) = self.find_tile_mut(cell, tile_kinds) {
            tile.set_flags(flags, value);

            update_search_graph!(layers, graph, tile, flags, TileFlagsChanged);
            // The minimap's features are object tiles: a terrain tile's flags (a flood, the area
            // tool's marks) would override the state of a building on the same base cell.
            if tile.layer_kind() == TileMapLayerKind::Objects {
                changed = Some((tile.base_cell(), tile.flags()));
            }
        }

        if let Some((base_cell, tile_flags)) = changed {
            self.minimap.on_tile_flags_changed(base_cell, tile_flags);
        }
    }

    // Sets the given flags on the tile at the given `index` in `layer_kind`.
    #[inline]
    pub fn set_tile_flags_at_index(
        &mut self,
        index: TilePoolIndex,
        layer_kind: TileMapLayerKind,
        flags: TileFlags,
        value: bool,
    ) {
        let layers = self.layers();
        let mut graph = RawPtr::from_ref(&self.graph);

        let tile = self.tile_at_index_mut(index, layer_kind);
        tile.set_flags(flags, value);

        update_search_graph!(layers, graph, tile, flags, TileFlagsChanged);

        if layer_kind == TileMapLayerKind::Objects {
            let (base_cell, tile_flags) = (tile.base_cell(), tile.flags());
            self.minimap.on_tile_flags_changed(base_cell, tile_flags);
        }
    }

    // The cell drawn at a screen point: on raised ground the front-most column there
    // (ElevationMap::pick), a cliff face counting as its top's cell.
    #[inline]
    pub fn find_exact_cell_for_point(
        &self,
        layer_kind: TileMapLayerKind,
        screen_point: Vec2,
        transform: WorldToScreenTransform,
    ) -> Cell {
        if self.layers.is_empty() {
            return Cell::invalid();
        }

        if !self.elevation.is_flat() {
            return self.elevation.pick(screen_point, transform).map_or(Cell::invalid(), |pick| pick.cell);
        }

        self.layer(layer_kind).find_exact_cell_for_point(screen_point, transform)
    }

    #[inline]
    pub fn for_each_tile<F>(&self, tile_kinds: TileKind, mut visitor_fn: F)
    where
        F: FnMut(&TileMap, &Tile),
    {
        if !self.layers.is_empty() {
            let layer = self.layer(tile_kinds.layer_kind());

            for (_, tile) in &layer.pool.slab {
                if tile.is(tile_kinds) {
                    visitor_fn(self, tile);
                }
            }
        }
    }

    #[inline]
    pub fn for_each_tile_mut<F>(&mut self, tile_kinds: TileKind, mut visitor_fn: F)
    where
        F: FnMut(&mut TileMap, &mut Tile),
    {
        debug_assert!(!self.is_locked(), "Cannot mutate locked TileMap!");

        if !self.layers.is_empty() {
            let mut layers = self.layers_mut();
            let layer = layers.get(tile_kinds.layer_kind());

            for (_, tile) in &mut layer.pool.slab {
                if tile.is(tile_kinds) {
                    visitor_fn(self, tile);
                }
            }
        }
    }

    #[inline]
    pub fn minimap(&self) -> &Minimap {
        &self.minimap
    }

    #[inline]
    pub fn minimap_mut(&mut self) -> &mut Minimap {
        &mut self.minimap
    }

    #[inline]
    pub fn update_anims(&mut self, visible_range: CellRange, delta_time_secs: Seconds) {
        debug_assert!(!self.is_locked(), "Cannot mutate locked TileMap!");

        if !self.layers.is_empty() {
            // NOTE: Terrain layer is not animated by design. Only objects animate.
            let objects_layer = self.layer_mut(TileMapLayerKind::Objects);
            objects_layer.update_anims(visible_range, delta_time_secs);
        }

        // Wrapped well before f32 loses the precision a frame index needs.
        self.overlay_anim_secs = (self.overlay_anim_secs + delta_time_secs) % 3600.0;
    }

    // Simulated seconds of animation played, for the renderer's overlays (see overlay_anim_secs).
    #[inline]
    pub fn overlay_anim_secs(&self) -> Seconds {
        self.overlay_anim_secs
    }

    // ----------------------
    // Search Graph:
    // ----------------------

    #[inline]
    pub fn graph(&self) -> &Graph {
        &self.graph
    }

    #[inline]
    pub fn graph_mut(&mut self) -> &mut Graph {
        &mut self.graph
    }

    #[inline]
    pub fn reset_search_graph(&mut self) {
        self.graph = Graph::from_tile_map(self);
    }

    // ----------------------
    // Tile stacking:
    // ----------------------

    #[inline]
    pub fn tile_at_index(&self, index: TilePoolIndex, layer_kind: TileMapLayerKind) -> &Tile {
        debug_assert!(index != INVALID_TILE_INDEX);
        let layer = self.layer(layer_kind);
        &layer[index]
    }

    #[inline]
    pub fn tile_at_index_mut(&mut self, index: TilePoolIndex, layer_kind: TileMapLayerKind) -> &mut Tile {
        debug_assert!(!self.is_locked(), "Cannot mutate locked TileMap!");
        debug_assert!(index != INVALID_TILE_INDEX);

        let layer = self.layer_mut(layer_kind);
        &mut layer[index]
    }

    #[inline]
    pub fn next_tile(&self, tile: &Tile) -> Option<&Tile> {
        if tile.next_index == INVALID_TILE_INDEX {
            return None;
        }

        let layer = self.layer(tile.layer_kind());
        Some(&layer[tile.next_index])
    }

    #[inline]
    pub fn next_tile_mut(&mut self, tile: &Tile) -> Option<&mut Tile> {
        debug_assert!(!self.is_locked(), "Cannot mutate locked TileMap!");

        if tile.next_index == INVALID_TILE_INDEX {
            return None;
        }

        let layer = self.layer_mut(tile.layer_kind());
        Some(&mut layer[tile.next_index])
    }

    #[inline]
    pub fn visit_next_tiles<F>(&self, tile: &Tile, visitor_fn: F)
    where
        F: FnMut(&Tile),
    {
        let layer = self.layer(tile.layer_kind());
        layer.visit_next_tiles(tile.next_index, visitor_fn);
    }

    #[inline]
    pub fn visit_next_tiles_mut<F>(&mut self, tile: &Tile, visitor_fn: F)
    where
        F: FnMut(&mut Tile),
    {
        debug_assert!(!self.is_locked(), "Cannot mutate locked TileMap!");

        let layer = self.layer_mut(tile.layer_kind());
        layer.visit_next_tiles_mut(tile.next_index, visitor_fn);
    }

    // ----------------------
    // Tile placement:
    // ----------------------

    #[inline]
    pub fn try_place_tile(
        &mut self,
        target_cell: Cell,
        tile_def_to_place: &'static TileDef,
    ) -> Result<&mut Tile, TilePlacementErr> {
        self.try_place_tile_in_layer(
            target_cell,
            tile_def_to_place.layer_kind(), // Guess layer from TileDef.
            tile_def_to_place,
        )
    }

    pub fn try_place_tile_in_layer(
        &mut self,
        target_cell: Cell,
        layer_kind: TileMapLayerKind,
        tile_def_to_place: &'static TileDef,
    ) -> Result<&mut Tile, TilePlacementErr> {
        debug_assert!(!self.is_locked(), "Cannot place tiles while map is locked!");

        if self.layers.is_empty() {
            return placement::err!(Placement::EmptyMap, "Map has no layers!");
        }

        // Prevent placing objects/props over non-walkable terrain tiles (water/roads, etc).
        placement::internal::is_placement_on_terrain_valid(self.layers(), target_cell, tile_def_to_place)?;
        // And where the ground's height doesn't take it (docs/plans/terrain-height.md, §7).
        placement::internal::is_placement_on_heights_valid(self.layers(), &self.elevation, target_cell, tile_def_to_place)?;

        // Capture a Copy view of all layers before destructuring `self`. Disjoint
        // field borrows below let us hold `&mut layer` alongside `&mut minimap`
        // and `&mut graph` without aliasing.
        let layer_refs = self.layers();
        let tile_placed_callback = self.callbacks.on_tile_placed;
        let prev_pool_capacity = self.layer(layer_kind).pool_capacity();

        let Self { layers, minimap, graph, .. } = self;
        let layer = &mut *layers[layer_kind as usize];

        placement::internal::try_place_tile_in_layer(layer, target_cell, tile_def_to_place).map(
            |(tile, new_pool_capacity)| {
                if let Some(callback) = tile_placed_callback {
                    let did_reallocate = new_pool_capacity != prev_pool_capacity;
                    callback(tile, did_reallocate);
                }

                minimap.place_tile(target_cell, tile_def_to_place);
                update_search_graph!(layer_refs, graph, tile, TilePlaced);

                tile
            },
        )
    }

    pub fn try_clear_tile_from_layer(
        &mut self,
        target_cell: Cell,
        layer_kind: TileMapLayerKind,
    ) -> Result<(), TileClearingErr> {
        debug_assert!(!self.is_locked(), "Cannot clear tiles while map is locked!");

        if self.layers.is_empty() {
            return placement::err!(Clearing::EmptyMap, "Map has no layers!");
        }

        if let Some(callback) = self.callbacks.on_removing_tile
            && let Some(tile) = self.try_tile_from_layer_mut(target_cell, layer_kind)
        {
            callback(tile);
        }

        let layers = self.layers();
        let base_cell = self.try_tile_from_layer(target_cell, layer_kind).map_or(target_cell, |tile| tile.base_cell());

        let result = placement::internal::try_clear_tile_from_layer(self.layer_mut(layer_kind), target_cell);

        if let Ok(tile_def) = result {
            self.minimap.clear_tile(base_cell, tile_def);

            let tile_cells = tile_def.cell_range(target_cell);
            let tile_kind = tile_def.kind();

            update_search_graph!(layers, self.graph, tile_cells, layer_kind, tile_kind, TileCleared);
        }

        result.map(|_| ())
    }

    pub fn try_clear_tile_from_layer_by_index(
        &mut self,
        target_index: TilePoolIndex,
        target_cell: Cell,
        layer_kind: TileMapLayerKind,
    ) -> Result<(), TileClearingErr> {
        debug_assert!(!self.is_locked(), "Cannot clear tiles while map is locked!");
        debug_assert!(target_index != INVALID_TILE_INDEX);

        if self.layers.is_empty() {
            return placement::err!(Clearing::EmptyMap, "Map has no layers!");
        }

        if let Some(callback) = self.callbacks.on_removing_tile {
            let layer = self.layer_mut(layer_kind);
            if layer.try_tile_mut(target_cell).is_some() {
                callback(&mut layer[target_index]);
            }
        }

        let layers = self.layers();
        let base_cell = self.tile_at_index(target_index, layer_kind).base_cell();

        let result =
            placement::internal::try_clear_tile_from_layer_by_index(self.layer_mut(layer_kind), target_index, target_cell);

        if let Ok(tile_def) = result {
            self.minimap.clear_tile(base_cell, tile_def);

            let tile_cells = tile_def.cell_range(target_cell);
            let tile_kind = tile_def.kind();

            update_search_graph!(layers, self.graph, tile_cells, layer_kind, tile_kind, TileCleared);
        }

        result.map(|_| ())
    }

    pub fn can_move_tile(&self, from: Cell, to: Cell, layer_kind: TileMapLayerKind, allow_stacking: bool) -> bool {
        if from == to || self.layers.is_empty() {
            return false;
        }

        if !self.is_cell_within_bounds(from) || !self.is_cell_within_bounds(to) {
            return false;
        }

        let layer = self.layer(layer_kind);

        let from_tile = {
            if let Some(from_tile) = layer.try_tile(from) {
                from_tile
            } else {
                return false; // No tile at 'from' cell!
            }
        };

        if let Some(to_tile) = layer.try_tile(to) {
            if allow_stacking && from_tile.is(TileKind::Unit) && to_tile.is(TileKind::Unit) {
                // Allow stacking units on the same cell.
                return true;
            }
            return false; // 'to' tile cell is occupied!
        }

        true
    }

    // Move tile from one cell to another if destination is free.
    pub fn try_move_tile(&mut self, from_cell: Cell, to_cell: Cell, layer_kind: TileMapLayerKind) -> bool {
        debug_assert!(!self.is_locked(), "Cannot mutate locked TileMap!");

        const ALLOW_STACKING: bool = false;
        if !self.can_move_tile(from_cell, to_cell, layer_kind, ALLOW_STACKING) {
            return false;
        }

        let layers = self.layers();
        let layer = self.layer_mut(layer_kind);

        let from_cell_index = layer.pool.cell_to_index(from_cell);
        let from_slab_index = layer.pool.cell_index_to_slab(from_cell_index);
        debug_assert!(from_slab_index != INVALID_TILE_INDEX); // Can't be empty, we have the 'from' tile.

        let to_cell_index = layer.pool.cell_to_index(to_cell);
        let to_slab_index = layer.pool.cell_index_to_slab(to_cell_index);
        debug_assert!(to_slab_index == INVALID_TILE_INDEX); // Should be empty, we've checked the destination is free.

        // Swap indices.
        layer.pool.cell_to_slab_idx[from_cell_index.as_usize()] = to_slab_index;
        layer.pool.cell_to_slab_idx[to_cell_index.as_usize()] = from_slab_index;

        // Update cached tile states:
        let tile = &mut layer[from_slab_index];
        let from_cell_range = tile.cell_range();

        tile.set_base_cell(to_cell);

        let moved = (!tile.is(TileKind::Unit)).then(|| tile.tile_def());

        update_search_graph!(layers, self.graph, tile, TileMoved(from_cell_range));

        if let Some(tile_def) = moved {
            self.minimap.clear_tile(from_cell_range.start, tile_def);
            self.minimap.place_tile(to_cell, tile_def);
        }

        true
    }

    // Move tile from one cell to another, stacking unit tiles if they overlap.
    pub fn try_move_tile_with_stacking(
        &mut self,
        from_idx: TilePoolIndex,
        from_cell: Cell,
        to_cell: Cell,
        layer_kind: TileMapLayerKind,
    ) -> bool {
        debug_assert!(!self.is_locked(), "Cannot mutate locked TileMap!");
        debug_assert!(from_idx != INVALID_TILE_INDEX);

        const ALLOW_STACKING: bool = true;
        if !self.can_move_tile(from_cell, to_cell, layer_kind, ALLOW_STACKING) {
            return false;
        }

        let layers = self.layers();
        let layer = self.layer_mut(layer_kind);

        // from cell: either becomes empty or pops one from the stack.
        {
            debug_assert!(from_idx != INVALID_TILE_INDEX);
            debug_assert!(layer[from_idx].is(TileKind::Unit));
            debug_assert!(layer[from_idx].layer_kind() == layer_kind);

            let from_cell_index = layer.pool.cell_to_index(from_cell);

            let mut curr_tile_index = layer.pool.cell_index_to_slab(from_cell_index);
            let mut prev_tile_index = INVALID_TILE_INDEX;
            let mut found_tile = false;

            while curr_tile_index != INVALID_TILE_INDEX {
                if curr_tile_index == from_idx {
                    if prev_tile_index == INVALID_TILE_INDEX {
                        // list head
                        layer.pool.cell_to_slab_idx[from_cell_index.as_usize()] = layer[curr_tile_index].next_index;
                    } else {
                        // middle
                        layer[prev_tile_index].next_index = layer[curr_tile_index].next_index;
                    }

                    debug_assert!(layer[curr_tile_index].self_index == curr_tile_index);
                    layer[curr_tile_index].next_index = INVALID_TILE_INDEX;
                    found_tile = true;
                    break;
                }

                prev_tile_index = curr_tile_index;
                curr_tile_index = layer[curr_tile_index].next_index;
            }

            if !found_tile {
                debug_assert!(false, "Failed to find tile index {from_idx:?} for cell {from_cell}");
                return false;
            }
        }

        // Destination may be empty or may contain single tile or a stack.
        {
            let to_cell_index = layer.pool.cell_to_index(to_cell);
            let to_slab_index = layer.pool.cell_index_to_slab(to_cell_index);

            // Only units can stack.
            debug_assert!(to_slab_index == INVALID_TILE_INDEX || layer[to_slab_index].is(TileKind::Unit));

            layer.pool.cell_to_slab_idx[to_cell_index.as_usize()] = from_idx;

            // Update cached tile states:
            let from_tile = &mut layer[from_idx];
            let from_cell_range = from_tile.cell_range();

            from_tile.set_base_cell(to_cell);

            from_tile.next_index = to_slab_index;
            debug_assert!(from_tile.self_index == from_idx);

            update_search_graph!(layers, self.graph, from_tile, TileMoved(from_cell_range));
        }

        true
    }

    // ----------------------
    // Tile selection:
    // ----------------------

    #[inline]
    pub fn update_selection(
        &mut self,
        selection: &mut TileSelection,
        cursor_screen_pos: Vec2,
        transform: WorldToScreenTransform,
        placement_op: TilePlacementOp,
    ) {
        debug_assert!(!self.is_locked(), "Cannot mutate locked TileMap!");

        if self.layers.is_empty() {
            return;
        }

        let map_size_in_cells = self.size_in_cells();
        let layers = self.layers_mut();
        selection.update(layers, &self.elevation, map_size_in_cells, cursor_screen_pos, transform, placement_op);
    }

    #[inline]
    pub fn clear_selection(&mut self, selection: &mut TileSelection) {
        debug_assert!(!self.is_locked(), "Cannot mutate locked TileMap!");

        if self.layers.is_empty() {
            return;
        }

        selection.clear(self.layers_mut());
    }

    pub fn topmost_selected_tile(&self, selection: &TileSelection) -> Option<&Tile> {
        self.topmost_tile_at_cell(selection.last_cell())
    }

    // The tile at the topmost layer at `cell` if it is not empty (object, terrain), or nothing if
    // all layers are empty.
    pub fn topmost_tile_at_cell(&self, cell: Cell) -> Option<&Tile> {
        for layer_kind in TileMapLayerKind::iter().rev() {
            let tile = self.try_tile_from_layer(cell, layer_kind);
            if tile.is_some() {
                return tile;
            }
        }
        None
    }

    pub fn topmost_tile_at_cursor(&self, cursor_screen_pos: Vec2, transform: WorldToScreenTransform) -> Option<&Tile> {
        debug_assert!(transform.is_valid());

        if self.layers.is_empty() {
            return None;
        }

        // Find topmost layer tile under the target cell.
        for layer_kind in TileMapLayerKind::iter().rev() {
            let layer = self.layer(layer_kind);
            let target_cell = self.find_exact_cell_for_point(layer_kind, cursor_screen_pos, transform);

            let tile = layer.try_tile(target_cell);
            if tile.is_some() {
                return tile;
            }
        }
        None
    }

    // ----------------------
    // Editor callbacks:
    // ----------------------

    pub fn set_tile_placed_callback(&mut self, callback: Option<TilePlacedCallback>) {
        self.callbacks.on_tile_placed = callback;
    }

    pub fn set_removing_tile_callback(&mut self, callback: Option<RemovingTileCallback>) {
        self.callbacks.on_removing_tile = callback;
    }

    pub fn set_map_reset_callback(&mut self, callback: Option<TileMapResetCallback>) {
        self.callbacks.on_map_reset = callback;
    }

    pub fn on_tile_def_edited(&mut self, tile: &mut Tile) {
        let layers = self.layers();

        tile.on_tile_def_edited();

        update_search_graph!(layers, self.graph, tile, TileDefEdited);
    }
}

// ----------------------------------------------
// Save/Load for TileMap
// ----------------------------------------------

impl Save for TileMap {
    fn pre_save(&mut self, _context: &mut PreSaveContext) {
        debug_assert!(!self.is_locked(), "Map should not be locked while saving!");

        // Reset selection state. We don't save TileSelection.
        self.for_each_tile_mut(TileKind::Terrain, |_tile_map, tile| {
            tile.set_flags(TileFlags::Highlighted | TileFlags::Invalidated, false);
        });

        self.for_each_tile_mut(TileKind::AllObjectKinds, |_tile_map, tile| {
            tile.set_flags(TileFlags::Highlighted | TileFlags::Invalidated, false);
        });
    }

    fn save(&self, state: &mut SaveStateImpl) -> SaveResult {
        debug_assert!(!self.is_locked(), "Map should not be locked while saving!");
        state.save(self)
    }
}

impl Load for TileMap {
    fn pre_load(&mut self, context: &mut PreLoadContext) {
        debug_assert!(!self.is_locked(), "Map should not be locked while loading!");
        self.minimap.pre_load(context);
    }

    fn load(&mut self, state: &SaveStateImpl) -> LoadResult {
        debug_assert!(!self.is_locked(), "Map should not be locked while loading!");
        state.load(self)
    }

    fn post_load(&mut self, context: &mut PostLoadContext) {
        debug_assert!(!self.is_locked(), "Map should not be locked while loading!");
        debug_assert!(self.size_in_cells >= Size::zero());

        // These are *not* serialized, so should be unset.
        // TileMap users have to reassign them on their post_load().
        debug_assert!(self.callbacks.on_tile_placed.is_none());
        debug_assert!(self.callbacks.on_removing_tile.is_none());
        debug_assert!(self.callbacks.on_map_reset.is_none());

        for layer in &mut self.layers {
            layer.post_load();
        }

        // The heights: a map whose stored cells don't match its size is broken; it loads flat.
        if self.elevation.size() != self.size_in_cells || !self.elevation.is_consistent() {
            log::error!(
                log::channel!("terrain"),
                "The saved heights ({}) don't match the map ({}): the map loads flat.",
                self.elevation.size(),
                self.size_in_cells
            );
            self.elevation.reset(self.size_in_cells);
        }
        self.elevation.recount();
        let problems = self.elevation.problems();
        if !problems.is_empty() {
            for (cell, problem) in problems.iter().take(10) {
                log::warning!(log::channel!("terrain"), "Height at {cell}: {problem}.");
            }
            log::warning!(
                log::channel!("terrain"),
                "{} cells' heights have problems (the editor's overlay flags them).",
                problems.len()
            );
        }

        self.minimap.post_load(context);

        // If not loading into an empty map.
        if self.size_in_cells.is_valid() {
            self.playable_area = TileMapPlayableArea::with_inner_rect_margin(self.size_in_cells);
            self.graph = Graph::from_tile_map(self);
        }
    }
}
