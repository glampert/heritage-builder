#![allow(clippy::while_let_on_iterator)]

use core::{iter, slice};

use bitvec::vec::BitVec;
use common::coords::{Cell, CellRange, WorldToScreenTransform};
use engine::{log, ui::UiSystem};
use serde::{
    Deserialize,
    Deserializer,
    Serialize,
    Serializer,
    de::{SeqAccess, Visitor},
    ser::SerializeSeq,
};

use super::{
    city_stock::{CityStock, MissingCost, Withdrawal},
    stats::WorldStats,
};
use crate::{
    building::{
        Building,
        BuildingKindAndId,
        construction::{self, ConstructionMode, ConstructionSite},
    },
    cheats,
    constants::*,
    debug::DebugUiMode,
    prop::{Prop, PropId},
    save_context::*,
    sim::{SimCmds, SimContext, SimContextMut, finance::LedgerCategory},
    tile::{
        Tile,
        TileFlags,
        TileKind,
        TileMapLayerKind,
        placement::{self, Placement, TileClearingErr, TilePlacementErr},
        sets::{PresetTiles, TileDef},
    },
    undo_redo::GameObjectSavedState,
    unit::{self, Unit, UnitId, config::UnitConfigKey},
};

// ----------------------------------------------
// GenerationalIndex
// ----------------------------------------------

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct GenerationalIndex {
    generation: u32,
    index: u32, // Index into spawn pool; u32::MAX = invalid.
}

impl GenerationalIndex {
    #[inline]
    pub fn new(generation: u32, index: usize) -> Self {
        // Reserved value for invalid.
        debug_assert!(generation < u32::MAX);
        debug_assert!(index < u32::MAX as usize);
        Self { generation, index: index.try_into().expect("Index cannot fit into u32!") }
    }

    #[inline]
    pub const fn invalid() -> Self {
        Self { generation: u32::MAX, index: u32::MAX }
    }

    #[inline]
    pub fn is_valid(self) -> bool {
        self.generation < u32::MAX && self.index < u32::MAX
    }

    #[inline]
    pub fn generation(self) -> u32 {
        self.generation
    }

    #[inline]
    pub fn index(self) -> usize {
        self.index as usize
    }
}

impl Default for GenerationalIndex {
    #[inline]
    fn default() -> Self {
        Self::invalid()
    }
}

impl std::fmt::Display for GenerationalIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if self.is_valid() { write!(f, "[{},{}]", self.generation, self.index) } else { write!(f, "[invalid]") }
    }
}

// ----------------------------------------------
// GameObject
// ----------------------------------------------

pub trait GameObject {
    fn id(&self) -> GenerationalIndex;

    #[inline]
    fn is_spawned(&self) -> bool {
        self.id().is_valid()
    }

    // Update:
    fn update(&mut self, cmds: &mut SimCmds, context: &SimContext);
    fn tally(&self, stats: &mut WorldStats);

    // Save/load support:
    fn pre_save(&mut self, _context: &mut PreSaveContext) {}
    fn post_save(&mut self, _context: &mut PostSaveContext) {}
    fn pre_load(&mut self, _context: &mut PreLoadContext) {}
    fn post_load(&mut self, _context: &mut PostLoadContext) {}

    // Optional undo/redo support:
    fn undo_redo_record(&self) -> Option<Box<dyn GameObjectSavedState>> {
        None
    }
    fn undo_redo_apply(&mut self, _state: &dyn GameObjectSavedState) {}

    // Debug:
    fn draw_debug_ui(&mut self, cmds: &mut SimCmds, context: &SimContextMut, ui_sys: &UiSystem, mode: DebugUiMode);

    fn draw_debug_popups(
        &mut self,
        context: &SimContext,
        ui_sys: &UiSystem,
        transform: WorldToScreenTransform,
        visible_range: CellRange,
    );
}

// ----------------------------------------------
// SpawnPool
// ----------------------------------------------

pub struct SpawnPool<T> {
    instances: Vec<T>,
    spawned: BitVec,
    generation: u32,
    peak: usize,
}

pub struct SpawnPoolIter<'a, T> {
    instances: iter::Enumerate<slice::Iter<'a, T>>,
    spawned: &'a BitVec,
}

