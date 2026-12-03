// Heritage monuments and the guilds that build them (docs/plans/monuments.md, milestone MG; GDD
// 5.15): a mission offers a monument, the player places it once on its site, and it's built stage
// by stage from materials the storage yards deliver and work the guilds' specialists do (guilds.rs),
// and once finished gives its bonuses and is told (finishing.rs). The data is each realm's file
// (config.rs); the game's state is sim::CityMonuments.

pub mod config;
mod finishing;
mod guilds;

use common::coords::Cell;
pub use config::{MonumentConfigs, MonumentDef, MonumentStageDef, RealmMonumentsDef, SpecialtyDef, stage_variation_name};
use engine::ui::text::{self, UiTextCategory};
pub use finishing::*;
pub use guilds::*;

use crate::{
    building::{Building, BuildingKind, BuildingKindAndId, BuildingTileInfo, BuildingVisitResult},
    campaign::config::MonumentSiteDef,
    config::GameConfigs,
    pathfind::NodeKind as PathNodeKind,
    realm::Realm,
    sim::{SimContext, SimContextMut, monuments::MonumentState, resources::ResourceKind},
    tile::{
        TileKind,
        TileMap,
        TileMapLayerKind,
        placement::{TilePlacementErr, TilePlacementErrReason},
        sets::TileDef,
    },
    unit::{Unit, task::UnitTaskDeliverToBuilding},
};

// The monument whose tile `tile_def` is, if it's one's.
pub fn monument_for_tile(tile_def: &TileDef) -> Option<&'static MonumentDef> {
    MonumentConfigs::get_or_load().realms.values().find_map(|def| def.monuments.iter().find(|m| m.tile == tile_def.name))
}

// Why a monument's tile can't be placed (placement_refusal): the player reads it in the toast
// (menu::refusals).
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum MonumentRefusal {
    AlreadyBuilt, // It stands already: a monument is built once a game.
    NotOffered,   // The game doesn't offer it (decision Q12).
    OffSite,      // Its footprint isn't within the site its offer marks (Q7).
}

// Why the player can't place a monument's tile at `cell` (docs/plans/monuments.md, §2), if they
// can't: the game doesn't offer it (decision Q12), it stands already (once a game), or its footprint
// isn't within the site its offer marks (Q7). None for any other tile. The `instant_monuments`
// cheat lets one stand anywhere in any game, once.
pub fn placement_refusal(context: &SimContext, tile_def: &TileDef, cell: Cell) -> Option<TilePlacementErr> {
    let refused = |refusal, message| Some(TilePlacementErr { reason: TilePlacementErrReason::Monument(refusal), message });
    let def = monument_for_tile(tile_def)?;
    let monuments = context.monuments();
    let name = monument_name(&def.id);
    if monuments.get(&def.id).is_some() {
        return refused(MonumentRefusal::AlreadyBuilt, format!("{name} stands already: a monument is built once."));
    }
    if crate::cheats::get().instant_monuments {
        return None;
    }
    let Some(offer) = monuments.offer(&def.id) else {
        return refused(MonumentRefusal::NotOffered, format!("{name} isn't offered in this game."));
    };
    if let Some(site) = offer.site
        && !tile_def.cell_range(cell).iter().all(|cell| site.contains(cell))
    {
        return refused(
            MonumentRefusal::OffSite,
            format!(
                "{name} must stand on its site, from [{}, {}] to [{}, {}].",
                site.from[0], site.from[1], site.to[0], site.to[1]
            ),
        );
    }
    None
}

// The site a monument's tile must stand in while the game offers it there and it isn't placed yet;
// None for any other tile.
pub fn site_for_tile(sim: &crate::sim::Simulation, tile_def: &TileDef) -> Option<MonumentSiteDef> {
    let def = monument_for_tile(tile_def)?;
    let monuments = sim.monuments();
    if monuments.get(&def.id).is_some() || crate::cheats::get().instant_monuments { None } else { monuments.site(&def.id) }
}

