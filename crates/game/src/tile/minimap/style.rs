// Minimap styles: one JSON file per realm under assets/configs/ui/minimap/, with the palette, bake
// settings, shape sizes, frame and button sprites. Every field has a default (Đại Long's, from
// the mockups); an unknown field is an error. The style follows the UI realm (realm::ui_realm):
// loaded on first use and whenever that realm changes, and again by the minimap.reload_style
// command.

use std::collections::BTreeMap;

use common::Color;
use engine::{config, file_sys, log};
use serde::{Deserialize, Deserializer};
use strum::IntoEnumIterator;

use super::model::LandmarkKind;
use crate::{
    realm::{self, Realm},
    tile::sets::TileSector,
};

// ----------------------------------------------
// HexColor
// ----------------------------------------------

// A colour written "#RRGGBB" or "#RRGGBBAA" in style files.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct HexColor(pub Color);

impl HexColor {
    pub const fn rgb(hex: u32) -> Self {
        Self::rgba((hex << 8) | 0xff)
    }

    pub const fn rgba(hex: u32) -> Self {
        Self(Color::new(
            ((hex >> 24) & 0xff) as f32 / 255.0,
            ((hex >> 16) & 0xff) as f32 / 255.0,
            ((hex >> 8) & 0xff) as f32 / 255.0,
            (hex & 0xff) as f32 / 255.0,
        ))
    }

    #[inline]
    pub fn color(self) -> Color {
        self.0
    }

    // 0..255 RGB, as the bake takes them.
    #[inline]
    pub fn rgb255(self) -> [f32; 3] {
        [self.0.r * 255.0, self.0.g * 255.0, self.0.b * 255.0]
    }

    pub fn parse(text: &str) -> Option<Self> {
        let hex = text.strip_prefix('#')?;
        if !(hex.len() == 6 || hex.len() == 8) || !hex.is_ascii() {
            return None;
        }
        let value = u32::from_str_radix(hex, 16).ok()?;
        Some(if hex.len() == 6 { Self::rgb(value) } else { Self::rgba(value) })
    }
}

impl<'de> Deserialize<'de> for HexColor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| {
            serde::de::Error::custom(format!("expected a colour as \"#RRGGBB\" or \"#RRGGBBAA\", got \"{text}\""))
        })
    }
}

