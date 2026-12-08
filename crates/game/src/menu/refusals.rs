// Why a placement failed, in the player's words and the current language: the toast the build
// tools show when a click or a drag places nothing (menu::show_refusal). The placement code's own
// messages (TilePlacementErr's, RoadSegmentError's Display) are for the log and automation.
//
// Every key is written out after its category, so the strings test checks it's in en.json.

use engine::ui::text::{self, UiTextCategory};

use super::RoadSegmentError;
use crate::{
    monuments::{self, MonumentRefusal},
    pathfind::NodeKind as PathNodeKind,
    sim::SimContext,
    tile::{
        TileKind,
        bridge::{BridgeRefusal, MAX_BRIDGE_CELLS},
        placement::{ROCKS_REACH, TilePlacementErrReason},
        sets::TileDef,
    },
    world::city_stock::CityStock,
};

// Why `tile_def` couldn't be placed, or None where there's nothing to tell: a terrain tile painted
// over the same terrain (the developer editor's drag), a map with no layers.
pub fn placement(context: &SimContext, reason: TilePlacementErrReason, tile_def: &TileDef) -> Option<String> {
    let text = match reason {
        TilePlacementErrReason::EmptyMap => return None,
        TilePlacementErrReason::CellOutOfBounds => text::get(UiTextCategory::Messages, "placement.off_map").to_string(),
        TilePlacementErrReason::SpawnFailed => text::get(UiTextCategory::Messages, "placement.failed").to_string(),
        TilePlacementErrReason::CannotAffordCost => cannot_afford(context, tile_def.cost),
        TilePlacementErrReason::CannotAffordMaterials => short_of_materials(context, tile_def),
        TilePlacementErrReason::RequiresProximity(kind) => {
            if kind.intersects(PathNodeKind::Water) {
                text::get(UiTextCategory::Messages, "placement.near_water").to_string()
            } else if kind.intersects(PathNodeKind::Rocks) {
                text::get(UiTextCategory::Messages, "placement.near_rocks").to_string()
            } else {
                text::get(UiTextCategory::Messages, "placement.failed").to_string()
            }
        }
        TilePlacementErrReason::RequiresOpenWater => text::get(UiTextCategory::Messages, "placement.open_water").to_string(),
        TilePlacementErrReason::RequiresShore => text::get(UiTextCategory::Messages, "placement.shore").to_string(),
        TilePlacementErrReason::RequiresDyke => text::get(UiTextCategory::Messages, "placement.dyke").to_string(),
        TilePlacementErrReason::RequiresRocks => {
            text::format(UiTextCategory::Messages, "placement.quarry", &[("cells", &ROCKS_REACH.to_string())])
        }
        TilePlacementErrReason::RequiresWall if tile_def.requires_wall => {
            text::get(UiTextCategory::Messages, "placement.gatehouse").to_string()
        }
        TilePlacementErrReason::RequiresWall => text::get(UiTextCategory::Messages, "placement.tower").to_string(),
        TilePlacementErrReason::Obstruction(obstruction) => return obstruction_text(obstruction, tile_def),
        TilePlacementErrReason::UnevenGround => text::get(UiTextCategory::Messages, "placement.uneven").to_string(),
        TilePlacementErrReason::BesideHigherGround => {
            text::get(UiTextCategory::Messages, "placement.beside_higher").to_string()
        }
        TilePlacementErrReason::RaisedGround => text::get(UiTextCategory::Messages, "placement.raised").to_string(),
        TilePlacementErrReason::UnderFlood => text::get(UiTextCategory::Messages, "placement.flooded").to_string(),
        TilePlacementErrReason::CutsOffDocks => text::get(UiTextCategory::Messages, "placement.cuts_off_docks").to_string(),
        TilePlacementErrReason::FieldOutOfReach => text::get(UiTextCategory::Messages, "placement.field_reach").to_string(),
        TilePlacementErrReason::Monument(refusal) => monument_text(refusal, tile_def),
        TilePlacementErrReason::Locked => text::get(UiTextCategory::Messages, "placement.locked").to_string(),
    };
    Some(text)
}

// Why a road, dyke, canal, wall, moat or bridge drawn as a segment couldn't be laid, or None for an
// empty segment.
pub fn road_segment(context: &SimContext, err: &RoadSegmentError) -> Option<String> {
    let text = match err {
        RoadSegmentError::Empty => return None,
        RoadSegmentError::Blocked => text::get(UiTextCategory::Messages, "placement.road_blocked").to_string(),
        RoadSegmentError::UnderWater => text::get(UiTextCategory::Messages, "placement.road_flooded").to_string(),
        RoadSegmentError::CannotAffordCost(cost) => cannot_afford(context, *cost),
        RoadSegmentError::Bridge(refusal) => bridge(*refusal),
        RoadSegmentError::Locked => text::get(UiTextCategory::Messages, "placement.locked").to_string(),
    };
    Some(text)
}