pub struct SpawnPoolIterMut<'a, T> {
    instances: iter::Enumerate<slice::IterMut<'a, T>>,
    spawned: &'a BitVec,
}

impl<'a, T> Iterator for SpawnPoolIter<'a, T> {
    type Item = &'a T;
    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        // Yields only *spawned* instances.
        while let Some((index, instance)) = self.instances.next() {
            if self.spawned[index] {
                return Some(instance);
            }
        }
        None
    }
}

impl<T> iter::FusedIterator for SpawnPoolIter<'_, T> {}

impl<'a, T> Iterator for SpawnPoolIterMut<'a, T> {
    type Item = &'a mut T;
    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        // Yields only *spawned* instances.
        while let Some((index, instance)) = self.instances.next() {
            if self.spawned[index] {
                return Some(instance);
            }
        }
        None
    }
}

impl<T> iter::FusedIterator for SpawnPoolIterMut<'_, T> {}

impl<T> SpawnPool<T>
where
    T: GameObject + Clone + Default,
{
    pub fn new(capacity: usize, generation: u32) -> Self {
        let default_instance = T::default();
        Self { instances: vec![default_instance; capacity], spawned: BitVec::repeat(false, capacity), generation, peak: 0 }
    }

    pub fn clear<F>(&mut self, context: &SimContextMut, on_despawned_fn: F)
    where
        F: Fn(&mut T, &SimContextMut),
    {
        debug_assert!(self.is_valid());

        for instance in self.iter_mut() {
            on_despawned_fn(instance, context);
        }

        self.instances.fill(T::default());
        self.spawned.fill(false);
    }

    pub fn spawn<F>(&mut self, context: &SimContextMut, on_spawned_fn: F) -> &mut T
    where
        F: FnOnce(&mut T, &SimContextMut, GenerationalIndex),
    {
        debug_assert!(self.is_valid());

        let generation = self.generation;
        self.generation += 1;

        // Try find a free slot to reuse:
        if let Some(recycled_index) = self.spawned.first_zero() {
            let recycled_instance = &mut self.instances[recycled_index];

            debug_assert!(!recycled_instance.is_spawned());
            on_spawned_fn(recycled_instance, context, GenerationalIndex::new(generation, recycled_index));

            self.spawned.set(recycled_index, true);
            self.peak = self.peak.max(self.spawned.count_ones());

            return recycled_instance;
        }

        // Need to instantiate a new one.
        let new_index = self.instances.len();
        let mut new_instance = T::default();

        debug_assert!(!new_instance.is_spawned());
        on_spawned_fn(&mut new_instance, context, GenerationalIndex::new(generation, new_index));

        self.instances.push(new_instance);
        self.spawned.push(true);
        self.peak = self.peak.max(self.spawned.count_ones());

        &mut self.instances[new_index]
    }

    pub fn despawn<F>(&mut self, instance: &mut T, context: &SimContextMut, on_despawned_fn: F)
    where
        F: FnOnce(&mut T, &SimContextMut),
    {
        debug_assert!(self.is_valid());
        debug_assert!(instance.is_spawned());

        let index = instance.id().index();
        debug_assert!(self.spawned[index]);
        debug_assert!(std::ptr::eq(&self.instances[index], instance)); // Ensure addresses are the same.

        on_despawned_fn(instance, context);
        self.spawned.set(index, false);
    }

    #[inline]
    pub fn spawned_count(&self) -> usize {
        self.spawned.count_ones()
    }

    #[inline]
    pub fn spawned_peak(&self) -> usize {
        self.peak
    }

    #[inline]
    pub fn is_valid(&self) -> bool {
        self.instances.len() == self.spawned.len()
    }

    #[inline]
    pub fn iter(&self) -> SpawnPoolIter<'_, T> {
        SpawnPoolIter { instances: self.instances.iter().enumerate(), spawned: &self.spawned }
    }

    #[inline]
    pub fn iter_mut(&mut self) -> SpawnPoolIterMut<'_, T> {
        SpawnPoolIterMut { instances: self.instances.iter_mut().enumerate(), spawned: &self.spawned }
    }

    #[inline]
    pub fn try_get(&self, id: GenerationalIndex) -> Option<&T> {
        debug_assert!(self.is_valid());

        if !id.is_valid() {
            return None;
        }

        // Ids can come from outside (automation commands), so check the bounds.
        let index = id.index();
        if !self.spawned.get(index).is_some_and(|spawned| *spawned) {
            return None;
        }

        let instance = &self.instances[index];
        debug_assert!(instance.is_spawned());

        if instance.id().generation != id.generation() {
            return None;
        }

        Some(instance)
    }

    #[inline]
    pub fn try_get_mut(&mut self, id: GenerationalIndex) -> Option<&mut T> {
        debug_assert!(self.is_valid());

        if !id.is_valid() {
            return None;
        }

        let index = id.index();
        if !self.spawned.get(index).is_some_and(|spawned| *spawned) {
            return None;
        }

        let instance = &mut self.instances[index];
        debug_assert!(instance.is_spawned());

        if instance.id().generation != id.generation() {
            return None;
        }

        Some(instance)
    }

    #[inline]
    pub fn try_get_at(&self, index: usize) -> Option<&T> {
        debug_assert!(self.is_valid());

        if !self.spawned[index] {
            return None;
        }

        let instance = &self.instances[index];
        debug_assert!(instance.is_spawned());
        Some(instance)
    }

    #[inline]
    pub fn try_get_at_mut(&mut self, index: usize) -> Option<&mut T> {
        debug_assert!(self.is_valid());

        if !self.spawned[index] {
            return None;
        }

        let instance = &mut self.instances[index];
        debug_assert!(instance.is_spawned());
        Some(instance)
    }
}