// ----------------------------------------------
// MinimapStyle
// ----------------------------------------------

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MinimapStyle {
    // The base texture's largest side in pixels: sets the pixels per cell, 2 to 8.
    pub max_texture_side: u32,
    // Cells baked per frame after edits; more stays for the next frames. Loads bake everything.
    pub bake_budget_cells: u32,

    // The map area in points, [width, height]: the widget grows around it. The world is 2:1, so
    // another shape shows a crop of the playable area at zoom 1.
    pub map_size: [f32; 2],

    pub palette: MinimapPalette,
    pub sector_colors: SectorColors,

    // The bake (see crates/minimap_bake).
    pub blur_cells: BlurCells,
    pub max_depth_cells: i32,
    pub foam_width: f32,
    pub foam_strength: f32,
    pub hill_shade: [f32; 2],
    pub hill_strength: f32,
    pub elevation_cells: f32,
    pub level_value: f32, // The terrain's heights: how much a level raises the ground's colour...
    pub level_slope: f32, // ...and how much a level's rise adds to the hill shading.
    pub forest_texture: f32,
    pub land_texture: f32,
    pub vacant_lot_alpha: f32,

    // Shapes, in cells.
    pub building_inset_cells: f32,
    pub shadow_offset_cells: [f32; 2],
    pub outline_cells: f32,
    pub road_width_cells: f32,
    pub road_casing_cells: f32,
    pub wall_width_cells: f32, // A wall's line, as a road's, in its tier's colour.
    pub wall_casing_cells: f32,
    pub field_stripes_per_cell: f32,

    // Sprites, under assets/ui.
    pub field_texture: String,
    pub tooltip_frame: String, // Behind the map's hover tooltip; empty for the UI skin's tooltip panel.
    pub buttons: String,       // Folder of the tool and lens buttons under buttons/, e.g. "minimap".
    pub landmark_icons: BTreeMap<LandmarkKind, String>,
    pub alert_icon: String,

    pub landmark: LandmarkStyle,
    pub camera: CameraStyle,
    pub ping: HexColor,
    pub ping_opacity: f32, // Of alert pings: their rings and icon, 1 opaque.
    // The tooltip naming what's under the cursor on the map (not the buttons', which follow the
    // rest of the HUD): its opacity (1 opaque), and whether it has a background at all.
    pub tooltip_opacity: f32,
    pub tooltip_background: bool,
    pub legend: LegendStyle,
    pub badge: HexColor,
    pub badge_text: HexColor,
    pub lenses: LensStyle,
}

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MinimapPalette {
    pub land_low: HexColor,
    pub land_high: HexColor,
    pub forest: HexColor,
    pub rocks: HexColor,
    pub water_shallow: HexColor,
    pub water_deep: HexColor,
    pub foam: HexColor,
    pub vacant_lot: HexColor,
    pub void: HexColor,
    pub road: HexColor,
    pub paved_road: HexColor,
    pub dyke: HexColor,   // A dyke, drawn as a road.
    pub bridge: HexColor, // A wooden bridge, drawn as a road over the water.
    pub road_casing: HexColor,
    pub palisade: HexColor, // The walls' tiers, drawn as lines (tile::wall)...
    pub rampart: HexColor,
    pub city_wall: HexColor,
    pub wall_casing: HexColor, // ...on a darker casing.
    pub raider: HexColor,      // A raider on the map, and its way ahead, while a watchtower works.
    pub raider_way: HexColor,
    pub shadow: HexColor,
    pub outline: HexColor,
    pub field: HexColor,
    pub background: HexColor, // Behind the map, where the diamond doesn't reach.
}

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SectorColors {
    #[serde(rename = "Housing")]
    pub housing: HexColor,
    #[serde(rename = "FoodAndFarming")]
    pub food_and_farming: HexColor,
    #[serde(rename = "IndustryAndResources")]
    pub industry_and_resources: HexColor,
    #[serde(rename = "Services")]
    pub services: HexColor,
    #[serde(rename = "Infrastructure")]
    pub infrastructure: HexColor,
    #[serde(rename = "CultureAndReligion")]
    pub culture_and_religion: HexColor,
    #[serde(rename = "TradeAndEconomy")]
    pub trade_and_economy: HexColor,
    #[serde(rename = "Defence")]
    pub defence: HexColor,
    #[serde(rename = "Beautification")]
    pub beautification: HexColor,
    #[serde(rename = "None")]
    pub none: HexColor,
}

impl SectorColors {
    pub fn color(&self, sector: TileSector) -> Color {
        match sector {
            TileSector::Housing => self.housing,
            TileSector::FoodAndFarming => self.food_and_farming,
            TileSector::IndustryAndResources => self.industry_and_resources,
            TileSector::Services => self.services,
            TileSector::Infrastructure => self.infrastructure,
            TileSector::CultureAndReligion => self.culture_and_religion,
            TileSector::TradeAndEconomy => self.trade_and_economy,
            TileSector::Defence => self.defence,
            TileSector::Beautification => self.beautification,
            TileSector::None | TileSector::Roads => self.none,
        }
        .color()
    }
}

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BlurCells {
    pub water: f32,
    pub vegetation: f32,
    pub rocks: f32,
    pub vacant_lot: f32,
}

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LandmarkStyle {
    pub fill: HexColor,
    pub ink: HexColor,
    pub size: f32,        // Diameter in points.
    pub min_cell_px: f32, // Shown once a cell is this many points across.
    pub opacity: f32,     // 1 opaque.
}

// The lens legend under the map.
#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LegendStyle {
    pub text_scale: f32, // Of the UI font; the colour swatches and rows scale with it.
    pub text: HexColor,  // On the widget's frame. The developer UI's dark window uses white.
}

impl Default for LegendStyle {
    fn default() -> Self {
        Self { text_scale: 0.55, text: HexColor::rgb(0x2b2418) }
    }
}

