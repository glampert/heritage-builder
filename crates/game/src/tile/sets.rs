#![allow(clippy::too_many_arguments)]

use arrayvec::ArrayString;
use common::{
    Color,
    RectTexCoords,
    Size,
    Vec2,
    constants::*,
    coords::{Cell, CellRange},
    format_fixed_string,
    hash::{self, PreHashedKeyMap, StrHashPair, StringHash},
    mem::{Mutable, RawPtr},
};
use engine::{
    file_sys::paths::{self, AssetPath, PathRef},
    log,
    render::texture::{TextureCache, TextureHandle},
    save::{self, SaveState},
};
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use strum::{Display, EnumProperty, IntoEnumIterator};

use super::{
    TILE_MAP_LAYER_COUNT,
    TileFlags,
    TileKind,
    TileMapLayerKind,
    atlas::{self, *},
    minimap::model::MinimapTileDef,
};
use crate::{
    building::construction::{ConstructionMaterials, ConstructionTier},
    pathfind::NodeKind as PathNodeKind,
    realm::Realm,
};

// ----------------------------------------------
// Constants
// ----------------------------------------------

// Terrain Layer:
pub const TERRAIN_LAND_CATEGORY: StrHashPair = StrHashPair::from_str("land");
pub const TERRAIN_WATER_CATEGORY: StrHashPair = StrHashPair::from_str("water");

// Objects Layer:
pub const OBJECTS_BUILDINGS_CATEGORY: StrHashPair = StrHashPair::from_str("buildings");
pub const OBJECTS_UNITS_CATEGORY: StrHashPair = StrHashPair::from_str("units");
pub const OBJECTS_ROCKS_CATEGORY: StrHashPair = StrHashPair::from_str("rocks");
pub const OBJECTS_VEGETATION_CATEGORY: StrHashPair = StrHashPair::from_str("vegetation");
// Farmsteads' rice fields (crate::farms): plain tiles a farmstead tends, their variation the crop's stage.
pub const OBJECTS_FIELDS_CATEGORY: StrHashPair = StrHashPair::from_str("fields");
// The city's walls (crate::defence): plain tiles drawn like roads, their variation the junction mask.
pub const OBJECTS_WALLS_CATEGORY: StrHashPair = StrHashPair::from_str("walls");

// Sprites drawn over or instead of other tiles, never placed on the map: construction site
// scaffolds and renovation overlays (see `tile::rendering`). Their tile defs have no specialized
// TileKind, so the palettes, placement and automation leave them out.
pub const OBJECTS_OVERLAYS_CATEGORY: StrHashPair = StrHashPair::from_str("overlays");

#[repr(u64)]
#[derive(Copy, Clone, Default, PartialEq, Eq, Debug, Display)]
pub enum PresetTiles {
    #[default]
    Grass = hash::fnv1a_from_str("grass"),
    Dirt = hash::fnv1a_from_str("dirt"),
    Water = hash::fnv1a_from_str("water"),
    VacantLot = hash::fnv1a_from_str("vacant_lot"),
    DirtRoad = hash::fnv1a_from_str("dirt_road"),
    PavedRoad = hash::fnv1a_from_str("paved_road"),
}

impl PresetTiles {
    #[inline]
    pub const fn hash(self) -> StringHash {
        self as StringHash
    }

    #[inline]
    pub fn find_tile_def(self) -> Option<&'static TileDef> {
        let category_name_hash = if self == Self::Water { TERRAIN_WATER_CATEGORY.hash } else { TERRAIN_LAND_CATEGORY.hash };
        TileSets::get().find_tile_def_by_hash(TileMapLayerKind::Terrain, category_name_hash, self.hash())
    }
}

#[repr(u8)]
#[derive(Copy, Clone, Default, PartialEq, Eq, Display, EnumProperty, Deserialize)]
pub enum TileSector {
    #[default]
    None,

    #[strum(props(Name = "housing"))]
    Housing,

    #[strum(props(Name = "roads"))]
    Roads,

    #[strum(props(Name = "food_and_farming"))]
    FoodAndFarming,

    #[strum(props(Name = "industry_and_resources"))]
    IndustryAndResources,

    #[strum(props(Name = "services"))]
    Services,

    #[strum(props(Name = "infrastructure"))]
    Infrastructure,

    #[strum(props(Name = "culture_and_religion"))]
    CultureAndReligion,

    #[strum(props(Name = "trade_and_economy"))]
    TradeAndEconomy,

    #[strum(props(Name = "defence"))]
    Defence,

    #[strum(props(Name = "beautification"))]
    Beautification,
}

impl TileSector {
    #[inline]
    pub fn name(&self) -> &'static str {
        self.get_str("Name").unwrap_or("<none>")
    }
}

// ----------------------------------------------
// TileTexInfo
// ----------------------------------------------

#[derive(Copy, Clone, Default)]
pub struct TileTexInfo {
    pub texture: TextureHandle,
    pub coords: RectTexCoords,
}

impl TileTexInfo {
    pub fn is_valid(&self) -> bool {
        self.texture.is_valid()
    }
}

// ----------------------------------------------
// TileIconSprite
// ----------------------------------------------

#[derive(Copy, Clone)]
pub struct TileIconSprite {
    pub tex_info: TileTexInfo,
    pub size: Size,
}

impl Default for TileIconSprite {
    fn default() -> Self {
        Self {
            // Invalid pink texture, dummy size.
            tex_info: TileTexInfo::default(),
            size: BASE_TILE_SIZE_I32,
        }
    }
}

// ----------------------------------------------
// TileSprite
// ----------------------------------------------

#[derive(Clone, Default, Deserialize)]
pub struct TileSprite {
    // Name of the tile texture. Resolved into a TextureHandle post load.
    // Long enough for the composed water shores, e.g. "ne_nw_se_sw_corner".
    pub name: ArrayString<24>,

    // Hash of `name`, computed post-load.
    #[serde(skip)]
    pub hash: StringHash,

    // Not stored in serialized data.
    #[serde(skip)]
    pub tex_info: TileTexInfo,
}

// ----------------------------------------------
// TileAnimSet
// ----------------------------------------------

#[derive(Clone, Deserialize)]
pub struct TileAnimSet {
    #[serde(default)]
    pub name: String,

    // Hash of `name`, computed post-load.
    #[serde(skip)]
    pub hash: StringHash,

    // Duration of the whole anim in seconds.
    // Optional, can be zero if there's only a single frame.
    #[serde(default)]
    duration: f32,

    // True if the animation will loop, false for play only once.
    // Ignored when there's only one frame.
    #[serde(default = "default_looping_anim")]
    pub looping: bool,

    #[serde(default)]
    mirror: bool,

    #[serde(default)]
    frames_source: AnimSetFramesSource,

    // Textures for each animation frame. Texture handles are resolved after loading.
    // SmallVec optimizes for Terrain (single frame anim).
    #[serde(default)]
    pub frames: SmallVec<[TileSprite; 1]>,
}

#[derive(Clone, Default, Deserialize)]
enum AnimSetFramesSource {
    // Explicitly stated frames[] list with all entries (default behavior).
    #[default]
    List,

    // Implicit list of `count` entries. Looks for this many image files on disk
    // following the file naming convention: frame0.png, frame1.png, ... frame[N].png
    Files(usize),

    // Copies all frames from the specified anim set instead, without loading any new images.
    CopyAllFrom(String),

