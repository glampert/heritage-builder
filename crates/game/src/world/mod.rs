use common::coords::{Cell, CellRange, WorldToScreenTransform};
use engine::{log, save::*, ui::UiSystem};
use object::*;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use stats::*;
use strum::IntoDiscriminant;

use crate::{
    building::{
        BUILDING_ARCHETYPE_COUNT,
        Building,
        BuildingArchetypeKind,
        BuildingId,
        BuildingKind,
        config::BuildingConfigs,
    },
    constants::*,
    debug::DebugUiMode,
    prop::{Prop, PropId, config::PropConfigs},
    save_context::*,
    sim::{
        CityDefence,
        CityFaith,
        CityFloods,
        CityMonuments,
        CityRatings,
        CityTrade,
        Finance,
        SimCmds,
        SimContext,
        SimContextMut,
    },
    tile::{
        Tile,
        TileGameObjectHandle,
        TileKind,
        TileMap,
        TileMapLayerKind,
        TilePoolIndex,
        placement::{self, Clearing, Placement, TileClearingErr, TilePlacementErr},
        sets::{OBJECTS_UNITS_CATEGORY, TileDef, TileSets},
    },
    unit::{
        Unit,
        UnitId,
        config::{UnitConfigKey, UnitConfigs},
    },
};

pub mod city_stock;
pub mod object;
pub mod stats;

// ----------------------------------------------
// World
// ----------------------------------------------

// What the world stats count besides the world's own objects: the simulation's state (the
// treasury, the festivals held, the floods survived, the requests met, the raids survived, the
// ratings).
#[derive(Copy, Clone)]
pub struct StatsSources<'a> {
    pub finance: &'a Finance,
    pub faith: &'a CityFaith,
    pub floods: &'a CityFloods,
    pub trade: &'a CityTrade,
    pub defence: &'a CityDefence,
    pub monuments: &'a CityMonuments,
    pub ratings: &'a CityRatings,
}

impl StatsSources<'_> {
    fn tally(&self, stats: &mut WorldStats) {
        self.finance.tally(stats);
        self.faith.tally(stats);
        self.floods.tally(stats);
        self.trade.tally(stats);
        self.defence.tally(stats);
        self.monuments.tally(stats);
        self.ratings.tally(stats);
    }
}

// Holds the world state and provides queries.
#[derive(Serialize, Deserialize)]
pub struct World {
    #[serde(skip)]
    locked: bool, // Prevents spawning/despawning while locked.

    #[serde(skip)]
    stats: WorldStats,

    // One spawn pool per building archetype.
    // Iteration yields only *spawned* buildings.
    building_spawn_pools: [(BuildingArchetypeKind, SpawnPool<Building>); BUILDING_ARCHETYPE_COUNT],

    // All units, spawned and despawned.
    // Iteration yields only *spawned* units.
    unit_spawn_pool: SpawnPool<Unit>,

    // All world props (e.g. trees).
    prop_spawn_pool: SpawnPool<Prop>,
}

impl World {
    pub fn new() -> Self {
        Self {
            locked: false,
            // World Stats:
            stats: WorldStats::default(),
            // Buildings:
            building_spawn_pools: [
                (
                    BuildingArchetypeKind::ProducerBuilding,
                    SpawnPool::new(PRODUCER_BUILDINGS_POOL_CAPACITY, INITIAL_GENERATION),
                ),
                (
                    BuildingArchetypeKind::StorageBuilding,
                    SpawnPool::new(STORAGE_BUILDINGS_POOL_CAPACITY, INITIAL_GENERATION),
                ),
                (
                    BuildingArchetypeKind::ServiceBuilding,
                    SpawnPool::new(SERVICE_BUILDINGS_POOL_CAPACITY, INITIAL_GENERATION),
                ),
                (BuildingArchetypeKind::HouseBuilding, SpawnPool::new(HOUSE_BUILDINGS_POOL_CAPACITY, INITIAL_GENERATION)),
            ],
            // Units:
            unit_spawn_pool: SpawnPool::new(UNIT_SPAWN_POOL_CAPACITY, INITIAL_GENERATION),
            // Props:
            prop_spawn_pool: SpawnPool::new(PROP_SPAWN_POOL_CAPACITY, INITIAL_GENERATION),
        }
    }

    pub fn reset(&mut self, context: &SimContextMut) {
        debug_assert!(!self.is_locked(), "Cannot mutate locked world!");

        for (_, buildings) in &mut self.building_spawn_pools {
            buildings.clear(context, Building::despawned);
        }

        self.unit_spawn_pool.clear(context, Unit::despawned);
        self.prop_spawn_pool.clear(context, Prop::despawned);
    }

    pub fn update_unit_navigation(&mut self, context: &SimContextMut) {
        for unit in self.unit_spawn_pool.iter_mut() {
            unit.update_navigation(context);
        }
    }