impl LegendStyle {
    // Rows, columns and swatches grow with the text, from their size at the default scale.
    pub fn scale(&self) -> f32 {
        (self.text_scale / 0.55).clamp(0.5, 3.0)
    }
}

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CameraStyle {
    pub fill: HexColor,
    pub outline: HexColor,
    pub width: f32,
    pub ticks: f32, // Length of the corner ticks in points.
}

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LensStyle {
    pub veil: HexColor,    // Over the base, to dim it under a lens.
    pub neutral: HexColor, // Buildings a lens says nothing about.
    pub sector_colors: SectorColors,
    pub water_ramp: [HexColor; 2], // The heat field, from no value to full.
    pub water_access: HexColor,
    pub water_no_access: HexColor,
    pub risk_ramp: [HexColor; 2], // The Risk lens's heat field, from no risk to the top.
    pub risk_low: HexColor,       // A building with no risk; mixed towards its highest risk's colour.
    pub risk_fire: HexColor,      // A building whose highest risk is fire, at the top.
    pub risk_collapse: HexColor,  // ... collapse.
    pub risk_disease: HexColor,   // ... disease (houses only).
    pub risk_burning: HexColor,
    pub risk_diseased: HexColor,       // A sick house.
    pub faith_ramp: [HexColor; 2],     // The Faith lens's heat field: the shrines' and temples' reach.
    pub faith_none: HexColor,          // A house no patron's shrine or temple reaches...
    pub faith_all: HexColor,           // ...to one every patron's reaches.
    pub flood_ramp: [HexColor; 2],     // The Flood lens's heat field: an ordinary flood's reach, the water at the top.
    pub flood_under_water: HexColor,   // A building or field under the flood now.
    pub flood_at_risk: HexColor,       // One an ordinary flood would reach.
    pub dyke_sound: HexColor,          // A dyke kept up...
    pub dyke_worn: HexColor,           // ...to one worn enough to breach.
    pub fertility_ramp: [HexColor; 2], // The Fertility lens's heat field: the land, from barren to rich.
    pub fertility_growing: HexColor,   // A field with a crop growing...
    pub fertility_ripe: HexColor,      // ...one ripe, to be reaped soon...
    pub fertility_fallow: HexColor,    // ...one lying fallow.
    pub fertility_irrigated: HexColor, // A field or a canal water reaches, and a gate sending it.
    pub fertility_canal_dry: HexColor, // A canal no water reaches, and a gate that sends none.
    pub defence_ramp: [HexColor; 2],   // The Defence lens's heat field: the towers' and garrisons' reach.
    pub defence_post: HexColor,        // A tower, garrison, fortress, watchtower or gatehouse at work...
    pub defence_idle: HexColor,        // ...or not (a site, unstaffed, a garrison without militia).
    pub defence_covered: HexColor,     // A house a defence reaches...
    pub defence_exposed: HexColor,     // ...and one none does.
    pub wall_sound: HexColor,          // A wall piece or gatehouse whole...
    pub wall_breaking: HexColor,       // ...to one about to breach.
    pub watched_side: HexColor,        // The map's edge a working watchtower watches.
    pub refresh_secs: f32,
}

// ----------------------------------------------
// Defaults: Đại Long, from the mockups
// ----------------------------------------------

impl Default for MinimapStyle {
    fn default() -> Self {
        let landmark_icons =
            LandmarkKind::iter().map(|kind| (kind, format!("minimap/icons/{}.png", kind.file_stem()))).collect();
        Self {
            max_texture_side: 1024,
            bake_budget_cells: 4096,
            map_size: [300.0, 150.0],
            palette: MinimapPalette::default(),
            sector_colors: SectorColors::default(),
            blur_cells: BlurCells::default(),
            max_depth_cells: 6,
            foam_width: 0.09,
            foam_strength: 0.85,
            hill_shade: [0.75, 1.2],
            hill_strength: 2.2,
            elevation_cells: 14.0,
            level_value: 0.12,
            level_slope: 0.3,
            forest_texture: 0.2,
            land_texture: 0.04,
            vacant_lot_alpha: 0.7,
            building_inset_cells: 0.14,
            shadow_offset_cells: [0.32, 0.32],
            outline_cells: 0.1,
            road_width_cells: 0.45,
            road_casing_cells: 0.75,
            wall_width_cells: 0.4,
            wall_casing_cells: 0.7,
            field_stripes_per_cell: 1.6,
            field_texture: "minimap/field_stripes.png".into(),
            tooltip_frame: String::new(),
            buttons: "minimap".into(),
            landmark_icons,
            alert_icon: "icons/alert_icon.png".into(),
            landmark: LandmarkStyle::default(),
            camera: CameraStyle::default(),
            ping: HexColor::rgb(0xe8432f),
            ping_opacity: 1.0,
            tooltip_opacity: 1.0,
            tooltip_background: true,
            legend: LegendStyle::default(),
            badge: HexColor::rgb(0xa8261c),
            badge_text: HexColor::rgb(0xfff4dc),
            lenses: LensStyle::default(),
        }
    }
}

