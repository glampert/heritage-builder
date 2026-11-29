use std::cmp::Reverse;

use arrayvec::ArrayVec;
use common::{
    Color,
    callback::{self, Callback},
    hash::{self, StringHash},
    time::{Seconds, UpdateTimer},
};
use engine::{log, ui::UiSystem};
use proc_macros::DrawDebugUi;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use super::{
    Building,
    BuildingBehavior,
    BuildingContext,
    BuildingContextMut,
    BuildingKind,
    BuildingVisitResult,
    config::{BuildingConfig, BuildingConfigs, building_config},
    risks::RiskRates,
};
use crate::{
    cheats,
    debug::game_object_debug::{GameObjectDebugOptions, debug_popup_msg, debug_popup_msg_color, game_object_debug_options},
    farms::FieldPlot,
    save_context::PostLoadContext,
    sim::{
        RandomGenerator,
        SimCmds,
        SimContext,
        SimContextMut,
        calendar::Season,
        resources::{RESOURCE_KIND_COUNT, ResourceKind, ResourceKinds, ShoppingList, StockItem, Workers},
    },
    tile::Tile,
    undo_redo::{GameObjectSavedState, game_object_undo_redo_state},
    unit::{
        Unit,
        UnitTaskHelper,
        config::UnitConfigKey,
        harvester::Harvester,
        patrol::{AmbientPatrolConfig, Patrol, TimedAmbientPatrol},
        runner::Runner,
        task::{
            UnitTaskDeliverToStorage,
            UnitTaskDeliveryCompletionCallback,
            UnitTaskFetchCompletionCallback,
            UnitTaskFetchFromStorage,
            UnitTaskHarvestWood,
        },
    },
    world::{object::GameObject, stats::WorldStats},
};

// ----------------------------------------------
// ProducerConfig
// ----------------------------------------------

#[derive(Clone, DrawDebugUi, Serialize, Deserialize)]
pub struct ProducerConfig {
    pub kind: BuildingKind,

    pub name: String,
    pub tile_def_name: String,

    #[debug_ui(skip)]
    #[serde(skip)] // Not serialized. Computed on post_load.
    pub tile_def_name_hash: StringHash,

    pub min_workers: u32,
    pub max_workers: u32,

    pub production_output_frequency_secs: Seconds,
    pub production_output_amount: u32, // How many units produced per cycle.

    // Producer output: A raw material or a consumer good.
    pub production_output: ResourceKind,
    pub production_capacity: u32,

    // Kinds of raw materials required for production, if any.
    #[serde(default)]
    pub resources_required: ResourceKinds,

    #[serde(default)]
    pub resources_capacity: u32,

    // If this is set, we're a harvester producer (e.g., lumberyard).
    #[serde(default)]
    pub harvested_resource: ResourceKind,

    // Where we can deliver our production to (Granary, StorageYard).
    pub deliver_to_storage_kinds: BuildingKind,

    // Where to find our production input raw materials.
    #[serde(default)]
    pub fetch_from_storage_kinds: BuildingKind,

    #[serde(default)]
    #[debug_ui(nested)]
    pub ambient_patrol: AmbientPatrolConfig,

    // How fast its fire and collapse risks build up, per calendar month (building::risks).
    #[serde(default)]
    #[debug_ui(nested)]
    pub risks: RiskRates,

    // A farmstead's crop (docs/plans/seasons-floods.md, Phase 1): set, the producer runs no
    // production cycle; its workers tend the fields laid around it, sown and reaped by crate::farms.
    #[serde(default)]
    #[debug_ui(skip)]
    pub crop: Option<CropConfig>,
}

// What a farmstead grows and how (docs/plans/seasons-floods.md, §2).
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CropConfig {
    // The field tile its workers tend (the objects tile set's `fields` category).
    pub field_tile: String,
    // The season it's sown in; a field a sluice gate waters is sown in the other one too.
    pub season: Season,
    // Months from sowing to reaping.
    pub grow_months: u32,
    // A field's harvest at fertility 50, fully tended, before faith's scale.
    pub harvest_per_cell: f32,
    // Fields each worker tends.
    pub cells_per_worker: u32,
    // How far from the farmstead's footprint its fields may lie, in cells along the grid.
    pub field_reach: i32,
    // What its runner carries a trip.
    pub runner_load: u32,
}