// ----------------------------------------------
// SpawnPool Serialization
// ----------------------------------------------

#[derive(Serialize, Deserialize)]
struct SpawnPoolSerializedHeader {
    spawned_count: usize,
    instance_count: usize,
    generation: u32,
}

impl<T> Serialize for SpawnPool<T>
where
    T: GameObject + Clone + Default + Serialize,
{
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        debug_assert!(self.is_valid());
        debug_assert!(self.generation != RESERVED_GENERATION);

        let header = SpawnPoolSerializedHeader {
            spawned_count: self.spawned_count(),
            instance_count: self.instances.len(),
            generation: self.generation,
        };

        let mut serialized_count = 0;

        // NOTE: + 1 for the header.
        let mut seq = serializer.serialize_seq(Some(header.spawned_count + 1))?;

        seq.serialize_element(&header)?;

        for (index, instance) in self.instances.iter().enumerate() {
            // Serialize only *spawned* instances.
            if self.spawned[index] {
                debug_assert!(instance.is_spawned());
                debug_assert!(instance.id().index() == index);
                debug_assert!(instance.id().generation() != RESERVED_GENERATION);

                seq.serialize_element(instance)?;
                serialized_count += 1;
            }
        }

        if header.spawned_count != serialized_count {
            log::error!(
                "Expected to serialize {} spawned instances but found {} instead.",
                header.spawned_count,
                serialized_count
            );
            return Err(serde::ser::Error::custom("unexpected number of GameObject instances found"));
        }

        seq.end()
    }
}