impl Default for MinimapPalette {
    fn default() -> Self {
        Self {
            land_low: HexColor::rgb(0xa7bd72),
            land_high: HexColor::rgb(0xcdbb83),
            forest: HexColor::rgb(0x5d8c48),
            rocks: HexColor::rgb(0xa19584),
            water_shallow: HexColor::rgb(0x6db3c2),
            water_deep: HexColor::rgb(0x2f6f8c),
            foam: HexColor::rgb(0xf3f0dc),
            vacant_lot: HexColor::rgb(0xd8c99a),
            void: HexColor::rgb(0x1a1611),
            road: HexColor::rgb(0xf4e8c8),
            paved_road: HexColor::rgb(0xe2d6c0),
            dyke: HexColor::rgb(0x9a9256),
            bridge: HexColor::rgb(0xa77a4a),
            road_casing: HexColor::rgba(0x6b5a40cc),
            palisade: HexColor::rgb(0xa06a38),
            rampart: HexColor::rgb(0xc49a62),
            city_wall: HexColor::rgb(0xa29d93),
            wall_casing: HexColor::rgba(0x2e2418e6),
            raider: HexColor::rgb(0xd8402a),
            raider_way: HexColor::rgba(0xd8402acc),
            shadow: HexColor::rgba(0x1f1a1259),
            outline: HexColor::rgba(0x2b24188c),
            field: HexColor::rgb(0xb7c560),
            background: HexColor::rgb(0x2f6f8c),
        }
    }
}

impl Default for SectorColors {
    fn default() -> Self {
        Self {
            housing: HexColor::rgb(0xe7c98b),
            food_and_farming: HexColor::rgb(0xa9b85a),
            industry_and_resources: HexColor::rgb(0xb8553f),
            services: HexColor::rgb(0x5b8fc9),
            infrastructure: HexColor::rgb(0x8d8a83),
            culture_and_religion: HexColor::rgb(0x9a5aa8),
            trade_and_economy: HexColor::rgb(0xe0a93a),
            defence: HexColor::rgb(0x7a6a5a),
            beautification: HexColor::rgb(0x6fbf7a),
            none: HexColor::rgb(0xd9d3c4),
        }
    }
}

impl SectorColors {
    // The Sectors lens: brighter, so sectors read at a glance.
    fn lens() -> Self {
        Self {
            housing: HexColor::rgb(0xf2c45a),
            food_and_farming: HexColor::rgb(0x9cc24a),
            industry_and_resources: HexColor::rgb(0xd4463a),
            services: HexColor::rgb(0x3f8fe0),
            infrastructure: HexColor::rgb(0x7d8794),
            culture_and_religion: HexColor::rgb(0x9b59c2),
            trade_and_economy: HexColor::rgb(0xf08c2a),
            defence: HexColor::rgb(0xa08a74),
            beautification: HexColor::rgb(0x3dbf8a),
            none: HexColor::rgb(0xd9d3c4),
        }
    }
}

impl Default for BlurCells {
    fn default() -> Self {
        Self { water: 0.3, vegetation: 0.4, rocks: 0.4, vacant_lot: 0.15 }
    }
}

impl Default for LandmarkStyle {
    fn default() -> Self {
        Self { fill: HexColor::rgb(0xfffaf0), ink: HexColor::rgb(0x2b2418), size: 15.0, min_cell_px: 3.0, opacity: 1.0 }
    }
}

impl Default for CameraStyle {
    fn default() -> Self {
        Self { fill: HexColor::rgba(0xffffff1f), outline: HexColor::rgb(0xfffaf0), width: 1.5, ticks: 7.0 }
    }
}