    // Copies some frames from the given anim_set. Any frame with name starting with '@' is treated
    // as a reference to a frame of the specified anim_set that should be copied. Any others not
    // starting with '@' are treated as images to be loaded instead.
    CopyFrom(String),
}

impl TileAnimSet {
    #[inline]
    pub fn anim_duration_secs(&self) -> f32 {
        self.duration
    }

    #[inline]
    pub fn frame_duration_secs(&self) -> f32 {
        let frame_count = self.frames.len();
        debug_assert!(frame_count != 0, "At least one animation frame required");
        self.duration / (frame_count as f32)
    }

    fn post_load(
        &mut self,
        tex_cache: &mut TextureCache,
        tex_atlas: &mut impl TextureAtlas,
        tile_set_path_with_category: PathRef,
        variation_name: &str,
        tile_def_name: &str,
        tile_def_kind: TileKind,
        skip_loading_textures: bool,
    ) -> bool {
        self.hash = hash::fnv1a_from_str(&self.name);

        match &self.frames_source {
            AnimSetFramesSource::List => {
                // Explicit list of frame image names provided:
                //
                // "frames": [ {"name": "frame0"}, {"name": "frame1"}, ... ]

                for (frame_index, frame) in self.frames.iter_mut().enumerate() {
                    if frame.name.is_empty() {
                        log::error!(
                            log::channel!("tileset"),
                            "Missing sprite frame name for index [{frame_index}]. AnimSet: '{}', TileDef: '{tile_def_kind}' - '{tile_def_name}'",
                            self.name
                        );
                        return false;
                    }

                    Self::load_frame_texture(
                        frame,
                        tex_cache,
                        tex_atlas,
                        tile_set_path_with_category,
                        variation_name,
                        &self.name,
                        tile_def_name,
                        skip_loading_textures,
                    );

                    if self.mirror {
                        frame.tex_info.coords.mirror();
                    }
                }

                if self.frames.is_empty() {
                    log::warning!(
                        log::channel!("tileset"),
                        "Unexpected empty `frames` list on AnimSet: '{}', TileDef: '{tile_def_kind}' - '{tile_def_name}'",
                        self.name
                    );
                }
            }
            AnimSetFramesSource::Files(frame_count) => {
                // Frames is empty; each image file is expected to follow
                // the naming convention: "frame[N].png". Expect to load up
                // to `frame_count` images.
                //
                // "frames_source": { "Files": 2 } // look for frame0.png, frame1.png

                if !self.frames.is_empty() {
                    log::error!(
                        log::channel!("tileset"),
                        "Cannot specify both `frames` and `frames_source`. AnimSet: '{}', TileDef: '{tile_def_kind}' - '{tile_def_name}'",
                        self.name
                    );
                    return false;
                }

                for frame_index in 0..*frame_count {
                    let mut frame =
                        TileSprite { name: format_fixed_string!(24, "frame{frame_index}"), ..Default::default() };

                    Self::load_frame_texture(
                        &mut frame,
                        tex_cache,
                        tex_atlas,
                        tile_set_path_with_category,
                        variation_name,
                        &self.name,
                        tile_def_name,
                        skip_loading_textures,
                    );

                    if self.mirror {
                        frame.tex_info.coords.mirror();
                    }

                    self.frames.push(frame);
                }
            }
            AnimSetFramesSource::CopyAllFrom(_) => {
                // Resolved later by resolve_frame_references().
                if !self.frames.is_empty() {
                    log::error!(
                        log::channel!("tileset"),
                        "Cannot specify both `frames` and `frames_source`. AnimSet: '{}', TileDef: '{tile_def_kind}' - '{tile_def_name}'",
                        self.name
                    );
                    return false;
                }
            }
            AnimSetFramesSource::CopyFrom(_) => {
                // Resolved later by resolve_frame_references().
                // NOTE: self.frames may contain both @anim_set references or explicit frame image names.
            }
        }

        true
    }

    fn resolve_frame_references(
        &mut self,
        tex_cache: &mut TextureCache,
        tex_atlas: &mut impl TextureAtlas,
        tile_set_path_with_category: PathRef,
        tile_def_name: &str,
        tile_def_kind: TileKind,
        variation: &TileVariation,
        skip_loading_textures: bool,
    ) -> bool {
        fn find_anim_set<'a>(variation: &'a TileVariation, anim_set_name: &str) -> Option<&'a TileAnimSet> {
            (&variation.anim_sets).into_iter().find(|&anim_set| anim_set.name == anim_set_name)
        }

        match &self.frames_source {
            AnimSetFramesSource::CopyAllFrom(anim_set_name) => {
                // Copy all from specified anim set.
                //
                // "frames_source": { "CopyAllFrom": "idle_se" }

                if self.name == *anim_set_name {
                    log::error!(
                        log::channel!("tileset"),
                        "AnimSet `frames_source` cannot reference self! '{anim_set_name}'"
                    );
                    return false;
                }

                let src_anim_set = find_anim_set(variation, anim_set_name);
                if src_anim_set.is_none() {
                    log::error!(
                        log::channel!("tileset"),
                        "Couldn't find AnimSet '{anim_set_name}' to copy frames from for '{}'.",
                        self.name
                    );
                    return false;
                }

                self.frames = src_anim_set.unwrap().frames.clone();

                if self.mirror {
                    for frame in &mut self.frames {
                        frame.tex_info.coords.mirror();
                    }
                }
            }
            AnimSetFramesSource::CopyFrom(anim_set_name) => {
                // Copy some frames from specified anim set and potentially load new images.
                //
                // "frames_source": { "CopyFrom": "idle_se" },
                // "frames": [ {"name": "frame0"}, {"name": "@1"} ]

                if self.name == *anim_set_name {
                    log::error!(
                        log::channel!("tileset"),
                        "AnimSet `frames_source` cannot reference self! '{anim_set_name}'"
                    );
                    return false;
                }

                let src_anim_set = find_anim_set(variation, anim_set_name);
                if src_anim_set.is_none() {
                    log::error!(
                        log::channel!("tileset"),
                        "Couldn't find AnimSet '{anim_set_name}' to copy frames from for '{}'.",
                        self.name
                    );
                    return false;
                }

                for (frame_index, frame) in self.frames.iter_mut().enumerate() {
                    if frame.name.is_empty() {
                        log::error!(
                            log::channel!("tileset"),
                            "Missing sprite frame name for index [{frame_index}]. AnimSet: '{}', TileDef: '{tile_def_kind}' - '{tile_def_name}'",
                            self.name
                        );
                        return false;
                    }

                    if frame.name.starts_with('@') {
                        // Is a reference to a frame of `src_anim_set`. Index follows the @ sign.
                        let src_frame_index: Option<usize> =
                            frame.name.strip_prefix('@').map(|num_str| num_str.parse().unwrap_or_default());

                        if src_frame_index.is_none() {
                            log::error!(
                                log::channel!("tileset"),
                                "Invalid frame index after '@' sign when copying frame [{frame_index}] for '{}'.",
                                self.name
                            );
                            return false;
                        }

                        let src_idx = src_frame_index.unwrap();
                        let src_frames = &src_anim_set.unwrap().frames;
                        if src_idx >= src_frames.len() {
                            log::error!(
                                log::channel!("tileset"),
                                "Out-of-bounds frame index after '@' sign when copying frame [{frame_index}] for '{}'.",
                                self.name
                            );
                            return false;
                        }

                        *frame = src_frames[src_idx].clone();
                    } else {
                        // Load a new unique image file.
                        Self::load_frame_texture(
                            frame,
                            tex_cache,
                            tex_atlas,
                            tile_set_path_with_category,
                            &variation.name,
                            &self.name,
                            tile_def_name,
                            skip_loading_textures,
                        );
                    }

                    if self.mirror {
                        frame.tex_info.coords.mirror();
                    }
                }

                if self.frames.is_empty() {
                    log::warning!(
                        log::channel!("tileset"),
                        "Unexpected empty `frames` list on AnimSet: '{}', TileDef: '{tile_def_kind}' - '{tile_def_name}'",
                        self.name
                    );
                }
            }
            _ => {}
        }

        true
    }

    fn load_frame_texture(
        frame: &mut TileSprite,
        tex_cache: &mut TextureCache,
        tex_atlas: &mut impl TextureAtlas,
        tile_set_path_with_category: PathRef,
        variation_name: &str,
        anim_set_name: &str,
        tile_def_name: &str,
        skip_loading_textures: bool,
    ) {
        debug_assert!(!frame.name.is_empty());
        frame.hash = hash::fnv1a_from_str(&frame.name);

        if skip_loading_textures {
            return; // Debug early out.
        }

        // Path format:
        //  <layer>/<category>/<tile_name>/<variation>/<anim_set>/<frame[N]>.png

        // <layer>/<category>/<tile_name>/
        let mut texture_path: AssetPath = tile_set_path_with_category.join(tile_def_name);

        // Do we have a variation? If not the anim_set name follows directly.
        // + <variation>/
        if !variation_name.is_empty() {
            texture_path.push(variation_name);
        }

        // Do we have an anim_set? If not the sprite frame image follows directly.
        // + <anim_set>/
        if !anim_set_name.is_empty() {
            texture_path.push(anim_set_name);
        }

        // + <frame[N]>.png
        texture_path.push(frame.name);
        texture_path.set_extension("png");

        frame.tex_info = tex_atlas.load_texture(tex_cache, (&texture_path).into());
    }
}

