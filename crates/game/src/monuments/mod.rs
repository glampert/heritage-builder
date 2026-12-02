// Heritage monuments and the guilds that build them (docs/plans/monuments.md, milestone MG; GDD
// 5.15): a mission offers a monument, the player places it once on its site, and it's built stage
// by stage from materials the storage yards deliver and work the guilds' specialists do. The data
// is each realm's file (config.rs); the game's state is sim::CityMonuments.

pub mod config;

use common::coords::Cell;
pub use config::{MonumentConfigs, MonumentDef, MonumentStageDef, RealmMonumentsDef, stage_variation_name};
use engine::ui::text::{self, UiTextCategory};

use crate::{
    campaign::config::MonumentSiteDef,
    realm::Realm,
    sim::{SimContext, SimContextMut, monuments::MonumentState},
    tile::{TileKind, TileMap, TileMapLayerKind, sets::TileDef},
};

// The monument whose tile `tile_def` is, if it's one's.
pub fn monument_for_tile(tile_def: &TileDef) -> Option<&'static MonumentDef> {
    MonumentConfigs::get_or_load().realms.values().find_map(|def| def.monuments.iter().find(|m| m.tile == tile_def.name))
}

// Why the player can't place a monument's tile at `cell` (docs/plans/monuments.md, §2), if they
// can't: the game doesn't offer it (decision Q12), it stands already (once a game), or its footprint
// isn't within the site its offer marks (Q7). None for any other tile.
pub fn placement_refusal(context: &SimContext, tile_def: &TileDef, cell: Cell) -> Option<String> {
    let def = monument_for_tile(tile_def)?;
    let monuments = context.monuments();
    let name = monument_name(&def.id);
    let Some(offer) = monuments.offer(&def.id) else {
        return Some(format!("{name} isn't offered in this game."));
    };
    if monuments.get(&def.id).is_some() {
        return Some(format!("{name} stands already: a monument is built once."));
    }
    if let Some(site) = offer.site
        && !tile_def.cell_range(cell).iter().all(|cell| site.contains(cell))
    {
        return Some(format!(
            "{name} must stand on its site, from [{}, {}] to [{}, {}].",
            site.from[0], site.from[1], site.to[0], site.to[1]
        ));
    }
    None
}

// The site a monument's tile must stand in while the game offers it there and it isn't placed yet;
// None for any other tile.
pub fn site_for_tile(sim: &crate::sim::Simulation, tile_def: &TileDef) -> Option<MonumentSiteDef> {
    let def = monument_for_tile(tile_def)?;
    let monuments = sim.monuments();
    if monuments.get(&def.id).is_some() { None } else { monuments.site(&def.id) }
}

// A monument's tile placed at `cell`: the monument is recorded as placed this month, and its tile
// shows its stages finished (none).
pub fn on_placed(context: &SimContextMut, tile_def: &TileDef, cell: Cell) {
    let Some(def) = monument_for_tile(tile_def) else {
        return;
    };
    let now = context.calendar().ordinal_month();
    let monument = context.monuments_mut().place(def, cell, now).clone();
    show_stage(context.tile_map_mut(), &monument);
}

// A monument's tile cleared from `cell` (demolished or undone): its record goes, its progress with
// it (decision Q11).
pub fn on_cleared(context: &SimContextMut, tile_def: &TileDef, cell: Cell) {
    if let Some(def) = monument_for_tile(tile_def)
        && context.monuments().get(&def.id).is_some_and(|monument| monument.cell == cell)
    {
        context.monuments_mut().remove(&def.id);
    }
}

// Sets a monument's tile to the variation of its stages finished, `stage_<n>` (decision Q6: the
// stage under way is drawn in scaffolding in it).
pub fn show_stage(tile_map: &mut TileMap, monument: &MonumentState) {
    let Some(tile) = tile_map.try_tile_from_layer_mut(monument.cell, TileMapLayerKind::Objects) else {
        return;
    };
    if !tile.is(TileKind::Building) {
        return;
    }
    let name = stage_variation_name(monument.stages_finished() as usize);
    if let Some(index) = tile.tile_def().find_variation(&name)
        && tile.variation_index() != index
    {
        tile.set_variation_index(index);
    }
}

// Every placed monument's tile shows its stages finished (after automation sets them).
pub fn show_stages(context: &SimContextMut) {
    let monuments: Vec<MonumentState> = context.monuments().placed().to_vec();
    for monument in &monuments {
        show_stage(context.tile_map_mut(), monument);
    }
}

// A monument's stages, from its realm's file; 0 for a monument no file has.
pub fn stage_count(id: &str) -> u32 {
    MonumentConfigs::get_or_load().monument(id).map_or(0, |def| def.stages.len() as u32)
}

// A monument's name in the current language: "Temple of Learning".
pub fn monument_name(id: &str) -> String {
    text::get(UiTextCategory::Realm, &config::monument_name_key(id)).to_string()
}

// A stage's name in the current language: "The gate".
pub fn stage_name(monument: &str, stage: &str) -> String {
    text::get(UiTextCategory::Realm, &config::stage_name_key(monument, stage)).to_string()
}

// A specialty's name in the current language, in its realm's words: "Carpenters".
pub fn specialty_name(realm: Realm, id: &str) -> String {
    text::get(UiTextCategory::Realm, &config::specialty_name_key(realm, id)).to_string()
}