impl<'de, T> Deserialize<'de> for SpawnPool<T>
where
    T: GameObject + Clone + Default + Deserialize<'de>,
{
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct PoolVisitor<T> {
            marker: std::marker::PhantomData<T>,
        }

        impl<'de, T> Visitor<'de> for PoolVisitor<T>
        where
            T: GameObject + Clone + Default + Deserialize<'de>,
        {
            type Value = SpawnPool<T>;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a sequence starting with a header, followed by spawned GameObject instances")
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                // First element: info header
                let header: SpawnPoolSerializedHeader = seq.next_element()?.ok_or_else(|| {
                    log::error!("Failed to deserialize SpawnPoolSerializedHeader!");
                    serde::de::Error::custom("missing SpawnPoolSerializedHeader")
                })?;

                if header.instance_count == 0 {
                    return Err(serde::de::Error::custom("SpawnPoolSerializedHeader::instance_count == 0"));
                }
                if header.generation == RESERVED_GENERATION {
                    return Err(serde::de::Error::custom("SpawnPoolSerializedHeader::generation == RESERVED_GENERATION"));
                }

                // Remaining elements: spawned instances
                let mut pool = SpawnPool::<T>::new(header.instance_count, header.generation);

                let mut deserialized_count = 0;
                loop {
                    let next = match seq.next_element::<T>() {
                        Ok(next) => next,
                        Err(err) => {
                            log::error!("Failed to deserialize SpawnPool instance [{deserialized_count}]: {err}");
                            return Err(err);
                        }
                    };

                    if let Some(instance) = next {
                        let index = instance.id().index();
                        debug_assert!(instance.id().generation() != RESERVED_GENERATION);
                        debug_assert!(instance.id().generation() < header.generation);

                        pool.instances[index] = instance;
                        pool.spawned.set(index, true);

                        deserialized_count += 1;
                    } else {
                        // Finished deserializing the sequence.
                        break;
                    }
                }

                if header.spawned_count != deserialized_count {
                    log::error!(
                        "Expected to deserialize {} spawned instanced but found {} instead.",
                        header.instance_count,
                        deserialized_count
                    );
                    return Err(serde::de::Error::custom("unexpected number of GameObject instances found"));
                }

                pool.peak = pool.spawned_count();

                Ok(pool)
            }
        }

        deserializer.deserialize_seq(PoolVisitor { marker: std::marker::PhantomData })
    }
}

// ----------------------------------------------
// Spawner
// ----------------------------------------------

pub struct Spawner<'game> {
    context: &'game SimContextMut<'game>,
    // Charge the tile's cost when spawning? Default false: only the player's placement paths
    // (TilePlacement::place, place_road_segment and their affordability checks) turn it on, so
    // deferred spawns (SimCmds, settler houses) and presets never charge.
    subtract_tile_cost: bool,
    restore_tile_cost: bool, // Refund the tile's cost when despawning? Default false.
    // Site: a building whose tier takes time starts as a construction site. Default Finished.
    construction_mode: ConstructionMode,
    // The tile variation a building spawns with, if one was picked (a shrine's patron, from the
    // build palette). None: a random one (of those offered in the game's realm for a tile whose
    // variations the player picks).
    variation: Option<usize>,
}