    pub fn update(&mut self, cmds: &mut SimCmds, context: &SimContext) {
        self.stats.reset();

        context.stats_sources().tally(&mut self.stats);

        for unit in self.unit_spawn_pool.iter_mut() {
            unit.update(cmds, context);
            unit.tally(&mut self.stats);
        }

        for prop in self.prop_spawn_pool.iter_mut() {
            prop.update(cmds, context);
            prop.tally(&mut self.stats);
        }

        for (archetype_kind, buildings) in &mut self.building_spawn_pools {
            for building in buildings.iter_mut() {
                debug_assert!(building.archetype_kind() == *archetype_kind);
                building.update(cmds, context);
                building.tally(&mut self.stats);
            }
        }
    }

    // Recounts the stats from the current state without updating anything. update() recounts
    // them on every simulation step; this is for reads in between, such as right after a load,
    // when the treasury still reads zero until the first step.
    pub fn refresh_stats(&mut self, sources: StatsSources) {
        self.stats.reset();

        sources.tally(&mut self.stats);

        for unit in self.unit_spawn_pool.iter() {
            unit.tally(&mut self.stats);
        }

        for prop in self.prop_spawn_pool.iter() {
            prop.tally(&mut self.stats);
        }

        for (_, buildings) in &self.building_spawn_pools {
            for building in buildings.iter() {
                building.tally(&mut self.stats);
            }
        }
    }

    #[inline]
    pub fn stats(&self) -> &WorldStats {
        &self.stats
    }