// ----------------------------------------------
// TileVariation
// ----------------------------------------------

#[derive(Clone, Deserialize)]
pub struct TileVariation {
    // Variation name is optional for Terrain and Units.
    #[serde(default)]
    pub name: String,

    // Hash of `name`, computed post-load.
    #[serde(skip)]
    pub hash: StringHash,

    // AnimSet may contain one or more animation frames.
    pub anim_sets: SmallVec<[TileAnimSet; 1]>,

    // Optional draw offset applied to the isometric tile coordinated before rendering.
    #[serde(default)]
    pub iso_offset: Vec2,

    // For a tile whose variations the player picks (TileDef::pick_variation): its button's label
    // and tooltip in the build palette, as Realm text keys (empty: the name in title case, and no
    // tooltip), and the realms it's offered in (empty: every realm). A shrine's or a temple's are
    // its patron's (docs/plans/faith.md, §2a).
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub tooltip: String,
    #[serde(default)]
    pub realms: SmallVec<[Realm; 1]>,
}

impl TileVariation {
    // Whether the build palette offers it in a game of `realm`.
    #[inline]
    pub fn is_offered_in(&self, realm: Realm) -> bool {
        self.realms.is_empty() || self.realms.contains(&realm)
    }

    // Its label in the build palette, in the current language.
    pub fn label_text(&self) -> String {
        if self.label.is_empty() {
            common::fixed_string::snake_case_to_title::<128>(&self.name).to_string()
        } else {
            engine::ui::text::get(engine::ui::text::UiTextCategory::Realm, &self.label).to_string()
        }
    }

    // Its tooltip in the build palette, if it has one.
    pub fn tooltip_text(&self) -> Option<String> {
        (!self.tooltip.is_empty())
            .then(|| engine::ui::text::get(engine::ui::text::UiTextCategory::Realm, &self.tooltip).to_string())
    }
}

// ----------------------------------------------
// TileDef
// ----------------------------------------------

#[derive(Deserialize)]
pub struct TileDef {
    // Friendly display name.
    pub name: String,

    // Hash of `name`, computed post-load.
    #[serde(skip)]
    pub hash: StringHash,

    // Logical size for the tile map. Always a multiple of the base tile size.
    // Optional for Terrain tiles (always = BASE_TILE_SIZE), required otherwise.
    #[serde(default = "default_tile_size")]
    pub logical_size: Size,

    // Draw size for tile rendering. Can be any size ratio.
    // Optional in serialized data. Defaults to the value of `logical_size` if missing.
    #[serde(default)]
    pub draw_size: Size,

    // Tint color is optional in serialized data. Default to white if missing.
    #[serde(default)]
    pub color: Color,

    // Tile variations for buildings.
    // SmallVec optimizes for Terrain/Units with single variation.
    // Left out when `variations_of` names the def they're copied from.
    #[serde(default)]
    pub variations: SmallVec<[TileVariation; 1]>,

    // Another def of the same category whose variations, sprites included, this one takes in
    // place of its own (listed before it): the canal draws with the water tile's shores.
    #[serde(default)]
    pub variations_of: String,

    // Set when the variations were copied from `variations_of`, loaded already.
    #[serde(skip)]
    variations_copied: bool,

    // True if the tile fully occludes the terrain tiles below, so we can cull them.
    // Defaults to true. Ignored for Terrain.
    #[serde(default = "default_occludes_terrain")]
    pub occludes_terrain: bool,

    // If true, always select a random variation when placing this tile.
    #[serde(default)]
    pub randomize_placement: bool,

    // If true, the player picks the variation in the build palette (a submenu of its variations
    // offered in the game's realm), and placement builds that one: a shrine's or a temple's patron
    // (docs/plans/faith.md, §2a). Placed without a pick, it gets a random one of those offered.
    #[serde(default)]
    pub pick_variation: bool,

    // True if this is an aerial/flying object (e.g. bird).
    #[serde(default)]
    pub flying_object: bool,

    // A unit that sails (the trade ship, crate::trade::ships): placed and moving on open water only,
    // never on land or a canal. Optional.
    #[serde(default)]
    pub sails: bool,

    #[serde(default = "default_path_kind")]
    pub path_kind: PathNodeKind,

    #[serde(default = "default_path_kind")]
    pub required_proximity: PathNodeKind,

    // Cost/price to place this tile in the world. Optional, can be zero.
    #[serde(default)]
    pub cost: u32,

    // Construction materials taken from the city's storage yards when the player places the
    // tile, on top of `cost`, e.g. `{ "Wood": 6, "Bricks": 8 }`. Optional.
    #[serde(default)]
    pub materials: ConstructionMaterials,

    // Gold a finished building costs to keep per year, charged a twelfth each month
    // (sim::finance). Optional, can be zero.
    #[serde(default)]
    pub upkeep: u32,

    // How long the tile takes to build. Optional: Basic for buildings, Instant for the rest.
    // See construction_tier().
    #[serde(default)]
    construction: Option<ConstructionTier>,

    // Building sector; Also name of UI tile palette button this tile displays under.
    #[serde(default)]
    pub sector: TileSector,

    // Stops the river's flood (crate::floods): a dyke. The flood never fills the cell, and one
    // that reaches it may breach it (docs/plans/seasons-floods.md, §4). Optional.
    #[serde(default)]
    pub blocks_floods: bool,