impl Default for LensStyle {
    fn default() -> Self {
        Self {
            veil: HexColor::rgba(0xd8d2c48c),
            neutral: HexColor::rgb(0xd9d3c4),
            sector_colors: SectorColors::lens(),
            water_ramp: [HexColor::rgba(0x3d8fd100), HexColor::rgba(0x3d8fd1b0)],
            water_access: HexColor::rgb(0x2f78c4),
            water_no_access: HexColor::rgb(0xe0893a),
            risk_ramp: [HexColor::rgba(0xe2492f00), HexColor::rgba(0xe2492fd0)],
            risk_low: HexColor::rgb(0xefe3b4),
            risk_fire: HexColor::rgb(0xd03a22),
            risk_collapse: HexColor::rgb(0x8a55c4),
            risk_disease: HexColor::rgb(0x6fae2a),
            risk_burning: HexColor::rgb(0x3b2620),
            risk_diseased: HexColor::rgb(0x1f5a3a),
            faith_ramp: [HexColor::rgba(0xc9a23a00), HexColor::rgba(0xc9a23aa8)],
            faith_none: HexColor::rgb(0xd8cfb8),
            faith_all: HexColor::rgb(0x8a3fa0),
            flood_ramp: [HexColor::rgba(0x3f7fb000), HexColor::rgba(0x2a62a0d0)],
            flood_under_water: HexColor::rgb(0x1f3f78),
            flood_at_risk: HexColor::rgb(0xd9822b),
            dyke_sound: HexColor::rgb(0x3f8a3a),
            dyke_worn: HexColor::rgb(0xc8321f),
            fertility_ramp: [HexColor::rgba(0xb0742c00), HexColor::rgba(0x2f8a2ad8)],
            fertility_growing: HexColor::rgb(0x7fc23a),
            fertility_ripe: HexColor::rgb(0xe8b62e),
            fertility_fallow: HexColor::rgb(0x8a6a44),
            fertility_irrigated: HexColor::rgb(0x2f8fc8),
            fertility_canal_dry: HexColor::rgb(0x9c9488),
            defence_ramp: [HexColor::rgba(0x4a5c9a00), HexColor::rgba(0x4a5c9ab0)],
            defence_post: HexColor::rgb(0x27346a),
            defence_idle: HexColor::rgb(0x9a9284),
            defence_covered: HexColor::rgb(0x5c86c8),
            defence_exposed: HexColor::rgb(0xe0893a),
            wall_sound: HexColor::rgb(0x3f8a3a),
            wall_breaking: HexColor::rgb(0xc8321f),
            watched_side: HexColor::rgb(0xe8b62e),
            refresh_secs: 1.0,
        }
    }
}

impl MinimapStyle {
    // Đại Long's file is the base: another realm's file holds only what it changes, merged over
    // it (objects field by field, anything else replaced). Fields neither file sets take the
    // defaults in code. Reads the files each time.
    pub fn load(realm: Realm) -> Result<Self, String> {
        Self::load_with(realm, |realm| parse_style_file(realm, &read_style_file(realm)?))
    }

    // The same, with the files' JSON from `read`.
    fn load_with(realm: Realm, mut read: impl FnMut(Realm) -> Result<serde_json::Value, String>) -> Result<Self, String> {
        let mut value = read(Realm::DaiLong)?;
        if realm != Realm::DaiLong {
            config::merge_json(&mut value, read(realm)?);
        }
        serde_json::from_value(value).map_err(|err| format!("Invalid minimap style for {realm}: {err}"))
    }

    // The sprite behind the map's hover tooltip, None for the UI skin's tooltip panel (the HUD's
    // tooltips').
    pub fn tooltip_frame(&self) -> Option<&str> {
        (!self.tooltip_frame.is_empty()).then_some(self.tooltip_frame.as_str())
    }

    // The map area's size, kept large enough for the top row's buttons.
    pub fn map_size(&self) -> common::Vec2 {
        common::Vec2::new(self.map_size[0].max(200.0), self.map_size[1].max(80.0))
    }