impl Default for ProducerConfig {
    #[inline]
    fn default() -> Self {
        Self {
            kind: BuildingKind::Farm,
            name: "Livestock Farm".into(),
            tile_def_name: "livestock_farm".into(),
            tile_def_name_hash: hash::fnv1a_from_str("livestock_farm"),
            min_workers: 2,
            max_workers: 4,
            production_output_frequency_secs: 20.0,
            production_output_amount: 1,
            production_output: ResourceKind::Meat,
            production_capacity: 5,
            resources_required: ResourceKinds::none(),
            resources_capacity: 0,
            harvested_resource: ResourceKind::empty(),
            deliver_to_storage_kinds: BuildingKind::Granary,
            fetch_from_storage_kinds: BuildingKind::empty(),
            ambient_patrol: AmbientPatrolConfig {
                unit: Some(UnitConfigKey::Buffalo),
                spawn_frequency_secs: [80.0, 120.0],
                spawn_chance: 10,
                max_distance: 40,
            },
            risks: RiskRates::ZERO,
            crop: None,
        }
    }
}

building_config! {
    ProducerConfig
}

// ----------------------------------------------
// ProducerDebug
// ----------------------------------------------

game_object_debug_options! {
    ProducerDebug,

    freeze_harvesting: bool,

    // Stops goods from being produced and stock from being spent.
    freeze_production: bool,

    // Stop delivering production output from local stock to storage buildings.
    freeze_storage_delivery: bool,

    // Stop fetching raw materials from storage.
    freeze_storage_fetching: bool,
}

// ----------------------------------------------
// ProducerUndoRedoSavedState
// ----------------------------------------------

game_object_undo_redo_state! {
    ProducerUndoRedoSavedState,

    production_input_stock: ProducerInputsLocalStock,
    production_output_stock: ProducerOutputLocalStock,
}

// ----------------------------------------------
// ProducerBuilding
// ----------------------------------------------

#[derive(Clone, Serialize, Deserialize)]
pub struct ProducerBuilding {
    #[serde(skip)]
    config: Option<&'static ProducerConfig>,

    workers: Workers,

    pub(crate) production_update_timer: UpdateTimer,
    pub(crate) production_input_stock: ProducerInputsLocalStock, // Local stock of required raw materials.
    pub(crate) production_output_stock: ProducerOutputLocalStock, // Local production output storage.

    // Runner Unit we may send out to deliver our production or fetch raw materials.
    pub(crate) runner: Runner,

    // Harvester for buildings that spawn one (e.g. lumberyards).
    pub(crate) harvester: Harvester,

    // Optional ambient patrol unit to wander around the vicinity.
    pub(crate) ambient_patrol: TimedAmbientPatrol,

    // A farmstead's fields and their crops, nearest first (crate::farms); empty for other producers.
    pub(crate) fields: Vec<FieldPlot>,

    #[serde(skip)]
    debug: ProducerDebug,
}

// ----------------------------------------------
// BuildingBehavior for ProducerBuilding
// ----------------------------------------------

impl BuildingBehavior for ProducerBuilding {
    // ----------------------
    // World Callbacks:
    // ----------------------