    // Placed only beside a dyke: a cell next to its footprint (four neighbours) whose terrain
    // blocks floods (a sluice gate, crate::farms). Optional.
    #[serde(default)]
    pub requires_dyke: bool,

    // Placed only near rock: rocks or rubble (TileKind::Rocks) within ROCKS_REACH cells of its
    // footprint (a quarry, docs/plans/monuments.md, decision Q9). Optional.
    #[serde(default)]
    pub requires_rocks: bool,

    // Placed only where a road crosses a wall (a gatehouse, crate::defence): on a road cell with a
    // wall piece on both sides along one axis. Optional.
    #[serde(default)]
    pub requires_wall: bool,

    // Placed only beside a wall piece, a cell next to its footprint (four neighbours), on a piece of
    // the wall (which makes way for it) or not: a tower (crate::defence::towers, decision Q8).
    // Optional.
    #[serde(default)]
    pub on_or_beside_wall: bool,

    // Placed on open water at the shore (not a canal): its footprint on water, beside land. Its
    // variations are the bank it faces, `north_bank`, `south_bank`, `east_bank` and `west_bank`,
    // picked as it's placed (tile::water::update_port_wharf_orientation): the fishing wharf, the
    // dock. Optional.
    #[serde(default)]
    pub on_shore: bool,

    // Placed on open water (not a canal), anywhere on it: river stakes (crate::defence::naval). Optional.
    #[serde(default)]
    pub on_water: bool,

    // How the tile shows on the minimap: its class (Building, Field, Plaza, Decor, None), a
    // landmark icon and a colour override. Optional: see tile::minimap::model.
    #[serde(default)]
    pub minimap: Option<MinimapTileDef>,

    // Tile kind & archetype combined, also defines which layer the tile can be placed on.
    // Resolved post-load based on layer and category.
    #[serde(skip, default = "default_tile_kind")]
    kind: TileKind,

    // Internal runtime index into TileCategory.
    #[serde(skip)]
    category_tiledef_index: u32,

    // Internal runtime index into TileSet.
    #[serde(skip)]
    tileset_category_index: u32,
}

impl TileDef {
    // How long the tile takes to build: its own tier if it has one, else Basic for buildings
    // and Instant for everything else.
    pub fn construction_tier(&self) -> ConstructionTier {
        self.construction.unwrap_or(if self.is(TileKind::Building) {
            ConstructionTier::Basic
        } else {
            ConstructionTier::Instant
        })
    }