    // The bake's settings.
    pub fn bake_style(&self) -> minimap_bake::BakeStyle {
        let palette = &self.palette;
        minimap_bake::BakeStyle {
            land_low: palette.land_low.rgb255(),
            land_high: palette.land_high.rgb255(),
            forest: palette.forest.rgb255(),
            rocks: palette.rocks.rgb255(),
            water_shallow: palette.water_shallow.rgb255(),
            water_deep: palette.water_deep.rgb255(),
            foam: palette.foam.rgb255(),
            vacant_lot: palette.vacant_lot.rgb255(),
            vacant_lot_alpha: self.vacant_lot_alpha,
            void: palette.void.rgb255(),
            blur_water: self.blur_cells.water,
            blur_vegetation: self.blur_cells.vegetation,
            blur_rocks: self.blur_cells.rocks,
            blur_vacant_lot: self.blur_cells.vacant_lot,
            max_depth_cells: self.max_depth_cells,
            foam_width: self.foam_width,
            foam_strength: self.foam_strength,
            hill_shade: self.hill_shade,
            hill_strength: self.hill_strength,
            elevation_cells: self.elevation_cells,
            level_value: self.level_value,
            level_slope: self.level_slope,
            forest_texture: self.forest_texture,
            land_texture: self.land_texture,
        }
    }
}

fn read_style_file(realm: Realm) -> Result<String, String> {
    let path = config::configs_path().join(realm.minimap_style_file());
    file_sys::load_string(&path).map_err(|err| format!("Can't read minimap style {path}: {err}"))
}

fn parse_style_file(realm: Realm, json: &str) -> Result<serde_json::Value, String> {
    serde_json::from_str(json).map_err(|err| format!("Invalid minimap style {}: {err}", realm.minimap_style_file()))
}

// ----------------------------------------------
// MinimapStyles: the current style
// ----------------------------------------------

pub struct MinimapStyles {
    current: Option<MinimapStyle>,
    realm: Realm, // The realm of the current style: Đại Long's for the defaults, before any loads.
    // The realm follow() last asked for, whether its style loaded or not, so a broken file isn't
    // retried every frame. None before the first.
    followed: Option<Realm>,
    version: u32, // Goes up each time the style changes, so the minimap rebuilds what it baked.
    // The files' JSON as last read, by realm. The web build can read an asset only once, so
    // switching realms there takes the files from here.
    files: Vec<(Realm, serde_json::Value)>,
}

impl MinimapStyles {
    const fn new() -> Self {
        Self { current: None, realm: Realm::DaiLong, followed: None, version: 0, files: Vec::new() }
    }

    // A realm's file as JSON: read again if `reread` (to see edits) or not read yet, else the
    // copy from the last read. One that can't be read or doesn't parse is an error, except that
    // the web build, which can read an asset only once, rereads the copy.
    // `read` gives a realm's file's text (read_style_file).
    fn file_json(
        &mut self,
        realm: Realm,
        reread: bool,
        read: &mut impl FnMut(Realm) -> Result<String, String>,
    ) -> Result<serde_json::Value, String> {
        let cached = self.files.iter().position(|(file_realm, _)| *file_realm == realm);
        if let Some(index) = cached
            && !reread
        {
            return Ok(self.files[index].1.clone());
        }

        let text = match (read(realm), cached) {
            (Ok(text), _) => text,
            (Err(_), Some(index)) if cfg!(feature = "web") => return Ok(self.files[index].1.clone()),
            (Err(err), _) => return Err(err),
        };

        let value = parse_style_file(realm, &text)?;
        match cached {
            Some(index) => self.files[index].1 = value.clone(),
            None => self.files.push((realm, value.clone())),
        }
        Ok(value)
    }

    // Loads `realm`'s style. If it fails, the current style and realm stay (the defaults, if
    // there's no style yet).
    fn load(
        &mut self,
        realm: Realm,
        reread: bool,
        read: &mut impl FnMut(Realm) -> Result<String, String>,
    ) -> Result<(), String> {
        match MinimapStyle::load_with(realm, |realm| self.file_json(realm, reread, read)) {
            Ok(style) => {
                self.current = Some(style);
                self.realm = realm;
                self.version += 1;
                Ok(())
            }
            Err(err) => {
                if self.current.is_none() {
                    self.current = Some(MinimapStyle::default());
                    self.version += 1;
                }
                Err(err)
            }
        }
    }