    fn name(&self) -> &'static str {
        &self.config.unwrap().name
    }

    fn configs(&self) -> &dyn BuildingConfig {
        self.config.unwrap()
    }

    fn despawned(&mut self, context: &BuildingContextMut) {
        self.runner.discard_spawn_promise(context.sim_ctx.cmds_mut());
        self.harvester.discard_spawn_promise(context.sim_ctx.cmds_mut());
        self.ambient_patrol.discard_spawn_promise(context.sim_ctx.cmds_mut());
    }

    fn update(&mut self, cmds: &mut SimCmds, context: &BuildingContext) {
        debug_assert!(self.config.is_some());
        let delta_time_secs = context.sim_ctx.delta_time_secs();

        self.runner.update(cmds);
        self.harvester.update(cmds);
        self.ambient_patrol.update(cmds);
        // A walker that fell to a raider never comes back: its slot is free again.
        crate::defence::raids::forget_if_gone(&mut self.runner, context.sim_ctx);
        crate::defence::raids::forget_if_gone(&mut self.harvester, context.sim_ctx);

        // Under-staffed producers run slower: the production cycle advances at a
        // rate proportional to how staffed the building is (the hard min-worker
        // gate below still halts it entirely if it drops under the minimum).
        // A patron's harvest or blight scales it too (faith). A farmstead's cycle only paces its
        // runner: its fields are sown and reaped once a month (crate::farms).
        let is_farmstead = self.is_farmstead();
        let production_delta_secs = if is_farmstead {
            delta_time_secs
        } else {
            delta_time_secs * self.work_efficiency() * context.sim_ctx.faith().production_scale(context.kind)
        };

        // Update producer states:
        if self.production_update_timer.tick(production_delta_secs).should_update() && self.has_min_required_workers() {
            let is_harvester_building = self.is_harvester_building();

            if !self.debug.freeze_harvesting() && is_harvester_building {
                // If we've sent out a harvester unit wait until
                // next update to send out a delivery runner.
                if self.harvesting_update(cmds, context) {
                    return;
                }
            }

            // Harvester buildings are handled by harvesting_update() above, farmsteads by
            // crate::farms.
            if !self.debug.freeze_production() && !is_harvester_building && !is_farmstead {
                self.production_update();
            }

            if !self.debug.freeze_storage_delivery() {
                self.deliver_to_storage(cmds, context);
            }

            if !self.debug.freeze_storage_fetching() {
                self.fetch_from_storage(cmds, context);
            }
        }

        if self.ambient_patrol.spawn_timer.tick(delta_time_secs).should_update() && self.has_min_required_workers() {
            self.spawn_ambient_patrol(cmds, context, false);
        }
    }

    fn visited_by(&mut self, unit: &mut Unit, context: &BuildingContextMut) -> BuildingVisitResult {
        // We can only accept resource deliveries here.
        debug_assert!(unit.is_running_task::<UnitTaskDeliverToStorage>(context.sim_ctx.task_manager()));

        if self.is_runner_fetching_resources(context.sim_ctx) || !self.has_min_required_workers() {
            // If we've already sent out a runner to fetch some resources we'll refuse
            // deliveries, let this runner deliver the resources somewhere else.
            //
            // Additionally, if we don't have enough workers we cannot receive the delivery.
            return BuildingVisitResult::Refused;
        }

        // Try unload cargo:
        if let Some(item) = unit.peek_inventory() {
            debug_assert!(item.count != 0, "{item}");

            let received_count = self.receive_resources(item.kind, item.count);
            if received_count != 0 {
                let removed_count = unit.remove_resources(item.kind, received_count);
                debug_assert!(removed_count == received_count);

                debug_popup_msg!(self.debug, "{} received delivery -> {}", self.name(), unit.name());
                return BuildingVisitResult::Accepted;
            }
        }

        BuildingVisitResult::Refused
    }

    fn pre_save(&mut self, cmds: &mut SimCmds) {
        self.runner.pre_save(cmds);
        self.harvester.pre_save(cmds);
        self.ambient_patrol.pre_save(cmds);
    }

    fn post_save(&mut self) {
        self.runner.post_save();
        self.harvester.post_save();
        self.ambient_patrol.post_save();
    }

    fn post_load(&mut self, context: &mut PostLoadContext, kind: BuildingKind, tile: &Tile) {
        debug_assert!(kind.intersects(BuildingKind::producers()));

        let tile_def = tile.tile_def();
        let config = BuildingConfigs::get().find_producer_config(kind, tile_def.hash, &tile_def.name);

        self.production_update_timer.post_load(config.production_output_frequency_secs);
        self.production_input_stock.refresh_from_config(&config.resources_required, config.resources_capacity);
        self.production_output_stock.refresh_from_config(config.production_output, config.production_capacity);

        self.runner.post_load();
        self.harvester.post_load();
        self.ambient_patrol.post_load(context, config.ambient_patrol.spawn_frequency_secs);

        self.config = Some(config);
    }

    // ----------------------
    // Resources/Stock:
    // ----------------------

    fn has_stock(&self) -> bool {
        true
    }

    fn is_stock_full(&self) -> bool {
        self.production_output_stock.is_full()
    }

    fn stock(&self) -> ArrayVec<StockItem, RESOURCE_KIND_COUNT> {
        let mut items = ArrayVec::new();
        for item in &self.production_input_stock.slots {
            items.push(*item);
        }
        items.push(self.production_output_stock.item);
        items
    }

    fn has_min_required_resources(&self) -> bool {
        if self.production_input_stock.requires_any_resource() {
            return self.production_input_stock.has_required_resources();
        }
        true
    }

    fn is_production_halted(&self) -> bool {
        if self.debug.freeze_production() || self.debug.freeze_harvesting() {
            return true;
        }
        if self.production_output_stock.is_full() {
            return true;
        }
        if self.production_input_stock.requires_any_resource() && !self.production_input_stock.has_required_resources() {
            return true;
        }
        false
    }

    fn available_resources(&self, kind: ResourceKind) -> u32 {
        if self.has_min_required_workers() {
            return self.production_output_stock.available_resources(kind);
        }
        0
    }

    fn receivable_resources(&self, kind: ResourceKind) -> u32 {
        if self.has_min_required_workers() {
            return self.production_input_stock.receivable_resources(kind);
        }
        0
    }

    // Returns number of resources it was able to accommodate, which can be less than `count`.
    fn receive_resources(&mut self, kind: ResourceKind, count: u32) -> u32 {
        if count != 0 && self.has_min_required_workers() {
            let received_count = self.production_input_stock.receive_resources(kind, count);
            self.debug.log_resources_gained(kind, received_count);
            return received_count;
        }
        0
    }

    fn remove_resources(&mut self, kind: ResourceKind, count: u32) -> u32 {
        if count != 0 && self.has_min_required_workers() {
            let removed_count = self.production_output_stock.remove_resources(kind, count);
            self.debug.log_resources_lost(kind, removed_count);
            return removed_count;
        }
        0
    }

    fn tally(&self, stats: &mut WorldStats, _kind: BuildingKind) {
        for item in &self.production_input_stock.slots {
            stats.add_producer_resources(item.kind, item.count);
        }

        let item = &self.production_output_stock.item;
        stats.add_producer_resources(item.kind, item.count);
    }

    // ----------------------
    // Patrol Unit:
    // ----------------------

    fn active_patrol(&mut self) -> Option<&mut Patrol> {
        Some(&mut self.ambient_patrol.patrol)
    }

    fn active_harvester(&mut self) -> Option<&mut Harvester> {
        Some(&mut self.harvester)
    }

    // ----------------------
    // Runner Unit / Workers:
    // ----------------------

    fn active_runner(&mut self) -> Option<&mut Runner> {
        Some(&mut self.runner)
    }

    fn workers(&self) -> Option<&Workers> {
        Some(&self.workers)
    }

    fn workers_mut(&mut self) -> Option<&mut Workers> {
        Some(&mut self.workers)
    }

    fn is_operational(&self) -> bool {
        self.has_min_required_workers() && !self.is_production_halted()
    }

    #[inline]
    fn has_min_required_workers(&self) -> bool {
        if cheats::get().ignore_worker_requirements {
            return true;
        }
        self.workers.as_employer().unwrap().has_min_required()
    }

    // ----------------------
    // Undo/Redo:
    // ----------------------

    fn undo_redo_record(&self) -> Option<Box<dyn GameObjectSavedState>> {
        ProducerUndoRedoSavedState::new_state(ProducerUndoRedoSavedState {
            production_input_stock: self.production_input_stock.clone(),
            production_output_stock: self.production_output_stock.clone(),
        })
    }

    fn undo_redo_apply(&mut self, state: &dyn GameObjectSavedState) {
        let saved_state = ProducerUndoRedoSavedState::downcast(state);

        // NOTE: Only stocks are preserved on undo/redo. Runners/harvesters and workers are reset.
        self.production_input_stock = saved_state.production_input_stock.clone();
        self.production_output_stock = saved_state.production_output_stock.clone();
    }

    // ----------------------
    // Debug:
    // ----------------------

    fn debug_options(&mut self) -> &mut dyn GameObjectDebugOptions {
        &mut self.debug
    }

    fn draw_debug_ui(&mut self, cmds: &mut SimCmds, context: &BuildingContextMut, ui_sys: &UiSystem) {
        // Debug-UI drawing lives in `crate::debug::building`.
        self.draw_debug_ui_dispatch(cmds, context, ui_sys);
    }
}