    // True if placing the tile costs anything: gold or materials.
    #[inline]
    pub fn has_cost(&self) -> bool {
        self.cost != 0 || !self.materials.is_empty()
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
    pub fn is(&self, kinds: TileKind) -> bool {
        self.kind.intersects(kinds)
    }

    #[inline]
    pub fn is_house(&self) -> bool {
        self.sector == TileSector::Housing
    }

    #[inline]
    pub fn is_vacant_lot(&self) -> bool {
        self.path_kind.is_vacant_lot()
    }

    #[inline]
    pub fn is_road(&self) -> bool {
        self.path_kind.is_road()
    }

    #[inline]
    pub fn is_harvestable_prop(&self) -> bool {
        self.path_kind.is_harvestable_prop()
    }

    #[inline]
    pub fn is_valid(&self) -> bool {
        !self.kind.is_empty() && self.logical_size.is_valid() && self.draw_size.is_valid()
    }

    #[inline]
    pub fn flags(&self) -> TileFlags {
        let mut flags = TileFlags::empty();
        flags.set(TileFlags::OccludesTerrain, self.occludes_terrain);
        flags.set(TileFlags::RandomizePlacement, self.randomize_placement);
        flags.set(TileFlags::SettlersSpawnPoint, self.path_kind.intersects(PathNodeKind::SettlersSpawnPoint));
        flags
    }

    #[inline]
    pub fn size_in_cells(&self) -> Size {
        // `logical_size` is assumed to be a multiple of the base tile size.
        Size::new(self.logical_size.width / BASE_TILE_WIDTH_I32, self.logical_size.height / BASE_TILE_HEIGHT_I32)
    }

    #[inline]
    pub fn occupies_multiple_cells(&self) -> bool {
        let size = self.size_in_cells();
        size.width > 1 || size.height > 1 // Multi-cell building?
    }

    #[inline]
    pub fn cell_range(&self, start_cell: Cell) -> CellRange {
        // Buildings can occupy multiple cells; Find which ones:
        let size = self.size_in_cells();
        let end_cell = Cell::new(start_cell.x + size.width - 1, start_cell.y + size.height - 1);
        CellRange::new(start_cell, end_cell)
    }

    #[inline]
    pub fn icon_sprite(&self, variation_index: usize) -> TileIconSprite {
        let tex_info = self.texture_by_index(variation_index, 0, 0);
        TileIconSprite { tex_info, size: self.draw_size }
    }

    #[inline]
    pub fn texture_by_index(&self, variation_index: usize, anim_set_index: usize, frame_index: usize) -> TileTexInfo {
        if let Some(frame) = self.anim_frame_by_index(variation_index, anim_set_index, frame_index) {
            return frame.tex_info;
        }
        TileTexInfo::default()
    }

    #[inline]
    pub fn anim_frame_by_index(
        &self,
        variation_index: usize,
        anim_set_index: usize,
        frame_index: usize,
    ) -> Option<&TileSprite> {
        if let Some(anim_set) = self.anim_set_by_index(variation_index, anim_set_index)
            && frame_index < anim_set.frames.len()
        {
            return Some(&anim_set.frames[frame_index]);
        }
        None
    }

    #[inline]
    pub fn anim_set_by_index(&self, variation_index: usize, anim_set_index: usize) -> Option<&TileAnimSet> {
        if variation_index >= self.variations.len() {
            return None;
        }

        let variation = &self.variations[variation_index];
        if anim_set_index >= variation.anim_sets.len() {
            return None;
        }

        Some(&variation.anim_sets[anim_set_index])
    }

    #[inline]
    pub fn anim_sets_count(&self, variation_index: usize) -> usize {
        if variation_index >= self.variations.len() {
            return 0;
        }
        self.variations[variation_index].anim_sets.len()
    }

    #[inline]
    pub fn anim_frames_count(&self, variation_index: usize, anim_set_index: usize) -> usize {
        if variation_index >= self.variations.len() {
            return 0;
        }
        let variation = &self.variations[variation_index];
        if anim_set_index >= variation.anim_sets.len() {
            return 0;
        }
        variation.anim_sets[anim_set_index].frames.len()
    }

    #[inline]
    pub fn anim_set_name(&self, variation_index: usize, anim_set_index: usize) -> &str {
        if variation_index >= self.variations.len() {
            return "";
        }
        let variation = &self.variations[variation_index];
        if anim_set_index >= variation.anim_sets.len() {
            return "";
        }
        &variation.anim_sets[anim_set_index].name
    }

    #[inline]
    pub fn variation_name(&self, variation_index: usize) -> &str {
        if variation_index >= self.variations.len() {
            return "";
        }
        &self.variations[variation_index].name
    }

    #[inline]
    pub fn has_variations(&self) -> bool {
        self.variations.len() > 1
    }

    // The indices of the variations the build palette offers in a game of `realm`, in order: every
    // one for a tile whose variations the player doesn't pick.
    pub fn offered_variations(&self, realm: Realm) -> SmallVec<[usize; 8]> {
        self.variations
            .iter()
            .enumerate()
            .filter(|(_, variation)| !self.pick_variation || variation.is_offered_in(realm))
            .map(|(index, _)| index)
            .collect()
    }

    // The index of the variation named `name`.
    pub fn find_variation(&self, name: &str) -> Option<usize> {
        self.variations.iter().position(|variation| variation.name == name)
    }

    fn post_load(
        &mut self,
        tex_cache: &mut TextureCache,
        tex_atlas: &mut impl TextureAtlas,
        tile_set_path_with_category: PathRef,
        layer: TileMapLayerKind,
        category_hash: StringHash,
        skip_loading_textures: bool,
    ) -> bool {
        debug_assert!(self.hash != hash::NULL_HASH);
        debug_assert!(category_hash != hash::NULL_HASH);

        let archetype = layer.to_tile_archetype_kind();
        let specialized_type = {
            if layer == TileMapLayerKind::Objects {
                TileKind::specialized_kind_for_category(category_hash)
            } else {
                TileKind::empty() // No specialization for Terrain.
            }
        };

        self.kind = archetype | specialized_type;

        if self.name.is_empty() {
            log::error!(log::channel!("tileset"), "TileDef '{}' name is missing! A name is required.", self.kind);
            return false;
        }

        if !self.logical_size.is_valid() {
            log::error!(log::channel!("tileset"), "Invalid/missing TileDef logical size: '{}' - '{}'", self.kind, self.name);
            return false;
        }

        if (self.logical_size.width % BASE_TILE_WIDTH_I32) != 0 || (self.logical_size.height % BASE_TILE_HEIGHT_I32) != 0 {
            log::error!(
                log::channel!("tileset"),
                "Invalid TileDef logical size ({})! Must be a multiple of BASE_TILE_SIZE: '{}' - '{}'",
                self.logical_size,
                self.kind,
                self.name
            );
            return false;
        }

        if self.is(TileKind::Terrain) {
            // For terrain logical_size must be BASE_TILE_SIZE.
            if self.logical_size != BASE_TILE_SIZE_I32 {
                log::error!(
                    log::channel!("tileset"),
                    "Terrain TileDef logical size must be equal to BASE_TILE_SIZE: '{}' - '{}'",
                    self.kind,
                    self.name
                );
                return false;
            }
            self.occludes_terrain = false;
        }

        if !self.draw_size.is_valid() {
            // Default to logical_size.
            self.draw_size = self.logical_size;
        }

        if self.variations.is_empty() {
            log::error!(
                log::channel!("tileset"),
                "At least one variation is required! TileDef: '{}' - '{}'",
                self.kind,
                self.name
            );
            return false;
        }

        // Variations copied from another def were loaded with it.
        if self.variations_copied {
            return true;
        }

        // Validate deserialized data and resolve texture handles:
        for variation in &mut self.variations {
            variation.hash = hash::fnv1a_from_str(&variation.name);

            for anim_set in &mut variation.anim_sets {
                if !anim_set.post_load(
                    tex_cache,
                    tex_atlas,
                    tile_set_path_with_category,
                    &variation.name,
                    &self.name,
                    self.kind,
                    skip_loading_textures,
                ) {
                    return false;
                }
            }
        }

        // Once all variations are loaded we can resolve any frame references/copies.
        for v in 0..self.variations.len() {
            // NOTE: Need this temporary to deal with borrow issues.
            // resolve_frame_references will never allow referencing
            // self, only other variations, so this is safe.
            let mut variation = RawPtr::from_ref(&self.variations[v]);

            for anim_set in &mut variation.as_mut().anim_sets {
                if !anim_set.resolve_frame_references(
                    tex_cache,
                    tex_atlas,
                    tile_set_path_with_category,
                    &self.name,
                    self.kind,
                    &self.variations[v],
                    skip_loading_textures,
                ) {
                    return false;
                }
            }
        }

        true
    }
}

// ----------------------------------------------
// Deserialization defaults
// ----------------------------------------------

#[inline]
const fn default_tile_kind() -> TileKind {
    TileKind::empty()
}

#[inline]
const fn default_tile_size() -> Size {
    BASE_TILE_SIZE_I32
}

#[inline]
const fn default_occludes_terrain() -> bool {
    true
}

#[inline]
const fn default_path_kind() -> PathNodeKind {
    PathNodeKind::empty()
}

#[inline]
const fn default_looping_anim() -> bool {
    true
}

// ----------------------------------------------
// EditableTileDef
// ----------------------------------------------

// This allows returning a mutable TileDef reference in
// try_get_editable_tile_def() for runtime editing purposes. We only require
// this functionality for debug and development.
type EditableTileDef = Mutable<TileDef>;

// ----------------------------------------------
// TileCategory
// ----------------------------------------------

#[derive(Deserialize)]
pub struct TileCategory {
    pub name: String, // E.g.: buildings, props, units, etc...

    #[serde(skip)]
    pub hash: StringHash, // Hash of `name`, computed post-load.

    // List of associated tiles.
    tile_defs: Vec<EditableTileDef>,

    // Internal runtime index into TileSet.
    #[serde(skip)]
    tileset_category_index: u32,

    // Maps from tile name to TileDef index in self.tiles[].
    #[serde(skip)]
    mapping: PreHashedKeyMap<StringHash, usize>,
}

impl TileCategory {
    pub fn is_empty(&self) -> bool {
        self.tile_defs.is_empty()
    }

    pub fn find_tile_def_by_name(&self, tile_name: &str) -> Option<&TileDef> {
        let tile_name_hash: StringHash = hash::fnv1a_from_str(tile_name);
        let entry_index = match self.mapping.get(&tile_name_hash) {
            Some(entry_index) => *entry_index,
            None => {
                log::error!(
                    log::channel!("tileset"),
                    "TileCategory '{}': Couldn't find TileDef for '{}'.",
                    self.name,
                    tile_name
                );
                return None;
            }
        };
        Some(&self.tile_defs[entry_index])
    }

    // Like find_tile_def_by_hash, without logging a missing tile def.
    #[inline]
    pub fn try_find_tile_def_by_hash(&self, tile_name_hash: StringHash) -> Option<&TileDef> {
        let entry_index = *self.mapping.get(&tile_name_hash)?;
        Some(&self.tile_defs[entry_index])
    }

    pub fn find_tile_def_by_hash(&self, tile_name_hash: StringHash) -> Option<&TileDef> {
        let entry_index = match self.mapping.get(&tile_name_hash) {
            Some(entry_index) => *entry_index,
            None => {
                log::error!(
                    log::channel!("tileset"),
                    "TileCategory '{}': Couldn't find TileDef for '{:#X}'.",
                    self.name,
                    tile_name_hash
                );
                return None;
            }
        };
        Some(&self.tile_defs[entry_index])
    }