    #[inline]
    pub fn stats_mut(&mut self) -> &mut WorldStats {
        &mut self.stats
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

    pub fn buildings_stats(&self) -> (usize, usize) {
        let mut buildings_spawned = 0;
        let mut peak_buildings_spawned = 0;

        for (_, buildings) in &self.building_spawn_pools {
            buildings_spawned += buildings.spawned_count();
            peak_buildings_spawned += buildings.spawned_peak();
        }

        (buildings_spawned, peak_buildings_spawned)
    }

    pub fn units_stats(&self) -> (usize, usize) {
        (self.unit_spawn_pool.spawned_count(), self.unit_spawn_pool.spawned_peak())
    }

    pub fn prop_stats(&self) -> (usize, usize) {
        (self.prop_spawn_pool.spawned_count(), self.prop_spawn_pool.spawned_peak())
    }

    pub fn find_game_object_for_tile(&self, tile: &Tile) -> Option<&dyn GameObject> {
        if tile.is(TileKind::Building) {
            self.find_building_for_tile(tile).map(|building| building as &dyn GameObject)
        } else if tile.is(TileKind::Unit) {
            self.find_unit_for_tile(tile).map(|unit| unit as &dyn GameObject)
        } else if tile.is(TileKind::Prop) {
            self.find_prop_for_tile(tile).map(|prop| prop as &dyn GameObject)
        } else {
            None
        }
    }

    pub fn find_game_object_for_tile_mut(&mut self, tile: &Tile) -> Option<&mut dyn GameObject> {
        if tile.is(TileKind::Building) {
            self.find_building_for_tile_mut(tile).map(|building| building as &mut dyn GameObject)
        } else if tile.is(TileKind::Unit) {
            self.find_unit_for_tile_mut(tile).map(|unit| unit as &mut dyn GameObject)
        } else if tile.is(TileKind::Prop) {
            self.find_prop_for_tile_mut(tile).map(|prop| prop as &mut dyn GameObject)
        } else {
            None
        }
    }

    // ----------------------
    // Callbacks:
    // ----------------------

    pub fn register_callbacks() {
        Building::register_callbacks();
        Unit::register_callbacks();
        Prop::register_callbacks();
    }

    // ----------------------
    // Buildings API:
    // ----------------------

    fn try_spawn_building_with_tile_def(
        &mut self,
        context: &SimContextMut,
        tile_base_cell: Cell,
        tile_def: &'static TileDef,
    ) -> Result<&mut Building, TilePlacementErr> {
        debug_assert!(!self.is_locked(), "Cannot spawn buildings while world is locked!");
        debug_assert!(tile_base_cell.is_valid());
        debug_assert!(tile_def.is_valid());
        debug_assert!(tile_def.is(TileKind::Building));

        // Allocate & place a Tile:
        match context.try_place_tile(tile_base_cell, tile_def) {
            Ok(tile) => {
                // Instantiate new Building:
                match BuildingConfigs::get().new_building_archetype_for_tile_def(tile_def, context.rng_mut()) {
                    Ok((building_kind, building_archetype)) => {
                        let archetype_kind = building_archetype.discriminant();
                        let buildings = self.buildings_pool_mut(archetype_kind);

                        let building = buildings.spawn(context, |building, context, id| {
                            building.spawned(context, id, building_kind, tile.cell_range(), building_archetype);
                        });
                        debug_assert!(building.is_spawned());

                        // Store building index and kind so we can refer back to it from the Tile instance.
                        tile.set_game_object_handle(TileGameObjectHandle::new_building(
                            building.id().index(),
                            building_kind.bits(),
                        ));

                        Ok(building)
                    }
                    Err(err) => {
                        placement::err!(
                            Placement::SpawnFailed,
                            "Failed to instantiate Building at cell {} with TileDef '{}': {err}",
                            tile_base_cell,
                            tile_def.name
                        )
                    }
                }
            }
            Err(err) => {
                placement::err_reason!(
                    Placement,
                    err.reason,
                    "Failed to place Building tile at cell {} with TileDef '{}': {}",
                    tile_base_cell,
                    tile_def.name,
                    err.message
                )
            }
        }
    }

    fn despawn_building(&mut self, context: &SimContextMut, building: &mut Building) -> Result<(), TileClearingErr> {
        debug_assert!(!self.is_locked(), "Cannot despawn buildings while world is locked!");

        let tile_base_cell = building.base_cell();
        debug_assert!(tile_base_cell.is_valid());

        let tile_map = context.tile_map_mut();

        // Find and validate associated Tile:
        let tile = match tile_map.find_tile(tile_base_cell, TileKind::Building) {
            Some(tile) => tile,
            None => {
                return placement::err!(Clearing::DespawnFailed, "Building should have an associated Tile in the TileMap!");
            }
        };

        let game_object_handle = tile.game_object_handle();
        if !game_object_handle.is_valid() {
            return placement::err!(
                Clearing::DespawnFailed,
                "Building tile '{}' {} should have a valid TileGameObjectHandle!",
                tile.name(),
                tile_base_cell
            );
        }

        // Remove the associated Tile:
        tile_map.try_clear_tile_from_layer(tile_base_cell, TileMapLayerKind::Objects)?;

        let pool_index = game_object_handle.index();
        let building_kind = BuildingKind::from_game_object_handle(game_object_handle);
        let archetype_kind = building_kind.archetype_kind();
        let buildings = self.buildings_pool_mut(archetype_kind);

        debug_assert!(pool_index == building.id().index());

        // Put the building instance back into the spawn pool.
        buildings.despawn(building, context, Building::despawned);
        Ok(())
    }

    fn despawn_building_at_cell(&mut self, context: &SimContextMut, tile_base_cell: Cell) -> Result<(), TileClearingErr> {
        debug_assert!(!self.is_locked(), "Cannot despawn buildings while world is locked!");
        debug_assert!(tile_base_cell.is_valid());

        let building = context.find_building_for_cell_mut(tile_base_cell).expect("Tile cell does not contain a Building!");

        self.despawn_building(context, building)
    }

    #[inline]
    pub fn find_building(&self, kind: BuildingKind, id: BuildingId) -> Option<&Building> {
        let buildings = self.buildings_pool(kind.archetype_kind());
        buildings.try_get(id)
    }

    #[inline]
    pub fn find_building_mut(&mut self, kind: BuildingKind, id: BuildingId) -> Option<&mut Building> {
        debug_assert!(!self.is_locked(), "Cannot mutate locked world!");
        let buildings = self.buildings_pool_mut(kind.archetype_kind());
        buildings.try_get_mut(id)
    }

    #[inline]
    pub fn find_building_for_tile(&self, tile: &Tile) -> Option<&Building> {
        let game_object_handle = tile.game_object_handle();
        if game_object_handle.is_valid() {
            let pool_index = game_object_handle.index();
            let building_kind = BuildingKind::from_game_object_handle(game_object_handle);
            let archetype_kind = building_kind.archetype_kind();
            let buildings = self.buildings_pool(archetype_kind);
            return buildings.try_get_at(pool_index); // NOTE: Does not perform generation check.
        }
        None
    }

    #[inline]
    pub fn find_building_for_tile_mut(&mut self, tile: &Tile) -> Option<&mut Building> {
        debug_assert!(!self.is_locked(), "Cannot mutate locked world!");
        let game_object_handle = tile.game_object_handle();
        if game_object_handle.is_valid() {
            let pool_index = game_object_handle.index();
            let building_kind = BuildingKind::from_game_object_handle(game_object_handle);
            let archetype_kind = building_kind.archetype_kind();
            let buildings = self.buildings_pool_mut(archetype_kind);
            return buildings.try_get_at_mut(pool_index); // NOTE: Does not perform generation check.
        }
        None
    }

    #[inline]
    pub fn find_building_for_cell(&self, cell: Cell, tile_map: &TileMap) -> Option<&Building> {
        if let Some(tile) = tile_map.find_tile(cell, TileKind::Building | TileKind::Blocker) {
            return self.find_building_for_tile(tile);
        }
        None
    }

    #[inline]
    pub fn find_building_for_cell_mut(&mut self, cell: Cell, tile_map: &TileMap) -> Option<&mut Building> {
        debug_assert!(!self.is_locked(), "Cannot mutate locked world!");
        if let Some(tile) = tile_map.find_tile(cell, TileKind::Building | TileKind::Blocker) {
            return self.find_building_for_tile_mut(tile);
        }
        None
    }

    #[inline]
    pub fn find_building_by_name(&self, name: &str, kind: BuildingKind) -> Option<&Building> {
        self.buildings_pool(kind.archetype_kind()).iter().find(|building| building.name() == name && building.is(kind))
    }

    #[inline]
    pub fn find_building_by_name_mut(&mut self, name: &str, kind: BuildingKind) -> Option<&mut Building> {
        debug_assert!(!self.is_locked(), "Cannot mutate locked world!");
        self.buildings_pool_mut(kind.archetype_kind())
            .iter_mut()
            .find(|building| building.name() == name && building.is(kind))
    }

    // Iterates every building in the world, whatever its kind: pool by pool, in a fixed order.
    // Visitor function should return true to continue iterating or false to stop.
    pub fn for_each_building_of_any_kind<F>(&self, mut visitor_fn: F)
    where
        F: FnMut(&Building) -> bool,
    {
        for (_, buildings) in &self.building_spawn_pools {
            for building in buildings.iter() {
                if !visitor_fn(building) {
                    return;
                }
            }
        }
    }

    // Every building in the world mutably, pool by pool in the same order as
    // for_each_building_of_any_kind. Visitor function should return true to continue iterating or
    // false to stop.
    pub fn for_each_building_of_any_kind_mut<F>(&mut self, mut visitor_fn: F)
    where
        F: FnMut(&mut Building) -> bool,
    {
        debug_assert!(!self.is_locked(), "Cannot mutate locked world!");

        for (_, buildings) in &mut self.building_spawn_pools {
            for building in buildings.iter_mut() {
                if !visitor_fn(building) {
                    return;
                }
            }
        }
    }

    // Iterates *all* buildings of a kind in the world, in unspecified order.
    // Visitor function should return true to continue iterating or false to stop.
    // `building_kinds` can be a combination of ORed BuildingKind flags.
    #[inline]
    pub fn for_each_building<F>(&self, building_kinds: BuildingKind, mut visitor_fn: F)
    where
        F: FnMut(&Building) -> bool,
    {
        let buildings = self.buildings_pool(building_kinds.archetype_kind());
        for building in buildings.iter() {
            if building.is(building_kinds) && !visitor_fn(building) {
                break;
            }
        }
    }

    #[inline]
    pub fn for_each_building_mut<F>(&mut self, building_kinds: BuildingKind, mut visitor_fn: F)
    where
        F: FnMut(&mut Building) -> bool,
    {
        debug_assert!(!self.is_locked(), "Cannot mutate locked world!");

        let buildings = self.buildings_pool_mut(building_kinds.archetype_kind());
        for building in buildings.iter_mut() {
            if building.is(building_kinds) && !visitor_fn(building) {
                break;
            }
        }
    }

    #[inline]
    fn buildings_pool(&self, archetype_kind: BuildingArchetypeKind) -> &SpawnPool<Building> {
        let (pool_archetype, buildings) = &self.building_spawn_pools[archetype_kind as usize];
        debug_assert!(archetype_kind == *pool_archetype);
        buildings
    }

    #[inline]
    fn buildings_pool_mut(&mut self, archetype_kind: BuildingArchetypeKind) -> &mut SpawnPool<Building> {
        let (pool_archetype, buildings) = &mut self.building_spawn_pools[archetype_kind as usize];
        debug_assert!(archetype_kind == *pool_archetype);
        buildings
    }

    // ----------------------
    // Buildings debug:
    // ----------------------

    pub fn draw_building_debug_popups(
        &mut self,
        context: &SimContext,
        ui_sys: &UiSystem,
        transform: WorldToScreenTransform,
        visible_range: CellRange,
    ) {
        for (archetype_kind, buildings) in &mut self.building_spawn_pools {
            for building in buildings.iter_mut() {
                debug_assert!(building.archetype_kind() == *archetype_kind);
                building.draw_debug_popups(context, ui_sys, transform, visible_range);
            }
        }
    }

    pub fn draw_building_debug_ui(
        &mut self,
        cmds: &mut SimCmds,
        context: &SimContextMut,
        ui_sys: &UiSystem,
        tile: &Tile,
        mode: DebugUiMode,
    ) {
        if let Some(building) = self.find_building_for_tile_mut(tile) {
            building.draw_debug_ui(cmds, context, ui_sys, mode);
        }
    }

    // ----------------------
    // Units API:
    // ----------------------

    fn try_spawn_unit_with_config(
        &mut self,
        context: &SimContextMut,
        unit_origin: Cell,
        unit_config: UnitConfigKey,
    ) -> Result<&mut Unit, TilePlacementErr> {
        debug_assert!(!self.is_locked(), "Cannot spawn units while world is locked!");
        debug_assert!(unit_origin.is_valid());

        let config = UnitConfigs::get().find_config_by_key(unit_config);

        // Find TileDef:
        if let Some(tile_def) = TileSets::get().find_tile_def_by_hash(
            TileMapLayerKind::Objects,
            OBJECTS_UNITS_CATEGORY.hash,
            config.tile_def_name_hash,
        ) {
            // Allocate & place a Tile:
            match context.try_place_tile(unit_origin, tile_def) {
                Ok(tile) => {
                    // Spawn unit:
                    let unit = self.unit_spawn_pool.spawn(context, |unit, _context, id| {
                        unit.spawned(tile, config, id);
                    });
                    debug_assert!(unit.is_spawned());

                    // Store unit index so we can refer back to it from the Tile instance.
                    tile.set_game_object_handle(TileGameObjectHandle::new_unit(unit.id().index(), unit.id().generation()));

                    Ok(unit)
                }
                Err(err) => {
                    placement::err_reason!(
                        Placement,
                        err.reason,
                        "Failed to spawn Unit at cell {} with TileDef '{}': {}",
                        unit_origin,
                        tile_def.name,
                        err.message
                    )
                }
            }
        } else {
            placement::err!(
                Placement::SpawnFailed,
                "Failed to spawn Unit at cell {} with config '{}': Cannot find TileDef '{}'!",
                unit_origin,
                unit_config,
                config.tile_def_name
            )
        }
    }

    fn try_spawn_unit_with_tile_def(
        &mut self,
        context: &SimContextMut,
        unit_origin: Cell,
        tile_def: &'static TileDef,
    ) -> Result<&mut Unit, TilePlacementErr> {
        debug_assert!(!self.is_locked(), "Cannot spawn units while world is locked!");
        debug_assert!(unit_origin.is_valid());
        debug_assert!(tile_def.is_valid());
        debug_assert!(tile_def.is(TileKind::Unit));

        // Allocate & place a Tile:
        match context.try_place_tile(unit_origin, tile_def) {
            Ok(tile) => {
                let config = UnitConfigs::get().find_config_by_hash(tile_def.hash, &tile_def.name);

                // Spawn unit:
                let unit = self.unit_spawn_pool.spawn(context, |unit, _context, id| {
                    unit.spawned(tile, config, id);
                });
                debug_assert!(unit.is_spawned());

                // Store unit index so we can refer back to it from the Tile instance.
                tile.set_game_object_handle(TileGameObjectHandle::new_unit(unit.id().index(), unit.id().generation()));

                Ok(unit)
            }
            Err(err) => {
                placement::err_reason!(
                    Placement,
                    err.reason,
                    "Failed to spawn Unit at cell {} with TileDef '{}': {}",
                    unit_origin,
                    tile_def.name,
                    err.message
                )
            }
        }
    }

    fn despawn_unit(&mut self, context: &SimContextMut, unit: &mut Unit) -> Result<(), TileClearingErr> {
        debug_assert!(!self.is_locked(), "Cannot despawn units while world is locked!");

        debug_assert!(unit.is_spawned());
        let tile_map = context.tile_map_mut();

        let tile_cell = unit.cell();
        debug_assert!(tile_cell.is_valid());

        let mut tiles = SmallVec::<[(TileGameObjectHandle, TilePoolIndex, Cell); 10]>::new();

        // Find and validate associated Tile:
        let tile = match tile_map.find_tile(tile_cell, TileKind::Unit) {
            Some(tile) => tile,
            None => return placement::err!(Clearing::DespawnFailed, "Unit should have an associated Tile in the TileMap!"),
        };

        tiles.push((tile.game_object_handle(), tile.index(), tile.base_cell()));

        if tile.is_stacked() {
            tile_map.visit_next_tiles(tile, |next_tile| {
                tiles.push((next_tile.game_object_handle(), next_tile.index(), next_tile.base_cell()));
            });
        }

        for (game_object_handle, tile_index, cell) in &tiles {
            if !game_object_handle.is_valid() {
                return placement::err!(
                    Clearing::DespawnFailed,
                    "Unit tile '{}' {} should have a valid TileGameObjectHandle!",
                    tile.name(),
                    tile_cell
                );
            }

            if game_object_handle.index() == unit.id().index() && game_object_handle.generation() == unit.id().generation() {
                debug_assert!(unit.cell() == *cell);
                debug_assert!(unit.tile_index() == *tile_index);

                // First remove the associated Tile:
                tile_map.try_clear_tile_from_layer_by_index(*tile_index, tile_cell, TileMapLayerKind::Objects)?;

                // Put the unit instance back into the spawn pool.
                self.unit_spawn_pool.despawn(unit, context, Unit::despawned);
                return Ok(());
            }
        }

        if cfg!(debug_assertions) {
            log::error!("Failed to find tile for Unit '{}' @ {}, id: {}.", unit.name(), tile_cell, unit.id());
            log::error!("--- Tiles @ {tile_cell} ---");

            for (game_object_handle, tile_index, cell) in &tiles {
                let id = UnitId::new(game_object_handle.generation(), game_object_handle.index());
                let unit = self.unit_spawn_pool.try_get_mut(id).unwrap();
                log::error!(" * Unit '{}': {game_object_handle:?}, {tile_index:?}, {cell:?}", unit.name());
            }

            panic!("Failed to find tile for Unit '{}' @ {}, id: {}.", unit.name(), tile_cell, unit.id());
        } else {
            placement::err!(
                Clearing::DespawnFailed,
                "Failed to find tile for Unit '{}' @ {}, id: {}.",
                unit.name(),
                tile_cell,
                unit.id()
            )
        }
    }

    fn despawn_unit_at_cell(&mut self, context: &SimContextMut, tile_base_cell: Cell) -> Result<(), TileClearingErr> {
        debug_assert!(!self.is_locked(), "Cannot despawn units while world is locked!");
        debug_assert!(tile_base_cell.is_valid());

        let mut units = SmallVec::<[&mut Unit; 10]>::new();

        let tile = match context.find_tile(tile_base_cell, TileKind::Unit) {
            Some(tile) => tile,
            None => return placement::err!(Clearing::DespawnFailed, "Tile cell does not contain a Unit!"),
        };

        let unit = match context.find_unit_for_tile_mut(tile) {
            Some(unit) => unit,
            None => {
                return placement::err!(Clearing::DespawnFailed, "Unit tile does not have a valid TileGameObjectHandle!");
            }
        };

        units.push(unit);

        if tile.is_stacked() {
            context.visit_next_tiles_mut(tile, |next_tile| {
                let next_unit = context
                    .find_unit_for_tile_mut(next_tile)
                    .expect("Next Unit tile does not have a valid TileGameObjectHandle!");

                units.push(next_unit);
            });
        }

        // This will take care of removing all tiles stacked at `tile_base_cell`.
        context.try_clear_tile_from_layer(tile_base_cell, TileMapLayerKind::Objects)?;

        // Despawn all units at this cell.
        for unit in units {
            context.world_mut().unit_spawn_pool.despawn(unit, context, Unit::despawned);
        }

        Ok(())
    }

    #[inline]
    pub fn find_unit(&self, id: UnitId) -> Option<&Unit> {
        self.unit_spawn_pool.try_get(id)
    }

    #[inline]
    pub fn find_unit_mut(&mut self, id: UnitId) -> Option<&mut Unit> {
        debug_assert!(!self.is_locked(), "Cannot mutate locked world!");
        self.unit_spawn_pool.try_get_mut(id)
    }

    #[inline]
    pub fn find_unit_for_tile(&self, tile: &Tile) -> Option<&Unit> {
        let game_object_handle = tile.game_object_handle();
        if game_object_handle.is_valid() {
            let id = UnitId::new(game_object_handle.generation(), game_object_handle.index());
            return self.unit_spawn_pool.try_get(id);
        }
        None
    }

    #[inline]
    pub fn find_unit_for_tile_mut(&mut self, tile: &Tile) -> Option<&mut Unit> {
        debug_assert!(!self.is_locked(), "Cannot mutate locked world!");
        let game_object_handle = tile.game_object_handle();
        if game_object_handle.is_valid() {
            let id = UnitId::new(game_object_handle.generation(), game_object_handle.index());
            return self.unit_spawn_pool.try_get_mut(id);
        }
        None
    }

    #[inline]
    pub fn find_unit_for_cell(&self, cell: Cell, tile_map: &TileMap) -> Option<&Unit> {
        if let Some(tile) = tile_map.find_tile(cell, TileKind::Unit) {
            return self.find_unit_for_tile(tile);
        }
        None
    }

    #[inline]
    pub fn find_unit_for_cell_mut(&mut self, cell: Cell, tile_map: &TileMap) -> Option<&mut Unit> {
        debug_assert!(!self.is_locked(), "Cannot mutate locked world!");
        if let Some(tile) = tile_map.find_tile(cell, TileKind::Unit) {
            return self.find_unit_for_tile_mut(tile);
        }
        None
    }

    #[inline]
    pub fn find_unit_by_name(&self, name: &str) -> Option<&Unit> {
        self.unit_spawn_pool.iter().find(|unit| unit.name() == name)
    }

    #[inline]
    pub fn find_unit_by_name_mut(&mut self, name: &str) -> Option<&mut Unit> {
        debug_assert!(!self.is_locked(), "Cannot mutate locked world!");
        self.unit_spawn_pool.iter_mut().find(|unit| unit.name() == name)
    }

    #[inline]
    pub fn for_each_unit<F>(&self, mut visitor_fn: F)
    where
        F: FnMut(&Unit) -> bool,
    {
        for unit in self.unit_spawn_pool.iter() {
            if !visitor_fn(unit) {
                break;
            }
        }
    }

    #[inline]
    pub fn for_each_unit_mut<F>(&mut self, mut visitor_fn: F)
    where
        F: FnMut(&mut Unit) -> bool,
    {
        debug_assert!(!self.is_locked(), "Cannot mutate locked world!");

        for unit in self.unit_spawn_pool.iter_mut() {
            if !visitor_fn(unit) {
                break;
            }
        }
    }

    // ----------------------
    // Units debug:
    // ----------------------

    pub fn draw_unit_debug_popups(
        &mut self,
        context: &SimContext,
        ui_sys: &UiSystem,
        transform: WorldToScreenTransform,
        visible_range: CellRange,
    ) {
        for unit in self.unit_spawn_pool.iter_mut() {
            unit.draw_debug_popups(context, ui_sys, transform, visible_range);
        }
    }

    pub fn draw_unit_debug_ui(
        &mut self,
        cmds: &mut SimCmds,
        context: &SimContextMut,
        ui_sys: &UiSystem,
        tile: &Tile,
        mode: DebugUiMode,
    ) {
        if let Some(unit) = self.find_unit_for_tile_mut(tile) {
            unit.draw_debug_ui(cmds, context, ui_sys, mode);
        }
    }

    // ----------------------
    // Props API:
    // ----------------------

    fn try_spawn_prop_with_tile_def(
        &mut self,
        context: &SimContextMut,
        prop_base_cell: Cell,
        tile_def: &'static TileDef,
    ) -> Result<&mut Prop, TilePlacementErr> {
        debug_assert!(!self.is_locked(), "Cannot spawn props while world is locked!");
        debug_assert!(prop_base_cell.is_valid());
        debug_assert!(tile_def.is_valid());
        debug_assert!(tile_def.is(TileKind::Prop));

        // Allocate & place a Tile:
        match context.try_place_tile(prop_base_cell, tile_def) {
            Ok(tile) => {
                let config = PropConfigs::get().find_config_by_hash(tile_def.hash, &tile_def.name);

                // Spawn prop:
                let prop = self.prop_spawn_pool.spawn(context, |prop, _context, id| {
                    prop.spawned(tile, config, id);
                });
                debug_assert!(prop.is_spawned());

                // Store prop index so we can refer back to it from the Tile instance.
                tile.set_game_object_handle(TileGameObjectHandle::new_prop(prop.id().index(), prop.id().generation()));

                Ok(prop)
            }
            Err(err) => {
                placement::err_reason!(
                    Placement,
                    err.reason,
                    "Failed to spawn Prop at cell {} with TileDef '{}': {}",
                    prop_base_cell,
                    tile_def.name,
                    err.message
                )
            }
        }
    }

    fn despawn_prop(&mut self, context: &SimContextMut, prop: &mut Prop) -> Result<(), TileClearingErr> {
        debug_assert!(!self.is_locked(), "Cannot despawn props while world is locked!");

        let tile_base_cell = prop.cell();
        debug_assert!(tile_base_cell.is_valid());

        let tile_map = context.tile_map_mut();

        // Find and validate associated Tile:
        let tile = match tile_map.find_tile(tile_base_cell, TileKind::Prop) {
            Some(tile) => tile,
            None => return placement::err!(Clearing::DespawnFailed, "Prop should have an associated Tile in the TileMap!"),
        };

        let game_object_handle = tile.game_object_handle();
        if !game_object_handle.is_valid() {
            return placement::err!(
                Clearing::DespawnFailed,
                "Prop tile '{}' {} should have a valid TileGameObjectHandle!",
                tile.name(),
                tile_base_cell
            );
        }

        debug_assert!(game_object_handle.index() == prop.id().index());
        debug_assert!(game_object_handle.generation() == prop.id().generation());

        // Remove the associated Tile:
        tile_map.try_clear_tile_from_layer(tile_base_cell, TileMapLayerKind::Objects)?;

        // Despawn prop instance:
        self.prop_spawn_pool.despawn(prop, context, Prop::despawned);
        Ok(())
    }

    fn despawn_prop_at_cell(&mut self, context: &SimContextMut, tile_base_cell: Cell) -> Result<(), TileClearingErr> {
        debug_assert!(!self.is_locked(), "Cannot despawn props while world is locked!");
        debug_assert!(tile_base_cell.is_valid());

        let prop = context.find_prop_for_cell_mut(tile_base_cell).expect("Tile cell does not contain a Prop!");

        self.despawn_prop(context, prop)
    }

    #[inline]
    pub fn find_prop(&self, id: PropId) -> Option<&Prop> {
        self.prop_spawn_pool.try_get(id)
    }

    #[inline]
    pub fn find_prop_mut(&mut self, id: PropId) -> Option<&mut Prop> {
        debug_assert!(!self.is_locked(), "Cannot mutate locked world!");
        self.prop_spawn_pool.try_get_mut(id)
    }

    #[inline]
    pub fn find_prop_for_tile(&self, tile: &Tile) -> Option<&Prop> {
        let game_object_handle = tile.game_object_handle();
        if game_object_handle.is_valid() {
            let id = PropId::new(game_object_handle.generation(), game_object_handle.index());
            return self.prop_spawn_pool.try_get(id);
        }
        None
    }

    #[inline]
    pub fn find_prop_for_tile_mut(&mut self, tile: &Tile) -> Option<&mut Prop> {
        debug_assert!(!self.is_locked(), "Cannot mutate locked world!");
        let game_object_handle = tile.game_object_handle();
        if game_object_handle.is_valid() {
            let id = PropId::new(game_object_handle.generation(), game_object_handle.index());
            return self.prop_spawn_pool.try_get_mut(id);
        }
        None
    }

    #[inline]
    pub fn find_prop_for_cell(&self, cell: Cell, tile_map: &TileMap) -> Option<&Prop> {
        if let Some(tile) = tile_map.find_tile(cell, TileKind::Prop) {
            return self.find_prop_for_tile(tile);
        }
        None
    }

    #[inline]
    pub fn find_prop_for_cell_mut(&mut self, cell: Cell, tile_map: &TileMap) -> Option<&mut Prop> {
        debug_assert!(!self.is_locked(), "Cannot mutate locked world!");
        if let Some(tile) = tile_map.find_tile(cell, TileKind::Prop) {
            return self.find_prop_for_tile_mut(tile);
        }
        None
    }

    #[inline]
    pub fn find_prop_by_name(&self, name: &str) -> Option<&Prop> {
        self.prop_spawn_pool.iter().find(|prop| prop.name() == name)
    }

    #[inline]
    pub fn find_prop_by_name_mut(&mut self, name: &str) -> Option<&mut Prop> {
        debug_assert!(!self.is_locked(), "Cannot mutate locked world!");
        self.prop_spawn_pool.iter_mut().find(|prop| prop.name() == name)
    }

    #[inline]
    pub fn for_each_prop<F>(&self, mut visitor_fn: F)
    where
        F: FnMut(&Prop) -> bool,
    {
        for prop in self.prop_spawn_pool.iter() {
            if !visitor_fn(prop) {
                break;
            }
        }
    }

    #[inline]
    pub fn for_each_prop_mut<F>(&mut self, mut visitor_fn: F)
    where
        F: FnMut(&mut Prop) -> bool,
    {
        debug_assert!(!self.is_locked(), "Cannot mutate locked world!");

        for prop in self.prop_spawn_pool.iter_mut() {
            if !visitor_fn(prop) {
                break;
            }
        }
    }

    // ----------------------
    // Props debug:
    // ----------------------

    pub fn draw_prop_debug_popups(
        &mut self,
        context: &SimContext,
        ui_sys: &UiSystem,
        transform: WorldToScreenTransform,
        visible_range: CellRange,
    ) {
        for prop in self.prop_spawn_pool.iter_mut() {
            prop.draw_debug_popups(context, ui_sys, transform, visible_range);
        }
    }

    pub fn draw_prop_debug_ui(
        &mut self,
        cmds: &mut SimCmds,
        context: &SimContextMut,
        ui_sys: &UiSystem,
        tile: &Tile,
        mode: DebugUiMode,
    ) {
        if let Some(prop) = self.find_prop_for_tile_mut(tile) {
            prop.draw_debug_ui(cmds, context, ui_sys, mode);
        }
    }
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

// ----------------------------------------------
// Save/Load for World
// ----------------------------------------------

impl Save for World {
    fn pre_save(&mut self, context: &mut PreSaveContext) {
        debug_assert!(!self.is_locked(), "World should not be locked while saving!");

        for unit in self.unit_spawn_pool.iter_mut() {
            unit.pre_save(context);
        }

        for prop in self.prop_spawn_pool.iter_mut() {
            prop.pre_save(context);
        }

        for (archetype_kind, buildings) in &mut self.building_spawn_pools {
            for building in buildings.iter_mut() {
                debug_assert!(building.archetype_kind() == *archetype_kind);
                building.pre_save(context);
            }
        }
    }

    fn save(&self, state: &mut SaveStateImpl) -> SaveResult {
        debug_assert!(!self.is_locked(), "World should not be locked while saving!");
        state.save(self)
    }

    fn post_save(&mut self, context: &mut PostSaveContext) {
        debug_assert!(!self.is_locked(), "World should not be locked while saving!");

        for unit in self.unit_spawn_pool.iter_mut() {
            unit.post_save(context);
        }

        for prop in self.prop_spawn_pool.iter_mut() {
            prop.post_save(context);
        }

        for (archetype_kind, buildings) in &mut self.building_spawn_pools {
            for building in buildings.iter_mut() {
                debug_assert!(building.archetype_kind() == *archetype_kind);
                building.post_save(context);
            }
        }
    }
}

impl Load for World {
    fn pre_load(&mut self, context: &mut PreLoadContext) {
        debug_assert!(!self.is_locked(), "World should not be locked while loading!");

        for unit in self.unit_spawn_pool.iter_mut() {
            unit.pre_load(context);
        }

        for prop in self.prop_spawn_pool.iter_mut() {
            prop.pre_load(context);
        }

        for (archetype_kind, buildings) in &mut self.building_spawn_pools {
            for building in buildings.iter_mut() {
                debug_assert!(building.archetype_kind() == *archetype_kind);
                building.pre_load(context);
            }
        }
    }

    fn load(&mut self, state: &SaveStateImpl) -> LoadResult {
        debug_assert!(!self.is_locked(), "World should not be locked while loading!");
        state.load(self)
    }

    fn post_load(&mut self, context: &mut PostLoadContext) {
        debug_assert!(!self.is_locked(), "World should not be locked while loading!");

        self.stats.reset();

        for unit in self.unit_spawn_pool.iter_mut() {
            unit.post_load(context);
            unit.tally(&mut self.stats);
        }

        for prop in self.prop_spawn_pool.iter_mut() {
            prop.post_load(context);
            prop.tally(&mut self.stats);
        }

        for (archetype_kind, buildings) in &mut self.building_spawn_pools {
            for building in buildings.iter_mut() {
                debug_assert!(building.archetype_kind() == *archetype_kind);
                building.post_load(context);
                building.tally(&mut self.stats);
            }
        }
    }
}