pub enum SpawnerResult<'game> {
    Building(&'game mut Building),
    Unit(&'game mut Unit),
    Prop(&'game mut Prop),
    Tile(&'game mut Tile),
    Err(TilePlacementErr), // Error message and optional obstructing tile, if any.
}

impl SpawnerResult<'_> {
    #[inline]
    pub fn is_err(&self) -> bool {
        matches!(self, Self::Err(_))
    }

    #[inline]
    pub fn is_ok(&self) -> bool {
        !self.is_err()
    }
}

impl<'game> Spawner<'game> {
    #[inline]
    pub fn new(context: &'game SimContextMut) -> Self {
        Self {
            context,
            subtract_tile_cost: false,
            restore_tile_cost: false,
            construction_mode: ConstructionMode::Finished,
            variation: None,
        }
    }

    #[inline]
    pub fn set_variation(&mut self, variation: Option<usize>) {
        self.variation = variation;
    }

    #[inline]
    pub fn set_subtract_tile_cost(&mut self, subtract: bool) {
        self.subtract_tile_cost = subtract;
    }

    #[inline]
    pub fn set_restore_tile_cost(&mut self, restore: bool) {
        self.restore_tile_cost = restore;
    }

    #[inline]
    pub fn set_construction_mode(&mut self, mode: ConstructionMode) {
        self.construction_mode = mode;
    }

    // Spawn a GameObject (Building, Unit, Prop) or place a Tile
    // without any associated game state.
    pub fn try_spawn_tile_with_def(&self, target_cell: Cell, tile_def: &'static TileDef) -> SpawnerResult<'_> {
        debug_assert!(target_cell.is_valid());
        debug_assert!(tile_def.is_valid());

        if tile_def.is(TileKind::Building) {
            // Spawn Building:
            match self.try_spawn_building_with_tile_def(target_cell, tile_def) {
                Ok(building) => SpawnerResult::Building(building),
                Err(err) => SpawnerResult::Err(err),
            }
        } else if tile_def.is(TileKind::Unit) {
            // Spawn Unit:
            match self.try_spawn_unit_with_tile_def(target_cell, tile_def) {
                Ok(unit) => SpawnerResult::Unit(unit),
                Err(err) => SpawnerResult::Err(err),
            }
        } else if tile_def.is(TileKind::Prop) && tile_def.is_harvestable_prop() {
            // Spawn Prop:
            match self.try_spawn_prop_with_tile_def(target_cell, tile_def) {
                Ok(prop) => SpawnerResult::Prop(prop),
                Err(err) => SpawnerResult::Err(err),
            }
        } else {
            // No associated GameObject, place plain tile.
            match self.try_place_tile_with_def(target_cell, tile_def) {
                Ok(tile) => SpawnerResult::Tile(tile),
                Err(err) => SpawnerResult::Err(err),
            }
        }
    }

    // Despawns a GameObject at the given cell and removes the Tile from the map.
    pub fn despawn_tile(&self, tile: &Tile) {
        debug_assert!(tile.is_valid());

        self.restore_tile_cost(tile.tile_def());

        let base_cell = tile.base_cell();
        let has_game_object = tile.game_object_handle().is_valid();

        if tile.is(TileKind::Building | TileKind::Blocker) && has_game_object {
            // Despawn Building:
            self.despawn_building_at_cell(base_cell);
        } else if tile.is(TileKind::Unit) && has_game_object {
            // Despawn Unit:
            self.despawn_unit_at_cell(base_cell);
        } else if tile.is(TileKind::Prop) && has_game_object {
            // Despawn Prop:
            self.despawn_prop_at_cell(base_cell);
        } else {
            // No GameObject, just remove the tile directly.
            if let Err(err) = self.context.try_clear_tile_from_layer(base_cell, tile.layer_kind()) {
                despawn_error("Tile", &err);
            }
        }
    }

    pub fn despawn_tile_at_cell(&self, tile_base_cell: Cell, layer_kind: TileMapLayerKind) {
        debug_assert!(tile_base_cell.is_valid());
        if let Some(tile) = self.context.try_tile_from_layer(tile_base_cell, layer_kind) {
            self.despawn_tile(tile);
        }
    }

    // ----------------------
    // Buildings:
    // ----------------------

    pub fn try_spawn_building_with_tile_def(
        &self,
        building_base_cell: Cell,
        building_tile_def: &'static TileDef,
    ) -> Result<&'game mut Building, TilePlacementErr> {
        self.check_tile_cost(building_tile_def).or_else(|missing| cost_error(building_tile_def, &missing))?;
        // A bird in the way steps aside; a walker stays, and the placement fails.
        unit::make_way_for_tile(self.context, building_base_cell, building_tile_def);

        let result =
            self.context.world_mut().try_spawn_building_with_tile_def(self.context, building_base_cell, building_tile_def);

        if let Ok(building) = result {
            let (paid_gold, withdrawal) = self.subtract_tile_cost(building_tile_def);
            match self.variation.filter(|index| *index < building_tile_def.variations.len()) {
                Some(index) => building.set_variation(self.context, index),
                None => building.set_random_variation(self.context),
            }

            if self.construction_mode == ConstructionMode::Site {
                let secs = construction::construction_secs(building_tile_def);
                if secs > 0.0 {
                    building.start_construction(ConstructionSite::new(secs, paid_gold, withdrawal), self.context);
                }
            }

            return Ok(building);
        }

        result
    }

    pub fn despawn_building(&self, building: &mut Building) {
        if let Err(err) = self.context.world_mut().despawn_building(self.context, building) {
            despawn_error("Building", &err);
        }
    }

    pub fn despawn_building_at_cell(&self, building_base_cell: Cell) {
        if let Err(err) = self.context.world_mut().despawn_building_at_cell(self.context, building_base_cell) {
            despawn_error("Building", &err);
        }
    }

    pub fn despawn_building_with_id(&self, kind_and_id: BuildingKindAndId) {
        if let Some(building) = self.context.find_building_mut(kind_and_id.kind, kind_and_id.id) {
            self.despawn_building(building);
        }
    }

    // ----------------------
    // Units:
    // ----------------------

    pub fn try_spawn_unit_with_tile_def(
        &self,
        unit_origin: Cell,
        unit_tile_def: &'static TileDef,
    ) -> Result<&'game mut Unit, TilePlacementErr> {
        self.check_tile_cost(unit_tile_def).or_else(|missing| cost_error(unit_tile_def, &missing))?;

        let result = self.context.world_mut().try_spawn_unit_with_tile_def(self.context, unit_origin, unit_tile_def);

        if result.is_ok() {
            let _ = self.subtract_tile_cost(unit_tile_def);
        }

        result
    }

    pub fn try_spawn_unit_with_config(
        &self,
        unit_origin: Cell,
        unit_config_key: UnitConfigKey,
    ) -> Result<&'game mut Unit, TilePlacementErr> {
        // NOTE: No affordability check needed here. This is only
        // used by dynamically spawned units, which have no cost.

        self.context.world_mut().try_spawn_unit_with_config(self.context, unit_origin, unit_config_key)
    }

    pub fn despawn_unit(&self, unit: &mut Unit) {
        if let Err(err) = self.context.world_mut().despawn_unit(self.context, unit) {
            despawn_error("Unit", &err);
        }
    }

    pub fn despawn_unit_at_cell(&self, unit_base_cell: Cell) {
        if let Err(err) = self.context.world_mut().despawn_unit_at_cell(self.context, unit_base_cell) {
            despawn_error("Unit", &err);
        }
    }

    pub fn despawn_unit_with_id(&self, id: UnitId) {
        if let Some(unit) = self.context.find_unit_mut(id) {
            self.despawn_unit(unit);
        }
    }

    // ----------------------
    // Props:
    // ----------------------

    pub fn try_spawn_prop_with_tile_def(
        &self,
        prop_base_cell: Cell,
        prop_tile_def: &'static TileDef,
    ) -> Result<&'game mut Prop, TilePlacementErr> {
        self.check_tile_cost(prop_tile_def).or_else(|missing| cost_error(prop_tile_def, &missing))?;
        unit::make_way_for_tile(self.context, prop_base_cell, prop_tile_def);

        let result = self.context.world_mut().try_spawn_prop_with_tile_def(self.context, prop_base_cell, prop_tile_def);

        if result.is_ok() {
            let _ = self.subtract_tile_cost(prop_tile_def);
        }

        result
    }

    pub fn despawn_prop(&self, prop: &mut Prop) {
        if let Err(err) = self.context.world_mut().despawn_prop(self.context, prop) {
            despawn_error("Prop", &err);
        }
    }

    pub fn despawn_prop_at_cell(&self, prop_base_cell: Cell) {
        if let Err(err) = self.context.world_mut().despawn_prop_at_cell(self.context, prop_base_cell) {
            despawn_error("Prop", &err);
        }
    }

    pub fn despawn_prop_with_id(&self, id: PropId) {
        if let Some(prop) = self.context.find_prop_mut(id) {
            self.despawn_prop(prop);
        }
    }

    // ----------------------
    // Internal:
    // ----------------------

    #[inline]
    pub fn can_afford_tile(&self, tile_def: &'static TileDef) -> bool {
        self.check_tile_cost(tile_def).is_ok()
    }

    // Ok if the tile is free, charging is off, or the city can pay; otherwise what it lacks.
    pub fn check_tile_cost(&self, tile_def: &'static TileDef) -> Result<(), MissingCost> {
        if self.subtract_tile_cost && tile_def.has_cost() && !cheats::get().ignore_tile_cost {
            return CityStock::can_afford(self.context.world(), self.context.finance(), tile_def.cost, &tile_def.materials);
        }
        Ok(())
    }

    // Charges the tile's gold, then takes its materials from the storage yards. Returns what
    // it took, for a construction site's refund.
    #[inline]
    fn subtract_tile_cost(&self, tile_def: &'static TileDef) -> (u32, Withdrawal) {
        let mut paid_gold = 0;
        let mut withdrawal = Withdrawal::default();

        if self.subtract_tile_cost && tile_def.has_cost() && !cheats::get().ignore_tile_cost {
            if tile_def.cost != 0 {
                self.context.finance_mut().spend(LedgerCategory::Construction, tile_def.cost);
                paid_gold = tile_def.cost;
            }
            if !tile_def.materials.is_empty() {
                withdrawal = CityStock::withdraw(self.context.world_mut(), &tile_def.materials);
            }
        }

        (paid_gold, withdrawal)
    }

    // Refunds a construction site in full: the gold it was charged and the materials it took,
    // back into the yards they came from; what no yard has room for is logged and lost.
    pub fn refund_construction_site(&self, site: &ConstructionSite, name: &str) {
        if site.paid_gold() != 0 {
            self.context.finance_mut().refund(LedgerCategory::Construction, site.paid_gold());
        }
        if !site.withdrawal().is_empty() {
            for item in &CityStock::refund(self.context.world_mut(), site.withdrawal()) {
                log::warning!(
                    log::channel!("world"),
                    "No storage yard had room for {} {} refunded by cancelling '{name}'; they're lost.",
                    item.count,
                    item.kind
                );
            }
        }
    }

    // Refunds the tile's gold, and its materials into any storage yards with room.
    #[inline]
    fn restore_tile_cost(&self, tile_def: &'static TileDef) {
        if self.restore_tile_cost && tile_def.has_cost() && !cheats::get().ignore_tile_cost {
            if tile_def.cost != 0 {
                self.context.finance_mut().refund(LedgerCategory::Construction, tile_def.cost);
            }
            if !tile_def.materials.is_empty() {
                let lost = CityStock::deposit(self.context.world_mut(), &tile_def.materials);
                for item in &lost {
                    log::warning!(
                        log::channel!("world"),
                        "No storage yard had room for {} {} refunded by '{}'; they're lost.",
                        item.count,
                        item.kind,
                        tile_def.name
                    );
                }
            }
        }
    }

    #[inline]
    fn try_place_tile_with_def(&self, target_cell: Cell, tile_def: &'static TileDef) -> Result<&mut Tile, TilePlacementErr> {
        self.check_tile_cost(tile_def).or_else(|missing| cost_error(tile_def, &missing))?;
        unit::make_way_for_tile(self.context, target_cell, tile_def);

        let prev_tile_def = self.context.try_tile_from_layer(target_cell, tile_def.layer_kind()).map(|tile| tile.tile_def());

        match self.context.try_place_tile(target_cell, tile_def) {
            Ok(tile) => {
                let _ = self.subtract_tile_cost(tile_def);

                if tile.path_kind().is_vacant_lot()
                    && let Some(prev_tile) = prev_tile_def
                {
                    if prev_tile.hash == PresetTiles::Grass.hash() {
                        tile.set_variation_index(0);
                    } else if prev_tile.hash == PresetTiles::Dirt.hash() {
                        tile.set_variation_index(1);
                    }
                } else {
                    // Set a random tile variation:
                    if tile.has_flags(TileFlags::RandomizePlacement) {
                        tile.set_random_variation_index(self.context.rng_mut());
                    }
                }

                Ok(tile)
            }
            err => err,
        }
    }
}