// ----------------------------------------------
// ProducerBuilding
// ----------------------------------------------

impl ProducerBuilding {
    pub fn new(config: &'static ProducerConfig, rng: &mut RandomGenerator) -> Self {
        Self {
            config: Some(config),
            workers: Workers::employer(config.min_workers, config.max_workers),
            production_update_timer: UpdateTimer::new(config.production_output_frequency_secs),
            production_input_stock: ProducerInputsLocalStock::new(&config.resources_required, config.resources_capacity),
            production_output_stock: ProducerOutputLocalStock::new(config.production_output, config.production_capacity),
            runner: Runner::default(),
            harvester: Harvester::default(),
            ambient_patrol: TimedAmbientPatrol::new(rng, config.ambient_patrol.spawn_frequency_secs),
            fields: Vec::new(),
            debug: ProducerDebug::default(),
        }
    }

    // ----------------------
    // Farmstead:
    // ----------------------

    #[inline]
    pub fn crop(&self) -> Option<&'static CropConfig> {
        self.config.and_then(|config| config.crop.as_ref())
    }

    #[inline]
    pub fn is_farmstead(&self) -> bool {
        self.crop().is_some()
    }

    #[inline]
    pub fn fields(&self) -> &[FieldPlot] {
        &self.fields
    }

    #[inline]
    pub(crate) fn fields_mut(&mut self) -> &mut Vec<FieldPlot> {
        &mut self.fields
    }

    // How many of its fields its workers tend now: the nearest ones, `cells_per_worker` each.
    pub fn tended_field_count(&self) -> usize {
        let Some(crop) = self.crop() else {
            return 0;
        };
        if !self.has_min_required_workers() {
            return 0;
        }
        let workers = if cheats::get().ignore_worker_requirements {
            self.workers.as_employer().unwrap().max_employees()
        } else {
            self.workers.as_employer().unwrap().employee_count()
        };
        ((workers * crop.cells_per_worker) as usize).min(self.fields.len())
    }

    // Puts a harvest into the output stock; returns how much it took (the rest is lost).
    pub(crate) fn store_harvest(&mut self, count: u32) -> u32 {
        let before = self.production_output_stock.item.count;
        self.production_output_stock.store_resources(count);
        let stored = self.production_output_stock.item.count - before;
        self.debug.log_resources_gained(self.production_output_stock.resource_kind(), stored);
        // The City book's grown this month (city::history).
        crate::city::history::record_made(self.production_output_stock.resource_kind(), stored);
        stored
    }

    // Loses the harvest it holds (a flood).
    pub(crate) fn lose_harvest(&mut self) -> u32 {
        let lost = self.production_output_stock.item.count;
        self.production_output_stock.clear();
        lost
    }

    // Fraction [0,1] the building runs at, based on how staffed it is relative to
    // max workers. The cheat forces full efficiency.
    #[inline]
    fn work_efficiency(&self) -> f32 {
        if cheats::get().ignore_worker_requirements {
            return 1.0;
        }
        self.workers.as_employer().unwrap().work_efficiency()
    }

    pub fn register_callbacks() {
        let _: Callback<UnitTaskDeliveryCompletionCallback> = callback::register!(ProducerBuilding::on_resources_delivered);
        let _: Callback<UnitTaskFetchCompletionCallback> = callback::register!(ProducerBuilding::on_resources_fetched);
        let _: Callback<UnitTaskFetchCompletionCallback> = callback::register!(ProducerBuilding::on_resources_harvested);
    }

    pub fn add_production_output_stock(&mut self, kind: ResourceKind, count: u32) -> bool {
        if self.production_output_stock.item.kind == kind && !self.production_output_stock.is_full() {
            self.production_output_stock.store_resources(count);
            return true;
        }

        false
    }

    fn harvesting_update(&mut self, cmds: &mut SimCmds, context: &BuildingContext) -> bool {
        let harvested_resource = self.config.unwrap().harvested_resource;
        if harvested_resource != ResourceKind::Wood {
            panic!("Only wood harvesting supported for now!");
        }

        if self.production_output_stock.is_full() {
            return false; // No room.
        }

        if self.is_waiting_on_harvester() {
            return false; // A harvester is already out fetching resources.
        }

        // Unit spawns at the nearest road link.
        let unit_origin = match context.road_link {
            Some(road_link) => road_link,
            None => return false, // We are not connected to a road. No harvesting possible!
        };

        // Send out a harvester:
        self.harvester.try_harvest_wood(
            cmds,
            context,
            unit_origin,
            callback::create!(ProducerBuilding::on_resources_harvested),
        );
        true
    }

    fn production_update(&mut self) {
        // Production halts if the local stock is full.
        if !self.production_output_stock.is_full() {
            let mut produce_items = true;

            // If we have raw material requirements, first check if they are available in
            // stock.
            if self.production_input_stock.requires_any_resource() {
                if self.production_input_stock.has_required_resources() {
                    // Consume our raw materials (one of each).
                    self.production_input_stock.consume_resources(&mut self.debug);
                } else {
                    // We are missing one or more raw materials, halt production.
                    produce_items = false;
                }
            }

            // Produce items and store locally:
            if produce_items {
                let count = self.config.unwrap().production_output_amount;
                let before = self.production_output_stock.item.count;
                self.production_output_stock.store_resources(count);
                self.debug.log_resources_gained(self.production_output_stock.resource_kind(), count);
                // What the city made this month (city::history).
                let made = self.production_output_stock.item.count - before;
                crate::city::history::record_made(self.production_output_stock.resource_kind(), made);
            }
        }
    }

    fn deliver_to_storage(&mut self, cmds: &mut SimCmds, context: &BuildingContext) {
        if self.production_output_stock.is_empty() {
            return; // Nothing to deliver.
        }

        if self.is_waiting_on_runner() {
            return; // A runner is already out fetching/delivering resources. Try again later.
        }

        // Unit spawns at the nearest road link.
        let unit_origin = match context.road_link {
            Some(road_link) => road_link,
            None => return, // We are not connected to a road. No delivery possible!
        };

        // Send out a runner, with a load at most for a farmstead's harvest.
        let storage_buildings_accepted = self.config.unwrap().deliver_to_storage_kinds;
        let resource_kind_to_deliver = self.production_output_stock.resource_kind();
        let resource_count = match self.crop() {
            Some(crop) => self.production_output_stock.resource_count().min(crop.runner_load.max(1)),
            None => self.production_output_stock.resource_count(),
        };

        self.runner.try_deliver_to_storage(
            cmds,
            context,
            unit_origin,
            storage_buildings_accepted,
            resource_kind_to_deliver,
            resource_count,
            callback::create!(ProducerBuilding::on_resources_delivered),
        );

        // We've handed over our resources to the spawned unit, clear the stock.
        //
        // TODO: If by any reason the unit fails to spawn, the resources handed to the task would be lost.
        // A unit spawn failure would be a bug (e.g., missing TileDef / invalid spawn point), which
        // shouldn't happen during normal gameplay, so maybe not worthwhile fixing this?
        //
        let removed_count = self.remove_resources(resource_kind_to_deliver, resource_count);
        debug_assert_eq!(removed_count, resource_count);
    }

    fn fetch_from_storage(&mut self, cmds: &mut SimCmds, context: &BuildingContext) {
        if !self.production_input_stock.requires_any_resource() {
            return; // We don't require any raw materials.
        }

        if self.production_input_stock.is_full() {
            return; // No room.
        }

        if self.is_waiting_on_runner() {
            return; // A runner is already out fetching/delivering resources.
            // Try again later.
        }

        // Unit spawns at the nearest road link.
        let unit_origin = match context.road_link {
            Some(road_link) => road_link,
            None => return, // We are not connected to a road. No fetching possible!
        };

        // Send out a runner:
        let storage_buildings_accepted = self.config.unwrap().fetch_from_storage_kinds;
        let resources_to_fetch = self.production_input_stock.resource_fetch_list();
        if resources_to_fetch.is_empty() {
            return;
        }

        self.runner.try_fetch_from_storage(
            cmds,
            context,
            unit_origin,
            storage_buildings_accepted,
            resources_to_fetch,
            callback::create!(ProducerBuilding::on_resources_fetched),
        );
    }

    fn on_resources_delivered(context: &SimContextMut, this_building: &mut Building, runner_unit: &mut Unit) {
        let this_producer = this_building.as_producer_mut();

        debug_assert!(runner_unit.inventory_is_empty(), "Runner Unit should have delivered all resourced by now!");
        debug_assert!(this_producer.is_runner_delivering_resources(context), "No Runner was sent out by this building!");
        debug_assert!(this_producer.runner.unit_id() == runner_unit.id());

        this_producer.runner.reset();
        debug_popup_msg_color!(this_producer.debug, Color::cyan(), "Delivery Task complete");
    }

    fn on_resources_fetched(context: &SimContextMut, this_building: &mut Building, runner_unit: &mut Unit) {
        let this_producer = this_building.as_producer_mut();

        debug_assert!(this_producer.is_runner_fetching_resources(context), "No Runner was sent out by this building!");
        debug_assert!(this_producer.runner.unit_id() == runner_unit.id());

        // Try unload cargo. Any surplus stays in the runner's inventory -- the fetch
        // task's recovery path will ship it to a storage that can accept it.
        if let Some(item) = runner_unit.peek_inventory() {
            debug_assert!(item.count != 0, "{item}");
            debug_assert!(item.count <= this_producer.production_input_stock.capacity(), "{item}");

            let received_count = this_producer.receive_resources(item.kind, item.count);
            if received_count != 0 {
                let removed_count = runner_unit.remove_resources(item.kind, received_count);
                debug_assert!(removed_count == received_count);
            }
        }

        this_producer.runner.reset();
        debug_popup_msg_color!(this_producer.debug, Color::cyan(), "Fetch Task complete");
    }

    fn on_resources_harvested(context: &SimContextMut, this_building: &mut Building, harvester_unit: &mut Unit) {
        let this_producer = this_building.as_producer_mut();

        debug_assert!(this_producer.is_harvester_fetching_resources(context), "No Harvester was sent out by this building!");
        debug_assert!(this_producer.harvester.unit_id() == harvester_unit.id(), "Harvester unit ID mismatch!");

        // Try unload harvest:
        if let Some(item) = harvester_unit.peek_inventory() {
            debug_assert!(item.count != 0, "{item}");
            debug_assert!(item.kind == ResourceKind::Wood, "Expected wood, got {} instead", item.kind);
            let before = this_producer.production_output_stock.item.count;
            this_producer.production_output_stock.store_resources(item.count);
            let made = this_producer.production_output_stock.item.count - before;
            crate::city::history::record_made(item.kind, made);
            harvester_unit.clear_inventory();
        } else {
            log::error!(
                log::channel!("producer"),
                "Harvester Unit '{}' inventory shouldn't be empty!",
                harvester_unit.name()
            );
        }

        this_producer.harvester.reset();
        debug_popup_msg_color!(this_producer.debug, Color::cyan(), "Harvest Task complete");
    }

    #[inline]
    fn is_harvester_building(&self) -> bool {
        !self.config.unwrap().harvested_resource.is_empty()
    }

    #[inline]
    pub(crate) fn is_waiting_on_harvester(&self) -> bool {
        self.harvester.is_spawned_or_pending_spawn()
    }

    #[inline]
    pub(crate) fn is_waiting_on_runner(&self) -> bool {
        self.runner.is_spawned_or_pending_spawn()
    }

    #[inline]
    pub(crate) fn is_runner_delivering_resources(&self, context: &SimContext) -> bool {
        self.runner.is_running_task::<UnitTaskDeliverToStorage>(context)
    }

    #[inline]
    pub(crate) fn is_runner_fetching_resources(&self, context: &SimContext) -> bool {
        self.runner.is_running_task::<UnitTaskFetchFromStorage>(context)
    }

    #[inline]
    pub(crate) fn is_harvester_fetching_resources(&self, context: &SimContext) -> bool {
        self.harvester.is_running_task::<UnitTaskHarvestWood>(context)
    }

    // ----------------------
    // Ambient Patrol Unit:
    // ----------------------

    pub(crate) fn spawn_ambient_patrol(&mut self, cmds: &mut SimCmds, context: &BuildingContext, force_spawn: bool) {
        let tile_def = context.find_tile().tile_def();

        let config = BuildingConfigs::get().find_producer_config(context.kind, tile_def.hash, &tile_def.name);

        if let Some(unit_config) = config.ambient_patrol.unit {
            let spawn_chance = config.ambient_patrol.spawn_chance;
            let max_patrol_distance = config.ambient_patrol.max_distance;
            let idle_countdown_secs = context.sim_ctx.random_range(15.0..30.0);

            self.ambient_patrol.try_spawn_unit(
                cmds,
                context,
                unit_config,
                spawn_chance,
                max_patrol_distance,
                idle_countdown_secs,
                force_spawn,
            );
        }
    }
}