// A monument's tile placed at `cell`: the monument is recorded as placed this month, and its tile
// shows its stages finished: none, or, under the `instant_monuments` cheat, every one, built
// quietly (its materials and work all in; no notice, no favour), as monuments.set builds them.
pub fn on_placed(context: &SimContextMut, tile_def: &TileDef, cell: Cell) {
    let Some(def) = monument_for_tile(tile_def) else {
        return;
    };
    let now = context.calendar().ordinal_month();
    let monument = {
        let monument = context.monuments_mut().place(def, cell, now);
        if crate::cheats::get().instant_monuments {
            monument.build_all(def, now);
        }
        monument.clone()
    };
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

// ----------------------------------------------
// Deliveries (docs/plans/monuments.md, §3)
// ----------------------------------------------

// A load a store's runner takes to a monument's site.
pub struct MonumentDelivery {
    pub target: BuildingKindAndId,
    pub target_tile: BuildingTileInfo,
    pub kind: ResourceKind,
    pub count: u32,
}

// What a store sends to the monuments once its own errands are done (decision Q1): a load of the
// first material a monument within the stores' reach of `road_link` along the roads still needs
// (its stage under way's, then the next stage's) that the store holds (`held`) and that isn't on
// its way already, at most `load`.
pub fn delivery_for_store(
    context: &SimContext,
    road_link: Cell,
    load: u32,
    held: impl Fn(ResourceKind) -> u32,
) -> Option<MonumentDelivery> {
    let configs = MonumentConfigs::get_or_load();
    let reach = GameConfigs::get().sim.storage_reach;
    for monument in context.monuments().placed() {
        if monument.is_finished() {
            continue;
        }
        let Some(def) = configs.monument(&monument.id) else {
            continue;
        };
        let Some(building) = monument_building(context, monument) else {
            continue;
        };
        if !building.is_linked_to_road() {
            continue;
        }
        let target = building.kind_and_id();
        let target_tile = building.tile_info();

        // Its materials, the stage under way's first; the first this store can help with.
        let wanted = monument.stages_taking_materials().find_map(|index| {
            def.stages.get(index)?.materials().into_iter().find_map(|(kind, _)| {
                let needed = monument.still_needed(def, kind).saturating_sub(in_transit(context, target, kind));
                let count = needed.min(held(kind)).min(load);
                (count != 0).then_some((kind, count))
            })
        });
        let Some((kind, count)) = wanted else {
            continue;
        };
        // Within the stores' reach along the roads.
        let in_reach = context
            .find_nearest_buildings(road_link, BuildingKind::Monument, PathNodeKind::Road, Some(reach), |found, _| {
                found.kind_and_id() != target // Stop at it.
            })
            .is_some();
        if in_reach {
            return Some(MonumentDelivery { target, target_tile, kind, count });
        }
    }
    None
}

// What of `kind` is on its way to a monument's building: the loads runners carry to it.
pub fn in_transit(context: &SimContext, target: BuildingKindAndId, kind: ResourceKind) -> u32 {
    in_transit_in(context.world(), context.task_manager(), target, kind)
}

pub fn in_transit_in(
    world: &crate::world::World,
    task_manager: &crate::unit::task::UnitTaskManager,
    target: BuildingKindAndId,
    kind: ResourceKind,
) -> u32 {
    let mut count = 0;
    world.for_each_unit(|unit| {
        if let Some(task) = unit.current_task_as::<UnitTaskDeliverToBuilding>(task_manager)
            && task.target_building == target
            && task.resource_kind == kind
            && task.is_heading_to_target()
        {
            count += unit.peek_inventory().filter(|item| item.kind == kind).map_or(task.resource_count, |item| item.count);
        }
        true
    });
    count
}

// A monument's building on the map, by its base cell.
pub fn monument_building<'a>(context: &'a SimContext, monument: &MonumentState) -> Option<&'a Building> {
    context.find_building_for_cell(monument.cell).filter(|building| building.kind() == BuildingKind::Monument)
}

// A monument's building visited: a runner with its load gives it what its stages taking materials
// still need (CityMonuments's receive); what's left goes back with it.
pub fn visited_by(base_cell: Cell, unit: &mut Unit, context: &SimContextMut) -> BuildingVisitResult {
    let Some(task) = unit.current_task_as::<UnitTaskDeliverToBuilding>(context.task_manager()) else {
        return BuildingVisitResult::Refused;
    };
    let kind = task.resource_kind;
    let Some(item) = unit.peek_inventory().filter(|item| item.kind == kind && item.count != 0) else {
        return BuildingVisitResult::Refused;
    };
    let configs = MonumentConfigs::get_or_load();
    let Some(id) = context.monuments().at(base_cell).map(|monument| monument.id.clone()) else {
        return BuildingVisitResult::Refused;
    };
    let Some(def) = configs.monument(&id) else {
        return BuildingVisitResult::Refused;
    };
    let taken = context.monuments_mut().get_mut(&id).map_or(0, |monument| monument.receive(def, kind, item.count));
    if taken == 0 {
        return BuildingVisitResult::Refused;
    }
    let removed = unit.remove_resources(kind, taken);
    debug_assert_eq!(removed, taken);
    BuildingVisitResult::Accepted
}