#[cold]
fn cost_error<T>(tile_def: &'static TileDef, missing: &MissingCost) -> Result<T, TilePlacementErr> {
    let cost = tile_cost_text(tile_def);
    if missing.is_only_gold() {
        placement::err!(
            Placement::CannotAffordCost,
            "Cannot afford tile '{}'. Cost: {cost}. Missing: {missing}",
            tile_def.name
        )
    } else {
        placement::err!(
            Placement::CannotAffordMaterials,
            "Cannot afford tile '{}'. Cost: {cost}. Missing: {missing}",
            tile_def.name
        )
    }
}

// "15 gold, 6 Wood, 8 Bricks", or "free".
pub fn tile_cost_text(tile_def: &TileDef) -> String {
    match (tile_def.cost, tile_def.materials.is_empty()) {
        (0, true) => "free".into(),
        (gold, true) => format!("{gold} gold"),
        (0, false) => tile_def.materials.to_string(),
        (gold, false) => format!("{gold} gold, {}", tile_def.materials),
    }
}

#[cold]
fn despawn_error(what: &str, err: &TileClearingErr) {
    if cfg!(debug_assertions) {
        panic!("Despawn {what} Failed: [{}] {}", err.reason, err.message);
    } else {
        log::error!(log::channel!("world"), "Despawn {what} Failed: [{}] {}", err.reason, err.message);
    }
}