// ----------------------------------------------
// ProducerOutputLocalStock
// ----------------------------------------------

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct ProducerOutputLocalStock {
    pub(crate) item: StockItem,
    capacity: u32,
}

impl ProducerOutputLocalStock {
    fn new(output_kind: ResourceKind, capacity: u32) -> Self {
        debug_assert!(output_kind.is_single_resource()); // One flag (kind) only.
        Self { item: StockItem { kind: output_kind, count: 0 }, capacity }
    }

    // After a load: the config's capacity, and its output once the saved output is gone.
    fn refresh_from_config(&mut self, output_kind: ResourceKind, capacity: u32) {
        if self.item.count == 0 {
            self.item.kind = output_kind;
        }
        self.capacity = capacity;
        self.item.count = self.item.count.min(capacity);
    }

    pub(crate) fn fill(&mut self) {
        self.item.count = self.capacity;
    }

    pub(crate) fn clear(&mut self) {
        self.item.count = 0;
    }

    #[inline]
    pub(crate) fn is_full(&self) -> bool {
        self.item.count >= self.capacity
    }

    #[inline]
    pub(crate) fn capacity(&self) -> u32 {
        self.capacity
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.item.count == 0
    }

    #[inline]
    fn resource_kind(&self) -> ResourceKind {
        self.item.kind
    }