    pub fn for_each_tile_def<F>(&'static self, mut visitor_fn: F)
    where
        F: FnMut(&'static TileDef) -> bool,
    {
        for editable_def in &self.tile_defs {
            let should_continue = visitor_fn(editable_def);
            if !should_continue {
                return;
            }
        }
    }

    fn post_load(
        &mut self,
        tex_cache: &mut TextureCache,
        tex_atlas: &mut impl TextureAtlas,
        tile_set_path: PathRef,
        layer: TileMapLayerKind,
        skip_loading_textures: bool,
    ) -> bool {
        debug_assert!(self.mapping.is_empty());
        debug_assert!(self.hash != hash::NULL_HASH);

        if self.name.is_empty() {
            log::error!(log::channel!("tileset"), "TileCategory name is missing! A name is required.");
            return false;
        }

        let tile_set_path_with_category = AssetPath::from_ref(tile_set_path).join(&self.name);

        for index in 0..self.tile_defs.len() {
            // A def that takes another's variations (`variations_of`) copies them once that one,
            // listed before it, has loaded them.
            let source_name = self.tile_defs[index].as_ref().variations_of.clone();
            if !source_name.is_empty() {
                let (before, rest) = self.tile_defs.split_at(index);
                let source = before.iter().map(|def| def.as_ref()).find(|def| def.name == source_name);
                match source {
                    Some(source) if !source.variations.is_empty() => {
                        let tile_def = rest[0].as_mut();
                        tile_def.variations = source.variations.clone();
                        tile_def.variations_copied = true;
                    }
                    _ => {
                        log::error!(
                            log::channel!("tileset"),
                            "TileCategory '{}': TileDef '{}' takes the variations of '{source_name}', which isn't listed before it.",
                            self.name,
                            self.tile_defs[index].as_ref().name
                        );
                        continue;
                    }
                }
            }

            let tile_def = self.tile_defs[index].as_mut();

            if tile_def.name.is_empty() {
                log::error!(
                    log::channel!("tileset"),
                    "TileCategory '{}': Invalid empty TileDef name! Index: [{index}]",
                    self.name
                );
                continue;
            }

            tile_def.category_tiledef_index = index as u32;
            tile_def.tileset_category_index = self.tileset_category_index;

            let tile_name_hash = hash::fnv1a_from_str(&tile_def.name);
            tile_def.hash = tile_name_hash;

            if !tile_def.post_load(
                tex_cache,
                tex_atlas,
                (&tile_set_path_with_category).into(),
                layer,
                self.hash,
                skip_loading_textures,
            ) {
                continue;
            }

            if tile_def.kind.is_empty() {
                log::error!(
                    log::channel!("tileset"),
                    "TileCategory '{}': Invalid empty TileDef kind! Index: [{index}]",
                    self.name
                );
                continue;
            }

            if self.mapping.insert(tile_name_hash, index).is_some() {
                log::error!(
                    log::channel!("tileset"),
                    "TileCategory '{}': An entry for key '{}' ({:#X}) already exists at index: {index}!",
                    self.name,
                    tile_def.name,
                    tile_name_hash
                );
            }
        }

        true
    }
}

// ----------------------------------------------
// TileSet
// ----------------------------------------------

#[derive(Deserialize)]
pub struct TileSet {
    // Layer, e.g.: Terrain, Object.
    // Also internal runtime index into TileSets.
    pub layer: TileMapLayerKind,

    // List of associated categories.
    categories: Vec<TileCategory>,

    // Maps from category name to TileCategory index in self.categories[].
    #[serde(skip)]
    mapping: PreHashedKeyMap<StringHash, usize>,
}

impl TileSet {
    fn new(layer: TileMapLayerKind) -> Self {
        Self { layer, categories: Vec::new(), mapping: PreHashedKeyMap::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.categories.is_empty()
    }

    pub fn find_category_by_name(&self, category_name: &str) -> Option<&TileCategory> {
        let category_name_hash: StringHash = hash::fnv1a_from_str(category_name);
        let entry_index = match self.mapping.get(&category_name_hash) {
            Some(entry_index) => *entry_index,
            None => {
                log::error!(
                    log::channel!("tileset"),
                    "TileSet '{}': Couldn't find TileCategory for '{}'.",
                    self.layer,
                    category_name
                );
                return None;
            }
        };
        Some(&self.categories[entry_index])
    }

    // Like find_category_by_hash, without logging a missing category.
    #[inline]
    pub fn try_find_category_by_hash(&self, category_name_hash: StringHash) -> Option<&TileCategory> {
        self.mapping.get(&category_name_hash).map(|&entry_index| &self.categories[entry_index])
    }

    pub fn find_category_by_hash(&self, category_name_hash: StringHash) -> Option<&TileCategory> {
        let entry_index = match self.mapping.get(&category_name_hash) {
            Some(entry_index) => *entry_index,
            None => {
                log::error!(
                    log::channel!("tileset"),
                    "TileSet '{}': Couldn't find TileCategory for '{:#X}'.",
                    self.layer,
                    category_name_hash
                );
                return None;
            }
        };
        Some(&self.categories[entry_index])
    }

    fn post_load(
        &mut self,
        tex_cache: &mut TextureCache,
        tex_atlas: &mut impl TextureAtlas,
        tile_set_path: PathRef,
        skip_loading_textures: bool,
    ) -> bool {
        debug_assert!(self.mapping.is_empty());

        for (index, category) in self.categories.iter_mut().enumerate() {
            if category.name.is_empty() {
                log::error!(
                    log::channel!("tileset"),
                    "TileSet '{}': Invalid empty category name! Index: [{index}]",
                    self.layer
                );
                continue;
            }

            category.tileset_category_index = index as u32;

            let category_name_hash = hash::fnv1a_from_str(&category.name);
            category.hash = category_name_hash;

            if !category.post_load(tex_cache, tex_atlas, tile_set_path, self.layer, skip_loading_textures) {
                continue;
            }

            if self.mapping.insert(category_name_hash, index).is_some() {
                log::error!(
                    log::channel!("tileset"),
                    "TileSet '{}': An entry for key '{}' ({:#X}) already exists at index: {index}!",
                    self.layer,
                    category.name,
                    category_name_hash
                );
            }
        }

        true
    }
}

// ----------------------------------------------
// TileDefHandle
// ----------------------------------------------

// Runtime-suitable handle. Stores raw indices for fast access.
// Should not be used in serialized data as indices are not
// guaranteed to be stable across TileSet versions.
//
// Stores:
//  (tileset_index, tileset_category_index, category_tiledef_index)
//
#[derive(Copy, Clone, PartialEq, Eq)]
pub struct TileDefHandle(u16, u16, u16);

impl TileDefHandle {
    #[inline]
    pub fn new(tile_set: &TileSet, tile_category: &TileCategory, tile_def: &TileDef) -> Self {
        Self(
            tile_set.layer as u16,
            tile_category.tileset_category_index.try_into().expect("Index cannot fit in a u16"),
            tile_def.category_tiledef_index.try_into().expect("Index cannot fit in a u16"),
        )
    }

    #[inline]
    pub fn from_tile_def(tile_def: &TileDef) -> Self {
        Self(
            tile_def.layer_kind() as u16,
            tile_def.tileset_category_index.try_into().expect("Index cannot fit in a u16"),
            tile_def.category_tiledef_index.try_into().expect("Index cannot fit in a u16"),
        )
    }
}

// ----------------------------------------------
// SerializableTileDefHandle
// ----------------------------------------------

// TileDef handle suitable for serialization to/from file.
// Stable across TileSet versions.
//
// Stores:
//  (tileset_index, category_hash, tile_def_hash)
//
#[derive(Copy, Clone, Serialize, Deserialize)]
pub struct SerializableTileDefHandle(u8, u64, u64);

impl SerializableTileDefHandle {
    #[inline]
    pub fn new(tile_set: &TileSet, tile_category: &TileCategory, tile_def: &TileDef) -> Self {
        let tileset_index = tile_set.layer as u8;
        Self(tileset_index, tile_category.hash, tile_def.hash)
    }

    #[inline]
    pub fn from_tile_def(tile_def: &'static TileDef) -> Self {
        let tileset_index = tile_def.layer_kind() as u8;
        let category_hash = TileSets::get().find_category_for_tile_def(tile_def).unwrap().hash;
        Self(tileset_index, category_hash, tile_def.hash)
    }

    #[inline]
    pub fn from_tile_def_handle(handle: TileDefHandle) -> Self {
        let tile_def = TileSets::get().handle_to_tile_def(handle).unwrap();
        Self::from_tile_def(tile_def)
    }
}

// ----------------------------------------------
// TileSets
// ----------------------------------------------

pub struct TileSets {
    sets: [TileSet; TILE_MAP_LAYER_COUNT],
}

impl TileSets {
    // The tile def named `name` in a layer, whatever its category, quietly (None if there's none).
    pub fn find_tile_def_in_layer(&'static self, layer: TileMapLayerKind, name: &str) -> Option<&'static TileDef> {
        let hash = hash::fnv1a_from_str(name);
        let mut found = None;
        self.for_each_category(|set, category| {
            if set.layer == layer {
                found = category.try_find_tile_def_by_hash(hash);
            }
            found.is_none()
        });
        found
    }

    // The tile def named `name` in the terrain or the objects layer.
    pub fn find_tile_def_in_any_layer(&'static self, name: &str) -> Option<&'static TileDef> {
        self.find_tile_def_in_layer(TileMapLayerKind::Terrain, name)
            .or_else(|| self.find_tile_def_in_layer(TileMapLayerKind::Objects, name))
    }

    pub fn load(
        tex_cache: &mut TextureCache,
        use_packed_texture_atlas: bool,
        skip_loading_tile_sets: bool,
        skip_loading_textures: bool,
    ) -> &'static Self {
        let mut instance = Self {
            sets: [
                TileSet::new(TileMapLayerKind::Terrain), // 0
                TileSet::new(TileMapLayerKind::Objects), // 1
            ],
        };

        if !skip_loading_tile_sets {
            instance.load_all_layers(tex_cache, use_packed_texture_atlas, skip_loading_textures);
        }

        TileSets::initialize(instance); // Set global instance.
        TileSets::get()
    }

    pub fn is_empty(&'static self) -> bool {
        self.sets.is_empty()
    }

    #[inline]
    pub fn handle_to_tile_def(&'static self, handle: TileDefHandle) -> Option<&'static TileDef> {
        let set_idx = handle.0 as usize; // TileSet index into TileSets.
        let cat_idx = handle.1 as usize; // TileCategory index into TileSet.
        let tile_idx = handle.2 as usize; // TileDef index into TileCategory.

        if set_idx >= self.sets.len() {
            return None;
        }

        let set = &self.sets[set_idx];
        if cat_idx >= set.categories.len() {
            return None;
        }

        let cat = &set.categories[cat_idx];
        if tile_idx >= cat.tile_defs.len() {
            return None;
        }

        let tile_def = &*cat.tile_defs[tile_idx];

        debug_assert!(set.layer as usize == set_idx);
        debug_assert!(cat.tileset_category_index as usize == cat_idx);
        debug_assert!(tile_def.tileset_category_index as usize == cat_idx);
        debug_assert!(tile_def.category_tiledef_index as usize == tile_idx);

        Some(tile_def)
    }

    #[inline]
    pub fn serializable_handle_to_tile_def(&'static self, handle: SerializableTileDefHandle) -> Option<&'static TileDef> {
        let set_idx = handle.0; // TileSet index into TileSets, same as layer kind.
        let category_hash = handle.1; // TileCategory name hash.
        let tile_def_hash = handle.2; // TileDef name hash.

        let layer = TileMapLayerKind::try_from(set_idx).expect("Invalid TileSet index / layer kind!");

        self.find_tile_def_by_hash(layer, category_hash, tile_def_hash)
    }

    pub fn find_category_for_tile_def(&'static self, tile_def: &'static TileDef) -> Option<&'static TileCategory> {
        let layer_idx = tile_def.layer_kind() as usize;
        let set_idx = tile_def.tileset_category_index as usize;
        let cat_idx = tile_def.category_tiledef_index as usize;

        let set = &self.sets[layer_idx];
        if set_idx >= set.categories.len() {
            return None;
        }

        let cat = &self.sets[layer_idx].categories[set_idx];
        if cat_idx >= cat.tile_defs.len() {
            return None;
        }

        debug_assert!(cat.tile_defs[cat_idx].category_tiledef_index == tile_def.category_tiledef_index);
        debug_assert!(cat.tile_defs[cat_idx].tileset_category_index == tile_def.tileset_category_index);
        Some(cat)
    }

    pub fn find_set_for_tile_def(&'static self, tile_def: &'static TileDef) -> Option<&'static TileSet> {
        let layer = tile_def.layer_kind();
        let set = &self.sets[layer as usize];
        debug_assert!(set.layer == layer);
        Some(set)
    }

    pub fn find_set_by_layer(&'static self, layer: TileMapLayerKind) -> Option<&'static TileSet> {
        let index = layer as usize;

        if index >= self.sets.len() {
            return None;
        }
        if self.sets[index].layer != layer {
            return None;
        }

        Some(&self.sets[index])
    }

    pub fn find_category_by_name(
        &'static self,
        layer: TileMapLayerKind,
        category_name: &str,
    ) -> Option<&'static TileCategory> {
        let set = self.find_set_by_layer(layer)?;
        set.find_category_by_name(category_name)
    }

    pub fn find_category_by_hash(
        &'static self,
        layer: TileMapLayerKind,
        category_name_hash: StringHash,
    ) -> Option<&'static TileCategory> {
        let set = self.find_set_by_layer(layer)?;
        set.find_category_by_hash(category_name_hash)
    }

    pub fn find_tile_def_by_name(
        &'static self,
        layer: TileMapLayerKind,
        category_name: &str,
        tile_name: &str,
    ) -> Option<&'static TileDef> {
        let cat = self.find_category_by_name(layer, category_name)?;
        cat.find_tile_def_by_name(tile_name)
    }

    pub fn find_tile_def_by_hash(
        &'static self,
        layer: TileMapLayerKind,
        category_name_hash: StringHash,
        tile_name_hash: StringHash,
    ) -> Option<&'static TileDef> {
        let cat = self.find_category_by_hash(layer, category_name_hash)?;
        cat.find_tile_def_by_hash(tile_name_hash)
    }

    // Like find_tile_def_by_hash, without logging a missing category or tile def: for optional
    // art such as the construction overlays, looked up while drawing.
    pub fn try_find_tile_def_by_hash(
        &'static self,
        layer: TileMapLayerKind,
        category_name_hash: StringHash,
        tile_name_hash: StringHash,
    ) -> Option<&'static TileDef> {
        let set = self.find_set_by_layer(layer)?;
        set.try_find_category_by_hash(category_name_hash)?.try_find_tile_def_by_hash(tile_name_hash)
    }