    // follow() on these styles, the files read with `read`.
    fn follow_with(&mut self, realm: Realm, read: &mut impl FnMut(Realm) -> Result<String, String>) -> &MinimapStyle {
        if self.current.is_none() || self.followed != Some(realm) {
            self.followed = Some(realm);
            match self.load(realm, false, read) {
                Ok(()) => log::info!(log::channel!("minimap"), "Loaded minimap style '{realm}'."),
                Err(err) => log::error!(log::channel!("minimap"), "{err}"),
            }
        }
        self.current.as_ref().unwrap()
    }

    // reload() on these styles.
    fn reload_with(
        &mut self,
        realm: Realm,
        read: &mut impl FnMut(Realm) -> Result<String, String>,
    ) -> Result<Realm, String> {
        self.load(realm, true, read)?;
        self.followed = Some(realm);
        log::info!(log::channel!("minimap"), "Loaded minimap style '{realm}'.");
        Ok(realm)
    }
}

common::singleton! { MINIMAP_STYLES, MinimapStyles }

// The current style: the UI realm's, loaded on first use and when that realm changes. A file
// that fails to load logs an error once and leaves the defaults (or the style before).
pub fn current() -> &'static MinimapStyle {
    follow(realm::ui_realm())
}

// The style of `realm`, loaded if follow() didn't ask for it last. For callers that know the UI
// realm, such as automation commands.
pub fn follow(realm: Realm) -> &'static MinimapStyle {
    MinimapStyles::get_mut().follow_with(realm, &mut read_style_file)
}

// The style of `realm` without making it the current one: the style in use, its realm and
// version() stay, so the minimap on screen isn't baked again. For a preview in another realm's
// look (Custom Game). A file that fails to load logs an error and gives the defaults.
pub fn of_realm(realm: Realm) -> MinimapStyle {
    let styles = MinimapStyles::get_mut();
    match MinimapStyle::load_with(realm, |realm| styles.file_json(realm, false, &mut read_style_file)) {
        Ok(style) => style,
        Err(err) => {
            log::error!(log::channel!("minimap"), "{err}");
            MinimapStyle::default()
        }
    }
}

// The realm of the style in use: Đại Long while it's the defaults, and the one before when a
// realm's style failed to load.
pub fn current_realm() -> Realm {
    MinimapStyles::get().realm
}

pub fn version() -> u32 {
    current();
    MinimapStyles::get().version
}

// Reads the style files of `realm` again, e.g. after editing them. If they fail to load, nothing
// changes. Another realm than the UI's is taken back at the next current(): pick the realm with
// realm::set_override (ui.realm) instead.
pub fn reload(realm: Realm) -> Result<Realm, String> {
    MinimapStyles::get_mut().reload_with(realm, &mut read_style_file)
}