    #[inline]
    fn resource_count(&self) -> u32 {
        self.item.count
    }

    #[inline]
    fn available_resources(&self, kind: ResourceKind) -> u32 {
        debug_assert!(kind.is_single_resource());
        if self.item.kind == kind { self.item.count } else { 0 }
    }

    #[inline]
    fn remove_resources(&mut self, kind: ResourceKind, count: u32) -> u32 {
        debug_assert!(kind.is_single_resource());
        if self.item.kind == kind {
            let prev_count = self.item.count;
            let new_count = prev_count.saturating_sub(count);
            self.item.count = new_count;
            prev_count - new_count
        } else {
            0
        }
    }

    #[inline]
    fn store_resources(&mut self, count: u32) {
        self.item.count = (self.item.count + count).min(self.capacity);
    }
}

// ----------------------------------------------
// ProducerInputsLocalStock
// ----------------------------------------------

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct ProducerInputsLocalStock {
    pub(crate) slots: SmallVec<[StockItem; 1]>,
    capacity: u32, // Capacity for each resource kind.
}

impl ProducerInputsLocalStock {
    fn new(resources_required: &ResourceKinds, capacity: u32) -> Self {
        let mut slots = SmallVec::new();
        resources_required.for_each(|kind| {
            slots.push(StockItem { kind, count: 0 });
            true
        });
        Self { slots, capacity }
    }