    pub fn for_each_set<F>(&'static self, mut visitor_fn: F)
    where
        F: FnMut(&'static TileSet) -> bool,
    {
        for set in &self.sets {
            let should_continue = visitor_fn(set);
            if !should_continue {
                return;
            }
        }
    }

    pub fn for_each_category<F>(&'static self, mut visitor_fn: F)
    where
        F: FnMut(&'static TileSet, &'static TileCategory) -> bool,
    {
        for set in &self.sets {
            for cat in &set.categories {
                let should_continue = visitor_fn(set, cat);
                if !should_continue {
                    return;
                }
            }
        }
    }

    pub fn for_each_tile_def<F>(&'static self, mut visitor_fn: F)
    where
        F: FnMut(&'static TileSet, &'static TileCategory, &'static TileDef) -> bool,
    {
        for set in &self.sets {
            for cat in &set.categories {
                for editable_def in &cat.tile_defs {
                    let should_continue = visitor_fn(set, cat, editable_def);
                    if !should_continue {
                        return;
                    }
                }
            }
        }
    }

    // Get back a mutable reference for the given TileDef.
    // This function is only intended for development/debug
    // and use within the Tile Inspector debug window.
    pub fn try_get_editable_tile_def(&'static self, tile_def: &'static TileDef) -> Option<&'static mut TileDef> {
        if let Some(cat) = self.find_category_for_tile_def(tile_def) {
            let editable_def = &cat.tile_defs[tile_def.category_tiledef_index as usize];
            // SAFETY: We're assuming that mutable access is sound here
            // (e.g., no overlapping accesses to the same TileDef elsewhere)
            let mutable_def = editable_def.as_mut();
            return Some(mutable_def);
        }
        None
    }

    // TileSet file structure:
    // -------------------------
    //  <layer>/tile_set.json
    //  <layer>/<category>/<tile_name>/<variation>/<anim_set>/<frame[N]>.png,*
    //
    // Examples:
    //  objects/buildings/house/var0/build
    //  objects/buildings/house/var0/fire
    // ...
    //  objects/buildings/house/var1/build
    //  objects/buildings/house/var1/fire
    // ...
    //  objects/buildings/house/var0/build/frame0.png
    //  objects/buildings/house/var0/build/frame1.png
    //  objects/buildings/house/var0/build/frame2.png
    //
    // Variations and animations are optional so the structure can also be:
    //
    //  <layer>/<category>/<tile_name>/<anim_set>/<frame[N]>.png,*
    // Or:
    //  <layer>/<category>/<tile_name>/<variation>/<frame[N]>.png,*
    //
    // Examples:
    //  objects/units/peasant/idle/frame0.png
    //  objects/units/peasant/idle/frame1.png
    // ...
    //  objects/units/peasant/walk_sw/frame0.png
    //  objects/units/peasant/walk_sw/frame1.png
    //
    fn load_all_layers(
        &mut self,
        tex_cache: &mut TextureCache,
        use_packed_texture_atlas: bool,
        skip_loading_textures: bool,
    ) {
        for layer in TileMapLayerKind::iter() {
            let tile_set_path = layer.assets_path();
            if !self.load_tile_set(tex_cache, tile_set_path, layer, use_packed_texture_atlas, skip_loading_textures) {
                log::error!(log::channel!("tileset"), "TileSet '{layer}' ({tile_set_path}) didn't load!");
            }
        }
    }

    fn load_tile_set(
        &mut self,
        tex_cache: &mut TextureCache,
        tile_set_path: PathRef,
        layer: TileMapLayerKind,
        use_packed_texture_atlas: bool,
        skip_loading_textures: bool,
    ) -> bool {
        debug_assert!(!tile_set_path.is_empty());

        log::info!(log::channel!("tileset"), "---- Loading TileSet Layer: {layer} ----");

        let tile_set_json_path = paths::assets_path().join(tile_set_path).join("tile_set").with_extension("json");

        let mut state = save::new_json_save_state(false);

        if let Err(err) = state.read_file(&tile_set_json_path) {
            log::error!(log::channel!("tileset"), "Failed to read TileSet json file from path {tile_set_json_path}: {err}");
            return false;
        }

        let mut tile_set: TileSet = match state.load_new_instance() {
            Ok(tile_set) => tile_set,
            Err(err) => {
                log::error!(
                    log::channel!("tileset"),
                    "Failed to deserialize TileSet layer '{layer}' from path {tile_set_json_path}: {err}"
                );
                return false;
            }
        };

        if tile_set.layer != layer {
            log::error!(
                log::channel!("tileset"),
                "TileSet layer kind mismatch! File specifies '{}' but expected '{layer}' for this set.",
                tile_set.layer
            );
            return false;
        }

        if use_packed_texture_atlas {
            log::info!(log::channel!("tileset"), "Texture Atlas Packing: YES");

            // If the pre-packed texture atlas in the local cache was packed from the sprite
            // files as they are now, load it directly. Otherwise build the atlas on-the-fly
            // and export it to the cache, so next time it will be loaded very efficiently.
            match atlas::check_cached_packed_atlas(layer) {
                AtlasCacheState::Fresh(cached_metadata) => {
                    log::info!(log::channel!("tileset"), "Loading offline packed Texture Atlas for '{layer}'...");

                    let mut tex_atlas = OfflinePackedTextureAtlas::new(layer, tex_cache, &cached_metadata);
                    if !tile_set.post_load(tex_cache, &mut tex_atlas, tile_set_path, skip_loading_textures) {
                        log::error!(
                            log::channel!("tileset"),
                            "Post load failed for TileSet '{layer}' - {tile_set_json_path}!"
                        );
                        return false;
                    }
                    tex_atlas.commit_textures(tex_cache);
                }
                AtlasCacheState::Stale(sources) => {
                    log::info!(log::channel!("tileset"), "Packing Texture Atlas on-the-fly for '{layer}'...");

                    let mut tex_atlas = RuntimePackedTextureAtlas::new(layer, tex_cache);
                    if !tile_set.post_load(tex_cache, &mut tex_atlas, tile_set_path, skip_loading_textures) {
                        log::error!(
                            log::channel!("tileset"),
                            "Post load failed for TileSet '{layer}' - {tile_set_json_path}!"
                        );
                        return false;
                    }
                    tex_atlas.commit_textures(tex_cache);

                    // Save sprite sheet images and metadata, with the source files they were packed
                    // from, so next time around we'll be able to use the OfflinePackedTextureAtlas.
                    log::info!(log::channel!("tileset"), "Saving packed Texture Atlas to file cache...");
                    tex_atlas.save_textures_to_file(atlas::CACHE_BASE_PATH, &sources);
                }
            }
        } else {
            log::info!(log::channel!("tileset"), "Texture Atlas Packing: NO");

            let mut tex_atlas = PassthroughTextureAtlas::new(layer, tex_cache);
            if !tile_set.post_load(tex_cache, &mut tex_atlas, tile_set_path, skip_loading_textures) {
                log::error!(log::channel!("tileset"), "Post load failed for TileSet '{layer}' - {tile_set_json_path}!");
                return false;
            }
            tex_atlas.commit_textures(tex_cache);
        }

        log::info!(log::channel!("tileset"), "Successfully loaded TileSet '{layer}' from path {tile_set_json_path}.");
        self.sets[layer as usize] = tile_set;
        true
    }
}

// ----------------------------------------------
// TileSets Global Singleton
// ----------------------------------------------

common::singleton_late_init! { TILE_SETS_SINGLETON, TileSets }