// ----------------------------------------------
// Tests
// ----------------------------------------------

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, collections::HashMap};

    use super::*;

    // Style files in memory, counting the reads.
    struct Files {
        texts: RefCell<HashMap<Realm, Result<String, String>>>,
        reads: RefCell<Vec<Realm>>,
    }

    impl Files {
        fn new(texts: &[(Realm, &str)]) -> Self {
            let texts = texts.iter().map(|(realm, text)| (*realm, Ok(text.to_string()))).collect();
            Self { texts: RefCell::new(texts), reads: RefCell::new(Vec::new()) }
        }

        fn set(&self, realm: Realm, text: Result<&str, &str>) {
            self.texts.borrow_mut().insert(realm, text.map(str::to_string).map_err(str::to_string));
        }

        fn reader(&self) -> impl FnMut(Realm) -> Result<String, String> + '_ {
            |realm| {
                self.reads.borrow_mut().push(realm);
                self.texts.borrow().get(&realm).cloned().unwrap_or_else(|| Err(format!("no file for {realm}")))
            }
        }

        fn take_reads(&self) -> Vec<Realm> {
            std::mem::take(&mut *self.reads.borrow_mut())
        }
    }

    fn width(styles: &MinimapStyles) -> f32 {
        styles.current.as_ref().unwrap().map_size().x
    }

    // A realm's file merges over Đại Long's, and each file is read once, then taken from the copy.
    #[test]
    fn follow_merges_and_caches_the_files() {
        let files = Files::new(&[
            (Realm::DaiLong, r#"{ "map_size": [300, 150] }"#),
            (Realm::Kambara, r#"{ "map_size": [320, 150] }"#),
        ]);
        let mut styles = MinimapStyles::new();

        assert_eq!(styles.follow_with(Realm::DaiLong, &mut files.reader()).map_size().x, 300.0);
        assert_eq!((styles.realm, styles.version), (Realm::DaiLong, 1));
        assert_eq!(files.take_reads(), [Realm::DaiLong]);

        // The same realm again: nothing is loaded.
        styles.follow_with(Realm::DaiLong, &mut files.reader());
        assert_eq!(styles.version, 1);
        assert!(files.take_reads().is_empty());

        assert_eq!(styles.follow_with(Realm::Kambara, &mut files.reader()).map_size().x, 320.0);
        assert_eq!((styles.realm, styles.version), (Realm::Kambara, 2));
        assert_eq!(files.take_reads(), [Realm::Kambara], "Đại Long's file from the copy");

        // An edit shows only once the files are read again (reload).
        files.set(Realm::Kambara, Ok(r#"{ "map_size": [340, 150] }"#));
        styles.follow_with(Realm::DaiLong, &mut files.reader());
        assert_eq!(styles.follow_with(Realm::Kambara, &mut files.reader()).map_size().x, 320.0);
        assert_eq!(styles.reload_with(Realm::Kambara, &mut files.reader()), Ok(Realm::Kambara));
        assert_eq!(width(&styles), 340.0);
        assert_eq!(styles.followed, Some(Realm::Kambara));
    }

    // A realm whose file fails keeps the style and realm before it, without a new version, and
    // isn't tried again every frame; a failed reload changes nothing.
    #[test]
    fn a_broken_realm_keeps_the_style_before() {
        let files = Files::new(&[(Realm::DaiLong, r#"{ "map_size": [300, 150] }"#), (Realm::Tampadesa, "{ not json")]);
        let mut styles = MinimapStyles::new();
        styles.follow_with(Realm::DaiLong, &mut files.reader());
        files.take_reads();

        assert_eq!(styles.follow_with(Realm::Tampadesa, &mut files.reader()).map_size().x, 300.0);
        assert_eq!((styles.realm, styles.version, styles.followed), (Realm::DaiLong, 1, Some(Realm::Tampadesa)));
        assert_eq!(files.take_reads(), [Realm::Tampadesa]);
        styles.follow_with(Realm::Tampadesa, &mut files.reader());
        assert!(files.take_reads().is_empty(), "not retried");

        files.set(Realm::DaiLong, Ok(r#"{ "map_size": "wide" }"#));
        assert!(styles.reload_with(Realm::DaiLong, &mut files.reader()).is_err());
        assert_eq!((styles.realm, styles.version, width(&styles)), (Realm::DaiLong, 1, 300.0));

        // With no style yet, a failure gives the defaults.
        let mut fresh = MinimapStyles::new();
        files.set(Realm::DaiLong, Err("unreadable"));
        assert_eq!(fresh.follow_with(Realm::DaiLong, &mut files.reader()).map_size(), MinimapStyle::default().map_size());
        assert_eq!((fresh.realm, fresh.version), (Realm::DaiLong, 1));
    }

    // A file that can't be read again: an error on desktop, the copy from the last read on web,
    // which can read an asset only once.
    #[test]
    fn an_unreadable_reread_falls_back_to_the_copy_on_web() {
        let files = Files::new(&[(Realm::DaiLong, r#"{ "map_size": [300, 150] }"#)]);
        let mut styles = MinimapStyles::new();
        assert!(styles.file_json(Realm::DaiLong, false, &mut files.reader()).is_ok());
        files.set(Realm::DaiLong, Err("asset consumed"));
        let reread = styles.file_json(Realm::DaiLong, true, &mut files.reader());
        if cfg!(feature = "web") {
            assert_eq!(reread.unwrap()["map_size"][0], 300);
        } else {
            assert_eq!(reread.unwrap_err(), "asset consumed");
        }
        assert_eq!(
            styles.file_json(Realm::DaiLong, false, &mut files.reader()).unwrap()["map_size"][0],
            300,
            "the copy stays"
        );
    }
}