    // After a load: the inputs and capacity the config asks for now, keeping the count of
    // each input it still asks for (clamped to the capacity).
    fn refresh_from_config(&mut self, resources_required: &ResourceKinds, capacity: u32) {
        let mut refreshed = Self::new(resources_required, capacity);
        for slot in &mut refreshed.slots {
            if let Some(saved) = self.slots.iter().find(|saved| saved.kind == slot.kind) {
                slot.count = saved.count.min(capacity);
            }
        }
        *self = refreshed;
    }

    pub(crate) fn fill(&mut self) {
        for slot in &mut self.slots {
            slot.count = self.capacity;
        }
    }

    pub(crate) fn clear(&mut self) {
        for slot in &mut self.slots {
            slot.count = 0;
        }
    }

    #[inline]
    fn is_full(&self) -> bool {
        for slot in &self.slots {
            if slot.count < self.capacity {
                return false;
            }
        }
        true
    }

    #[inline]
    fn is_empty(&self) -> bool {
        for slot in &self.slots {
            if slot.count != 0 {
                return false;
            }
        }
        true
    }

    #[inline]
    pub(crate) fn capacity(&self) -> u32 {
        self.capacity
    }

    #[inline]
    fn resource_fetch_list(&self) -> ShoppingList {
        let mut list = ShoppingList::default();

        for slot in &self.slots {
            list.push(StockItem { kind: slot.kind, count: self.capacity - slot.count });
        }

        // Items with the highest capacity first.
        list.sort_by_key(|item: &StockItem| Reverse(item.count));
        list
    }

    #[inline]
    pub(crate) fn requires_any_resource(&self) -> bool {
        !self.slots.is_empty()
    }

    #[inline]
    pub(crate) fn has_required_resources(&self) -> bool {
        for slot in &self.slots {
            if slot.count == 0 {
                return false;
            }
        }
        true
    }

    #[inline]
    fn consume_resources(&mut self, debug: &mut ProducerDebug) {
        for slot in &mut self.slots {
            debug_assert!(slot.count != 0);
            slot.count -= 1;
            debug.log_resources_lost(slot.kind, 1);
        }
    }

    #[inline]
    fn receivable_resources(&self, kind: ResourceKind) -> u32 {
        debug_assert!(kind.is_single_resource());
        for slot in &self.slots {
            if slot.kind == kind {
                return self.capacity - slot.count;
            }
        }
        0
    }

    #[inline]
    fn receive_resources(&mut self, kind: ResourceKind, count: u32) -> u32 {
        debug_assert!(kind.is_single_resource());
        for slot in &mut self.slots {
            if slot.kind == kind {
                let prev_count = slot.count;
                let new_count = (prev_count + count).min(self.capacity);
                slot.count = new_count;
                return new_count - prev_count;
            }
        }
        0
    }
}