// Why a bridge can't be drawn where the player drags it (tile::bridge).
pub fn bridge(refusal: BridgeRefusal) -> String {
    match refusal {
        BridgeRefusal::NoWater => text::get(UiTextCategory::Messages, "placement.bridge.no_water").to_string(),
        BridgeRefusal::NotAcross => text::get(UiTextCategory::Messages, "placement.bridge.not_across").to_string(),
        BridgeRefusal::Occupied => text::get(UiTextCategory::Messages, "placement.bridge.occupied").to_string(),
        BridgeRefusal::TooWide => {
            text::format(UiTextCategory::Messages, "placement.bridge.too_wide", &[("cells", &MAX_BRIDGE_CELLS.to_string())])
        }
        BridgeRefusal::NoLanding => text::get(UiTextCategory::Messages, "placement.bridge.no_landing").to_string(),
        BridgeRefusal::CutsOffDocks => text::get(UiTextCategory::Messages, "placement.bridge.cuts_off_docks").to_string(),
    }
}

// The treasury can't pay `gold`: in debt, it pays nothing.
fn cannot_afford(context: &SimContext, gold: u32) -> String {
    if context.finance().is_in_debt() {
        text::get(UiTextCategory::Messages, "placement.in_debt").to_string()
    } else {
        text::format(UiTextCategory::Messages, "placement.cannot_afford", &[("gold", &gold.to_string())])
    }
}

// The first material the storage yards are short of, against what they hold; the gold first if the
// treasury is short of it too (as the build palette's tooltip says).
fn short_of_materials(context: &SimContext, tile_def: &TileDef) -> String {
    if !context.finance().can_afford(tile_def.cost) {
        return cannot_afford(context, tile_def.cost);
    }
    let short = tile_def.materials.iter().find_map(|item| {
        let stored = CityStock::available(context.world(), item.kind);
        (stored < item.count).then_some((item.kind, item.count, stored))
    });
    match short {
        Some((kind, needed, stored)) => text::format(UiTextCategory::Messages, "placement.short", &[
            ("name", &kind.display_name()),
            ("needed", &needed.to_string()),
            ("stored", &stored.to_string()),
        ]),
        None => cannot_afford(context, tile_def.cost),
    }
}

fn monument_text(refusal: MonumentRefusal, tile_def: &TileDef) -> String {
    let name = monuments::monument_for_tile(tile_def)
        .map_or_else(|| tile_def.name.to_string(), |def| monuments::monument_name(&def.id));
    match refusal {
        MonumentRefusal::AlreadyBuilt => {
            text::format(UiTextCategory::Messages, "placement.monument_built", &[("monument", &name)])
        }
        MonumentRefusal::NotOffered => {
            text::format(UiTextCategory::Messages, "placement.monument_not_offered", &[("monument", &name)])
        }
        MonumentRefusal::OffSite => {
            text::format(UiTextCategory::Messages, "placement.monument_off_site", &[("monument", &name)])
        }
    }
}

// What's in the way of `tile_def`: a walker (never a bird: it flies over what's placed under it and
// steps aside, unit::make_way_for_tile), a building, a wall, a field, rocks or plants, or ground it
// can't stand on. None for terrain painted over the same terrain.
fn obstruction_text(obstruction: &TileDef, tile_def: &TileDef) -> Option<String> {
    let text = if obstruction.is(TileKind::Unit) {
        if obstruction.sails {
            text::get(UiTextCategory::Messages, "placement.ship")
        } else {
            text::get(UiTextCategory::Messages, "placement.walker")
        }
    } else if obstruction.is(TileKind::Building | TileKind::Blocker) {
        text::get(UiTextCategory::Messages, "placement.building")
    } else if obstruction.is(TileKind::Wall) {
        text::get(UiTextCategory::Messages, "placement.wall")
    } else if obstruction.is(TileKind::Field) {
        text::get(UiTextCategory::Messages, "placement.field")
    } else if obstruction.is(TileKind::Rocks) {
        text::get(UiTextCategory::Messages, "placement.rocks")
    } else if obstruction.is(TileKind::Vegetation) {
        text::get(UiTextCategory::Messages, "placement.vegetation")
    } else if obstruction.is(TileKind::Terrain) {
        if obstruction.hash == tile_def.hash {
            return None;
        }
        let path_kind = obstruction.path_kind;
        if path_kind.is_water() {
            text::get(UiTextCategory::Messages, "placement.on_water")
        } else if obstruction.blocks_floods {
            text::get(UiTextCategory::Messages, "placement.on_dyke")
        } else if path_kind.is_road() {
            text::get(UiTextCategory::Messages, "placement.on_road")
        } else if path_kind.is_vacant_lot() {
            text::get(UiTextCategory::Messages, "placement.on_lot")
        } else {
            text::get(UiTextCategory::Messages, "placement.blocked")
        }
    } else {
        text::get(UiTextCategory::Messages, "placement.blocked")
    };
    Some(text.to_string())
}
