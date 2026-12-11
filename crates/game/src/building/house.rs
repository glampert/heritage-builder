use arrayvec::ArrayVec;
use common::{
    Color,
    hash::{self, StringHash},
    time::{Seconds, UpdateTimer},
};
use engine::{log, ui::UiSystem};
use num_enum::{IntoPrimitive, TryFromPrimitive};
use proc_macros::DrawDebugUi;
use rand::Rng;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumCount, EnumIter};

use super::{
    Building,
    BuildingBehavior,
    BuildingContext,
    BuildingContextMut,
    BuildingKind,
    BuildingKindAndId,
    BuildingStock,
    BuildingVisitResult,
    config::{BuildingConfig, BuildingConfigs, building_config},
    house_upgrade,
    risks::RiskRates,
};
use crate::{
    debug::game_object_debug::{GameObjectDebugOptions, debug_popup_msg, debug_popup_msg_color, game_object_debug_options},
    save_context::PostLoadContext,
    sim::{
        RandomGenerator,
        SimCmdQueue,
        SimCmds,
        commands::ImmediateModeSimCmds,
        finance::BASE_TAX_PERCENT,
        resources::{
            Population,
            RESOURCE_KIND_COUNT,
            ResourceKind,
            ResourceKinds,
            ServiceKind,
            ServiceKinds,
            StockItem,
            Workers,
            per_kind_map,
        },
    },
    system::settlers::Settler,
    tile::{Tile, TileFlags, TileKind, sets::TileDef},
    undo_redo::{GameObjectSavedState, game_object_undo_redo_state},
    unit::{
        Unit,
        UnitTaskHelper,
        config::UnitConfigKey,
        patrol::{AmbientPatrolConfig, Patrol, TimedAmbientPatrol},
    },
    world::stats::WorldStats,
};

// ----------------------------------------------
// HouseConfig
// ----------------------------------------------

#[derive(Clone, DrawDebugUi, Serialize, Deserialize)]
#[serde(default)] // Default all fields.
pub struct HouseConfig {
    #[serde(skip)] // BuildingKind::House implied.
    pub kind: BuildingKind,

    pub name: String,
    pub tile_def_name: String,

    #[debug_ui(skip)]
    #[serde(skip)] // Not serialized. Computed on post_load.
    pub tile_def_name_hash: StringHash,

    // General configuration parameters for all house buildings & levels.
    pub population_update_frequency_secs: Seconds,
    pub stock_update_frequency_secs: Seconds,
    pub upgrade_update_frequency_secs: Seconds,
    pub generate_tax_frequency_secs: Seconds,

    // Max units of each resource a house will buy per market vendor visit.
    pub shop_batch_size: u32,

    // A house buys a consumer good (pottery, wine) up to what its residents use of it in this many
    // months, at least `min_stock_units` (and at most its level's `stock_capacity`), so the markets
    // don't empty the stores into the houses' cupboards and the pottery can gather for a festival
    // or a request (M13, docs/plans/missions-1-5.md, Phase 6).
    pub stock_months: f32,
    pub min_stock_units: u32,
    // Food's, the same way; 0 for none, the default: food fills the cupboard. Capping it (3, 6, 12
    // or 24 months) slowed or lost one mission scenario or another, I-2 needing the houses to share
    // the rice and I-4 and I-5 the cupboards' slack.
    pub food_stock_months: f32,

    // How long (secs) a Level 0 house tolerates lacking access to food and water
    // before its residents start leaving the city.
    pub deprivation_grace_secs: Seconds,

    // Number of residents that leave the city each time the deprivation grace window elapses.
    pub eviction_batch_size: u32,

    // Upgrades are renovations: once a house has met the next level's needs for
    // `renovation_delay_secs` in a row, it renovates for `renovation_secs`, then upgrades if it
    // still meets them. A house that stops meeting its own level's needs downgrades only after
    // `downgrade_grace_secs` in a row, so a need that comes and goes doesn't flip its level.
    pub renovation_delay_secs: Seconds,
    pub renovation_secs: Seconds,
    pub downgrade_grace_secs: Seconds,

    // Base consumption rate per resident, in units per calendar month (SimConfigs::seconds_per_month),
    // keyed by ResourceKind. Kinds not listed here default to DEFAULT_CONSUMPTION_RATE.
    #[debug_ui(skip)]
    pub consumption_rates: Vec<(ResourceKind, f32)>,

    // Runtime lookup built from `consumption_rates` in BuildingConfigs::post_load.
    // Indexed by ResourceKind::index(); unset kinds default to DEFAULT_CONSUMPTION_RATE.
    #[debug_ui(skip)]
    #[serde(skip)]
    pub consumption_rate_table: [f32; RESOURCE_KIND_COUNT],

    #[debug_ui(nested)]
    pub ambient_patrol: AmbientPatrolConfig,
}

// The rate of a good `consumption_rates` doesn't list: units per resident per calendar month.
pub const DEFAULT_CONSUMPTION_RATE: f32 = 0.1;

impl Default for HouseConfig {
    #[inline]
    fn default() -> Self {
        Self {
            kind: BuildingKind::House,
            name: "House".into(),
            tile_def_name: "house".into(),
            tile_def_name_hash: hash::fnv1a_from_str("house"),
            population_update_frequency_secs: 60.0,
            stock_update_frequency_secs: 60.0,
            upgrade_update_frequency_secs: 10.0,
            generate_tax_frequency_secs: 60.0,
            shop_batch_size: 4,
            stock_months: 3.0,
            min_stock_units: 2,
            food_stock_months: 0.0,
            deprivation_grace_secs: 200.0,
            eviction_batch_size: 2,
            renovation_delay_secs: 30.0,
            renovation_secs: 10.0,
            downgrade_grace_secs: 40.0,
            consumption_rates: vec![
                (ResourceKind::Rice, 0.1),
                (ResourceKind::Meat, 0.05),
                (ResourceKind::Fish, 0.05),
                (ResourceKind::Wine, 0.025),
                (ResourceKind::Pottery, 0.02),
            ],
            consumption_rate_table: [DEFAULT_CONSUMPTION_RATE; RESOURCE_KIND_COUNT],
            ambient_patrol: AmbientPatrolConfig {
                unit: Some(UnitConfigKey::Dog),
                spawn_frequency_secs: [80.0, 120.0],
                spawn_chance: 10,
                max_distance: 40,
            },
        }
    }
}

building_config! {
    HouseConfig, no_risks
}

// ----------------------------------------------
// HouseLevelConfig
// ----------------------------------------------

#[derive(Clone, DrawDebugUi, Serialize, Deserialize)]
pub struct HouseLevelConfig {
    #[serde(skip)] // BuildingKind::House implied.
    pub kind: BuildingKind,
    pub level: HouseLevel,

    pub name: String,
    pub tile_def_name: String,

    #[debug_ui(skip)]
    #[serde(skip)] // Not serialized. Computed on post_load.
    pub tile_def_name_hash: StringHash,

    pub max_population: u32,

    // Base tax generated per employed resident.
    pub base_tax_generated: u32,

    // Bonus tax percentage added if the house has full employment; [0,100].
    #[serde(default)]
    pub tax_bonus: u32,

    // What percentage of the house population is available as workers; [0,100].
    pub worker_percentage: u32,

    // Percentage of chance that the house population will increase on population updates; [0,100].
    pub population_increase_chance: u32,

    // Types of services provided by these kinds of buildings for the house level to be obtained
    // and maintained.
    #[serde(default)]
    pub services_required: ServiceKinds,

    // Kinds of resources required for the house level to be obtained and maintained.
    #[serde(default)]
    pub resources_required: ResourceKinds,

    #[serde(default)]
    pub stock_capacity: u32,

    // How fast its fire and collapse risks build up, per calendar month (building::risks).
    #[serde(default)]
    #[debug_ui(nested)]
    pub risks: RiskRates,
}

impl Default for HouseLevelConfig {
    #[inline]
    fn default() -> Self {
        Self {
            kind: BuildingKind::House,
            level: HouseLevel::Level0,
            name: "House Level 0".into(),
            tile_def_name: "house0".into(),
            tile_def_name_hash: hash::fnv1a_from_str("house0"),
            max_population: 2,
            base_tax_generated: 0,
            tax_bonus: 0,
            worker_percentage: 100,
            population_increase_chance: 80,
            services_required: ServiceKinds::none(),
            resources_required: ResourceKinds::none(),
            stock_capacity: 5,
            risks: RiskRates::ZERO,
        }
    }
}

building_config! {
    HouseLevelConfig
}

// ----------------------------------------------
// HouseDebug
// ----------------------------------------------

game_object_debug_options! {
    HouseDebug,

    // Stops population increase when requirements are met.
    freeze_population_update: bool,

    // Stops any resources from being consumed.
    // Also stops refreshing resources stock from a market.
    freeze_stock_update: bool,

    // Stops any upgrade/downgrade when true.
    freeze_upgrade_update: bool,

    // Stops tax income from being generated.
    freeze_tax_generation: bool,

    // Stops the deprivation timer from evicting settlers when basic needs go unmet.
    freeze_deprivation: bool,
}

// ----------------------------------------------
// HouseUndoRedoSavedState
// ----------------------------------------------

game_object_undo_redo_state! {
    HouseUndoRedoSavedState,

    tax_available: u32,
    stock: BuildingStock,
}

// ----------------------------------------------
// HouseBuilding
// ----------------------------------------------

#[derive(Clone, Serialize, Deserialize)]
pub struct HouseBuilding {
    workers: Workers, // Workers this household provides (employed + unemployed).

    pub(crate) population_update_timer: UpdateTimer,
    population: Population,

    pub(crate) stock_update_timer: UpdateTimer,
    pub(crate) stock: BuildingStock,

    // Fractional resource consumption carried between stock updates, per ResourceKind.
    // Whole units are removed from stock once an entry reaches >= 1.0. Saved by name.
    #[serde(with = "per_kind_map")]
    consumption_accumulator: [f32; RESOURCE_KIND_COUNT],

    pub(crate) upgrade_update_timer: UpdateTimer,
    upgrade_state: HouseUpgradeState,

    // Continuous time (secs) a Level 0 house has lacked access to food and water.
    // Resets to zero once access is restored; once it exceeds the configured grace
    // it drives progressive emigration and blocks organic population growth.
    #[serde(default)]
    deprivation_timer_secs: Seconds,

    pub(crate) generate_tax_timer: UpdateTimer,
    tax_available: u32,

    // House may spawn an ambient patrol unit every once in a while to wander around the neighborhood.
    pub(crate) ambient_patrol: TimedAmbientPatrol,

    #[serde(skip)]
    debug: HouseDebug,
}

// ----------------------------------------------
// BuildingBehavior for HouseBuilding
// ----------------------------------------------

impl BuildingBehavior for HouseBuilding {
    // ----------------------
    // World Callbacks:
    // ----------------------

    fn name(&self) -> &'static str {
        &self.current_level_config().name
    }

    fn configs(&self) -> &dyn BuildingConfig {
        self.current_level_config()
    }

    fn despawned(&mut self, context: &BuildingContextMut) {
        self.ambient_patrol.discard_spawn_promise(context.sim_ctx.cmds_mut());
    }

    fn update(&mut self, cmds: &mut SimCmds, context: &BuildingContext) {
        let delta_time_secs = context.sim_ctx.delta_time_secs();

        self.ambient_patrol.update(cmds);

        // Update house states:
        if self.stock_update_timer.tick(delta_time_secs).should_update() && !self.debug.freeze_stock_update() {
            self.stock_update();
        }

        if self.upgrade_update_timer.tick(delta_time_secs).should_update() && !self.debug.freeze_upgrade_update() {
            self.upgrade_update(cmds, context);
        }

        if self.population_update_timer.tick(delta_time_secs).should_update() && !self.debug.freeze_population_update() {
            self.population_update(cmds, context);
        }

        if self.generate_tax_timer.tick(delta_time_secs).should_update() && !self.debug.freeze_tax_generation() {
            self.generate_tax(context.sim_ctx.finance().tax_percent());
        }

        if self.ambient_patrol.spawn_timer.tick(delta_time_secs).should_update() {
            self.spawn_ambient_patrol(cmds, context, false);
        }
    }

    fn visited_by(&mut self, unit: &mut Unit, context: &BuildingContextMut) -> BuildingVisitResult {
        if unit.is_settler() {
            self.visited_by_settler(unit, context)
        } else if unit.is_market_vendor(context.sim_ctx) {
            self.visited_by_market_vendor(unit, context)
        } else if unit.is_tax_collector(context.sim_ctx) {
            self.visited_by_tax_collector(unit, context)
        } else {
            BuildingVisitResult::Refused
        }
    }

    fn pre_save(&mut self, cmds: &mut SimCmds) {
        self.ambient_patrol.pre_save(cmds);
    }

    fn post_save(&mut self) {
        self.ambient_patrol.post_save();
    }

    fn post_load(&mut self, context: &mut PostLoadContext, kind: BuildingKind, _tile: &Tile) {
        debug_assert!(kind == BuildingKind::House);
        let config = BuildingConfigs::get().house_config();

        self.population_update_timer.post_load(config.population_update_frequency_secs);
        self.stock_update_timer.post_load(config.stock_update_frequency_secs);
        self.upgrade_update_timer.post_load(config.upgrade_update_frequency_secs);
        self.upgrade_state.post_load();
        self.generate_tax_timer.post_load(config.generate_tax_frequency_secs);
        self.stock.refresh_from_config(Self::accepted_kinds(), self.current_level_config().stock_capacity);
        self.ambient_patrol.post_load(context, config.ambient_patrol.spawn_frequency_secs);
    }

    // ----------------------
    // Resources/Stock:
    // ----------------------

    fn has_stock(&self) -> bool {
        true
    }

    fn is_stock_full(&self) -> bool {
        self.stock.is_full()
    }

    fn stock(&self) -> ArrayVec<StockItem, RESOURCE_KIND_COUNT> {
        let mut items = ArrayVec::new();
        self.stock.for_each(|_, item| {
            items.push(*item);
        });
        items
    }

    fn available_resources(&self, kind: ResourceKind) -> u32 {
        self.stock.available_resources(kind)
    }

    fn receivable_resources(&self, kind: ResourceKind) -> u32 {
        self.stock.receivable_resources(kind)
    }

    fn receive_resources(&mut self, kind: ResourceKind, count: u32) -> u32 {
        let received_count = self.stock.receive_resources(kind, count);
        self.debug.log_resources_gained(kind, received_count);
        received_count
    }

    fn remove_resources(&mut self, kind: ResourceKind, count: u32) -> u32 {
        let removed_count = self.stock.remove_resources(kind, count);
        self.debug.log_resources_lost(kind, removed_count);
        removed_count
    }

    fn tally(&self, stats: &mut WorldStats, _kind: BuildingKind) {
        stats.update_housing_stats(self.level());

        self.stock.for_each(|_, item| {
            stats.add_house_resources(item.kind, item.count);
        });

        // The world stats have no finance to read the tax level from: they count the base tax.
        stats.treasury.tax_generated += self.tax_generated(BASE_TAX_PERCENT);
        stats.treasury.tax_available += self.tax_available();
    }

    // ----------------------
    // Patrol Unit:
    // ----------------------

    fn active_patrol(&mut self) -> Option<&mut Patrol> {
        Some(&mut self.ambient_patrol.patrol)
    }

    // ----------------------
    // Population/Workers:
    // ----------------------

    fn population(&self) -> Option<Population> {
        Some(self.population)
    }

    fn add_population(&mut self, cmds: &mut SimCmds, context: &BuildingContext, count: u32) -> u32 {
        if count != 0 && !self.population.is_max() {
            let amount_added = self.population.add(count);
            debug_popup_msg_color!(self.debug, Color::green(), "+{amount_added} Population");
            cmds.defer_building_update(context.kind_and_id(), |sim_ctx, building| {
                let context = building.new_context_mut(sim_ctx);
                building.as_house_mut().adjust_workers_available(&context);
            });
            return amount_added;
        }
        0
    }

    fn remove_population(&mut self, cmds: &mut SimCmds, context: &BuildingContext, count: u32) -> u32 {
        if count != 0 && self.population.count() != 0 {
            let amount_removed = self.population.remove(count);
            self.evict_population(cmds, context, amount_removed, false);
            cmds.defer_building_update(context.kind_and_id(), |sim_ctx, building| {
                let context = building.new_context_mut(sim_ctx);
                building.as_house_mut().adjust_workers_available(&context);
            });
            return amount_removed;
        }
        0
    }

    // ----------------------
    // Workers:
    // ----------------------

    fn workers(&self) -> Option<&Workers> {
        Some(&self.workers)
    }

    fn workers_mut(&mut self) -> Option<&mut Workers> {
        Some(&mut self.workers)
    }

    // ----------------------
    // Undo/Redo:
    // ----------------------

    fn undo_redo_record(&self) -> Option<Box<dyn GameObjectSavedState>> {
        HouseUndoRedoSavedState::new_state(HouseUndoRedoSavedState {
            tax_available: self.tax_available,
            stock: self.stock.clone(),
        })
    }

    fn undo_redo_apply(&mut self, state: &dyn GameObjectSavedState) {
        let saved_state = HouseUndoRedoSavedState::downcast(state);

        // NOTE: We don't preserve household population and workers on undo/redo.
        // When a house is destroyed, it will evict a settler that carries the house
        // population, so we can't retain it since the settler might have settled
        // elsewhere. Only the house resources and tax will be preserved.
        self.tax_available = saved_state.tax_available;
        self.stock = saved_state.stock.clone();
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
// HouseBuilding
// ----------------------------------------------

impl HouseBuilding {
    // Read-only accessors used by the debug UI (see `crate::debug::building`).
    #[inline]
    pub(crate) fn upgrade_state(&self) -> &HouseUpgradeState {
        &self.upgrade_state
    }

    #[inline]
    pub(crate) fn deprivation_timer_secs(&self) -> Seconds {
        self.deprivation_timer_secs
    }

    #[inline]
    pub(crate) fn consumption_accumulator(&self) -> &[f32; RESOURCE_KIND_COUNT] {
        &self.consumption_accumulator
    }

    pub fn new(
        level: HouseLevel,
        house_config: &'static HouseConfig,
        configs: &'static BuildingConfigs,
        rng: &mut RandomGenerator,
    ) -> Self {
        let upgrade_state = HouseUpgradeState::new(level, configs);

        let stock = BuildingStock::with_accepted_kinds_and_capacity(
            Self::accepted_kinds(),
            upgrade_state.curr_level_config.unwrap().stock_capacity,
        );

        Self {
            workers: Workers::household_worker_pool(0, 0),
            population_update_timer: UpdateTimer::new(house_config.population_update_frequency_secs),
            population: Population::new(0, upgrade_state.curr_level_config.unwrap().max_population),
            stock_update_timer: UpdateTimer::new(house_config.stock_update_frequency_secs),
            stock,
            consumption_accumulator: [0.0; RESOURCE_KIND_COUNT],
            upgrade_update_timer: UpdateTimer::new(house_config.upgrade_update_frequency_secs),
            upgrade_state,
            deprivation_timer_secs: 0.0,
            generate_tax_timer: UpdateTimer::new(house_config.generate_tax_frequency_secs),
            tax_available: 0,
            ambient_patrol: TimedAmbientPatrol::new(rng, house_config.ambient_patrol.spawn_frequency_secs),
            debug: HouseDebug::default(),
        }
    }

    pub fn register_callbacks() {}

    // Houses stock every food and consumer good; their level decides which ones they need.
    #[inline]
    fn accepted_kinds() -> ResourceKind {
        ResourceKind::foods() | ResourceKind::consumer_goods()
    }

    #[inline]
    fn current_level_config(&self) -> &'static HouseLevelConfig {
        self.upgrade_state.curr_level_config.unwrap()
    }

    #[inline]
    fn next_level_config(&self) -> &'static HouseLevelConfig {
        self.upgrade_state.next_level_config.unwrap()
    }

    // ----------------------
    // Stock Update:
    // ----------------------

    fn stock_update(&mut self) {
        // Each required resource is consumed at its own rate, expressed in units
        // per calendar month and scaled by the current household occupancy (per resident).
        // Fractional amounts are carried in `consumption_accumulator` so whole
        // units are only removed once a full unit's worth has been consumed.
        let resources_required = &self.upgrade_state.curr_level_config.unwrap().resources_required;

        let house_config = BuildingConfigs::get().house_config();
        let seconds_per_month = crate::config::GameConfigs::get().sim.seconds_per_month;

        // Fraction of a month elapsed since the last stock update.
        let month_frac =
            if seconds_per_month > 0.0 { house_config.stock_update_frequency_secs / seconds_per_month } else { 0.0 };
        let population = self.population.count() as f32;

        // `iter()` yields combined OR-group flags (e.g. `Meat | Fish`), so we
        // consume a single member per group: whichever one is currently stocked.
        for group in resources_required.iter() {
            let member = match group.iter().find(|&kind| self.stock.available_resources(kind) != 0) {
                Some(kind) => kind,
                None => continue, // Nothing of this group in stock; nothing to consume.
            };

            let index = member.index();
            let rate = house_config.consumption_rate_table[index]; // units/month per resident.

            self.consumption_accumulator[index] += rate * population * month_frac;

            let whole_units = self.consumption_accumulator[index].floor();
            if whole_units >= 1.0 {
                let removed = self.remove_resources(member, whole_units as u32);
                self.consumption_accumulator[index] -= removed as f32;
                // The City book's eaten this month (city::history).
                crate::city::history::record_used(member, removed);
            }

            // Cap carried-over debt at ten months' worth (the 600-second "day" it was set at
            // before rates were per month), so a long shortage can't drain a freshly restocked
            // house all at once.
            let max_owed = rate * population * 10.0;
            if self.consumption_accumulator[index] > max_owed {
                self.consumption_accumulator[index] = max_owed;
            }
        }
    }

    fn visited_by_market_vendor(&mut self, unit: &mut Unit, context: &BuildingContextMut) -> BuildingVisitResult {
        if self.debug.freeze_stock_update() {
            return BuildingVisitResult::Refused;
        }

        if let Some(market) = unit.patrol_task_origin_building(context.sim_ctx) {
            self.shop_from_market(market, context);
            debug_popup_msg_color!(self.debug, Color::green(), "Visited by market vendor");
            return BuildingVisitResult::Accepted;
        }

        BuildingVisitResult::Refused
    }

    fn shop_from_market(&mut self, market: &mut Building, context: &BuildingContext) {
        debug_assert!(market.is(BuildingKind::Market));

        // Shop for resources needed for this level.
        let current_level_shopping_list = &self.upgrade_state.curr_level_config.unwrap().resources_required;
        self.shop_items(market, current_level_shopping_list);

        // And if we have space to upgrade, shop for resources needed for the next level, so we
        // can advance: whatever the market has of them, a visit at a time. A market's runner
        // brings one good a trip, so one that holds all of a level's goods at once is rare
        // (docs/plans/missions-1-5.md, Phase 3); what a house buys early waits in its stock.
        if self.is_upgrade_available(context) {
            let mut next_level_shopping_list = ResourceKinds::none();

            // We've already shopped for resources in the current level list,
            // so take only the ones that are exclusive to the next level.
            for &resource in self.next_level_config().resources_required.iter() {
                if !self.stock.has_any_of(resource) {
                    next_level_shopping_list.add(resource);
                }
            }

            self.shop_items(market, &next_level_shopping_list);
        }
    }

    fn shop_items(&mut self, market: &mut Building, shopping_list: &ResourceKinds) {
        // Buy up to our remaining capacity (capped per visit). For OR-groups we
        // stock only a single member so we don't over-stock the whole group:
        // prefer topping up a member we already hold, otherwise pick the first
        // one the market can supply.
        let shop_batch_size = BuildingConfigs::get().house_config().shop_batch_size;

        for wanted_resources in shopping_list.iter() {
            let mut target = None;

            // Prefer a member already in stock so we keep building one buffer.
            for single_resource in wanted_resources.iter() {
                if self.available_resources(single_resource) != 0 {
                    target = Some(single_resource);
                    break;
                }
            }

            // Otherwise take the first member the market has available.
            if target.is_none() {
                for single_resource in wanted_resources.iter() {
                    if market.available_resources(single_resource) != 0 {
                        target = Some(single_resource);
                        break;
                    }
                }
            }

            if let Some(resource) = target {
                let wanted = self.stock_target(resource).saturating_sub(self.available_resources(resource));
                let want = self.receivable_resources(resource).min(shop_batch_size).min(wanted);
                if want != 0 {
                    let removed_count = market.remove_resources(resource, want);
                    self.receive_resources(resource, removed_count);
                }
            }
        }
    }

    // How much of a good the house keeps: food, all its stock has room for; a consumer good, what
    // its residents use in `stock_months`, rounded up, at least `min_stock_units` (a house with no
    // one in it yet buys that much, for its upgrade).
    pub fn stock_target(&self, kind: ResourceKind) -> u32 {
        let config = BuildingConfigs::get().house_config();
        let months = if ResourceKind::foods().intersects(kind) { config.food_stock_months } else { config.stock_months };
        if months <= 0.0 {
            return u32::MAX;
        }
        let monthly = config.consumption_rate_table[kind.index()] * self.population.count() as f32;
        ((monthly * months).ceil() as u32).max(config.min_stock_units)
    }

    #[inline]
    pub fn stock(&self) -> &BuildingStock {
        &self.stock
    }

    // ----------------------
    // Upgrade Update:
    // ----------------------

    fn upgrade_update(&mut self, cmds: &mut SimCmds, context: &BuildingContext) {
        debug_assert!(self.upgrade_state.curr_level_config.is_some());
        debug_assert!(self.upgrade_state.next_level_config.is_some());

        // Renovate and upgrade, or downgrade, based on services and resources availability.
        let can_upgrade = self.upgrade_state.can_upgrade(context, &self.stock);
        let can_downgrade = self.upgrade_state.can_downgrade(context, &self.stock);
        let config = BuildingConfigs::get().house_config();

        match self.upgrade_state.advance_timers(can_upgrade, can_downgrade, config) {
            HouseUpgradeEvent::None => {}
            HouseUpgradeEvent::RenovationStarted => {
                set_renovating_tile_flag(cmds, context, true);
                debug_popup_msg!(self.debug, "Renovating");
            }
            HouseUpgradeEvent::RenovationFinished => {
                // The upgrade replaces the tile, flags and all; set_renovating_tile_flag clears
                // the flag too, in case it fails.
                set_renovating_tile_flag(cmds, context, false);
                cmds.upgrade_house(context.kind_and_id(), HouseUpgradeDirection::Upgrade);
            }
            HouseUpgradeEvent::RenovationAborted => {
                set_renovating_tile_flag(cmds, context, false);
                debug_popup_msg_color!(self.debug, Color::yellow(), "Renovation stopped");
            }
            HouseUpgradeEvent::Downgrade => {
                set_renovating_tile_flag(cmds, context, false);
                cmds.upgrade_house(context.kind_and_id(), HouseUpgradeDirection::Downgrade);
            }
        }

        // Base-level (Level 0) houses that go without access to food and water for
        // too long gradually lose their residents to emigration. Higher-level houses
        // instead downgrade (above) as their requirements go unmet, eventually
        // reaching Level 0 where this kicks in.
        if self.level().is_min() {
            self.basic_needs_deprivation_update(cmds, context);
        } else {
            self.deprivation_timer_secs = 0.0; // Only tracked while at Level 0.
        }
    }

    // A Level 0 house left without access to food and water for too long gradually
    // evicts its residents toward the map exit (they leave the city rather than
    // resettle), and won't grow its population while deprived. This lets a city
    // left without basic needs met lose its population over time.
    fn basic_needs_deprivation_update(&mut self, cmds: &mut SimCmds, context: &BuildingContext) {
        if self.debug.freeze_deprivation() {
            return;
        }

        if self.has_basic_needs_access(context) {
            self.deprivation_timer_secs = 0.0;
            return;
        }

        let config = BuildingConfigs::get().house_config();
        self.deprivation_timer_secs += config.upgrade_update_frequency_secs;

        if self.deprivation_timer_secs >= config.deprivation_grace_secs {
            // Cap so it keeps firing each update for as long as the house stays deprived.
            self.deprivation_timer_secs = config.deprivation_grace_secs;

            let emigrated = self.emigrate_population(cmds, context, config.eviction_batch_size);
            if emigrated != 0 {
                debug_popup_msg_color!(self.debug, Color::red(), "{emigrated} settlers leaving the city");
            }
        }
    }

    // A house has its basic needs met when it has access to both a source of water
    // (a well) and a source of food (a market).
    fn has_basic_needs_access(&self, context: &BuildingContext) -> bool {
        let has_water =
            context.has_access_to_service(BuildingKind::SmallWell) || context.has_access_to_service(BuildingKind::LargeWell);
        let has_food = context.has_access_to_service(BuildingKind::Market);
        has_water && has_food
    }

    pub fn is_upgrade_available(&self, context: &BuildingContext) -> bool {
        if self.debug.freeze_upgrade_update() {
            return false;
        }
        self.upgrade_state.is_upgrade_available(context)
    }

    pub fn upgrade_requirements(&self, context: &BuildingContext) -> HouseLevelRequirements {
        HouseLevelRequirements::new(context, self.next_level_config(), &self.stock)
    }

    pub fn perform_upgrade(&mut self, cmds: &mut SimCmds, context: &BuildingContextMut, dir: HouseUpgradeDirection) {
        let success = match dir {
            HouseUpgradeDirection::Upgrade => self.upgrade_state.try_upgrade(cmds, context, &mut self.debug),
            HouseUpgradeDirection::Downgrade => self.upgrade_state.try_downgrade(cmds, context, &mut self.debug),
        };

        if success {
            // A level change, timed or forced (debug setter, UpgradeHouse), starts the timers over.
            self.upgrade_state.reset_timers();
            self.stock.update_capacities(self.current_level_config().stock_capacity);
            self.adjust_population(cmds, context, self.population.count(), self.current_level_config().max_population);
        }
    }

    // ----------------------
    // Upgrade Helpers:
    // ----------------------

    #[inline]
    pub fn level(&self) -> HouseLevel {
        self.upgrade_state.level
    }

    #[inline]
    pub fn merge(
        &mut self,
        cmds: &mut SimCmds,
        context: &BuildingContextMut,
        house_to_merge: &mut HouseBuilding,
        house_to_merge_kind_and_id: BuildingKindAndId,
        target_level_config: &HouseLevelConfig,
    ) {
        self.merge_resources(context, house_to_merge, target_level_config);
        self.merge_population(cmds, context, house_to_merge, target_level_config);
        self.merge_workers(context, house_to_merge, house_to_merge_kind_and_id);
    }

    fn merge_resources(
        &mut self,
        context: &BuildingContext,
        house_to_merge: &mut HouseBuilding,
        target_level_config: &HouseLevelConfig,
    ) {
        self.stock.update_capacities(target_level_config.stock_capacity);

        if !self.stock.merge(&house_to_merge.stock) {
            log::error!(
                log::channel!("house"),
                "Failed to fully merge house stocks: {} - {} and {}.",
                self.name(),
                context.id,
                house_to_merge.name()
            );
        }

        // Resources moved into this house.
        house_to_merge.stock.clear();
    }

    fn merge_population(
        &mut self,
        cmds: &mut SimCmds,
        context: &BuildingContextMut,
        house_to_merge: &mut HouseBuilding,
        target_level_config: &HouseLevelConfig,
    ) {
        let new_max_population = target_level_config.max_population;
        let mut new_population = self.population.count() + house_to_merge.population.count();

        // NOTE: If the merge exceeds new house population capacity we will evict some
        // residents first.
        if new_population > new_max_population {
            let amount_to_evict = new_population - new_max_population;
            self.evict_population(cmds, context, amount_to_evict, false);
            new_population -= amount_to_evict;
        }

        // Should always succeed since we've made enough room.
        self.population.set_max_and_count(new_max_population, new_population);
        self.adjust_workers_available(context);

        // NOTE: Reset all population so we won't try to evict any residents when
        // the building is destroyed. Population has been moved into this household.
        house_to_merge.population.clear();
    }

    fn merge_workers(
        &mut self,
        context: &BuildingContextMut,
        house_to_merge: &mut HouseBuilding,
        house_to_merge_kind_and_id: BuildingKindAndId,
    ) {
        if !self.workers.merge(&house_to_merge.workers) {
            log::error!(
                log::channel!("house"),
                "Failed to fully merge house worker pools: {} - {} and {}.",
                self.name(),
                context.id,
                house_to_merge.name()
            );
        }

        // Employers of `house_to_merge` workers must now point to this house.
        house_to_merge.workers.as_household_worker_pool().unwrap().for_each_employer(
            context.sim_ctx.world_mut(),
            |employer, employed_count| {
                let prev_popups = employer.archetype_mut().debug_options().set_show_popups(false);

                let removed_count = employer.remove_workers(employed_count, house_to_merge_kind_and_id);
                if removed_count != employed_count {
                    log::error!(
                        log::channel!("house"),
                        "House merge between {} - {} and {}: Failed to remove {} workers from {}.",
                        self.name(),
                        context.id,
                        house_to_merge.name(),
                        employed_count,
                        employer.name()
                    );
                }

                let added_count = employer.add_workers(employed_count, context.kind_and_id());
                if added_count != employed_count {
                    log::error!(
                        log::channel!("house"),
                        "House merge between {} - {} and {}: Failed to add {} workers to {}.",
                        self.name(),
                        context.id,
                        house_to_merge.name(),
                        employed_count,
                        employer.name()
                    );
                }

                employer.archetype_mut().debug_options().set_show_popups(prev_popups);
                true
            },
        );

        // NOTE: Reset all workers so we won't try to notify
        // employers when the merged building is destroyed.
        house_to_merge.workers.clear();
    }

    // ----------------------
    // Population Update:
    // ----------------------

    fn population_update(&mut self, cmds: &mut SimCmds, context: &BuildingContext) {
        // A sick house doesn't grow.
        if self.population.is_max() || context.has_outbreak {
            return;
        }

        // No organic growth while the house is deprived of basic needs (food/water).
        if self.deprivation_timer_secs > 0.0 {
            return;
        }

        let rng = context.sim_ctx.rng_mut();
        let chance = self.current_level_config().population_increase_chance.min(100);
        let increase_population = rng.random_ratio(chance, 100);

        if increase_population {
            let population_added = self.add_population(cmds, context, 1);
            debug_assert!(population_added == 1);
        }
    }

    fn visited_by_settler(&mut self, unit: &mut Unit, context: &BuildingContextMut) -> BuildingVisitResult {
        // No one moves into a sick house.
        if context.has_outbreak {
            debug_popup_msg_color!(self.debug, Color::red(), "Refused settler: sickness");
            return BuildingVisitResult::Refused;
        }

        // We are already within a VisitBuilding command; execute recursive commands immediately.
        let mut cmds = ImmediateModeSimCmds::new(context.sim_ctx);

        let population_to_add = unit.settler_population(context.sim_ctx);
        let population_added = self.add_population(&mut cmds, context, population_to_add);

        if population_added != 0 {
            BuildingVisitResult::Accepted
        } else {
            debug_popup_msg_color!(self.debug, Color::red(), "Refused settler");
            BuildingVisitResult::Refused
        }
    }

    // Evicts residents from the house. When `emigrate` is true the evicted settlers
    // head for the map exit and leave the city; otherwise they look for somewhere
    // else to settle.
    fn evict_population(&mut self, cmds: &mut SimCmds, context: &BuildingContext, amount_to_evict: u32, emigrate: bool) {
        let unit_origin = context.road_link_or_building_access_tile();
        if !unit_origin.is_valid() {
            log::error!(log::channel!("house"), "Failed to find a vacant cell to spawn evicted unit!");
            return;
        }

        if emigrate {
            Settler::emigrate(cmds, context.sim_ctx, unit_origin, amount_to_evict);
        } else {
            Settler::spawn(cmds, context.sim_ctx, unit_origin, amount_to_evict);
        }

        debug_popup_msg_color!(self.debug, Color::red(), "Evicted {amount_to_evict} residents");
    }

    // Whether the house holds any food (building::risks: a house without it falls sick faster).
    pub fn has_food(&self) -> bool {
        self.stock.has_any_of(ResourceKind::foods())
    }

    // `count` residents die of sickness (building::risks): they leave no walker, and their jobs
    // go with them. Returns how many died.
    pub fn lose_residents_to_disease(&mut self, cmds: &mut SimCmds, context: &BuildingContext, count: u32) -> u32 {
        if count == 0 || self.population.count() == 0 {
            return 0;
        }
        let died = self.population.remove(count);
        cmds.defer_building_update(context.kind_and_id(), |sim_ctx, building| {
            let context = building.new_context_mut(sim_ctx);
            building.as_house_mut().adjust_workers_available(&context);
        });
        debug_popup_msg_color!(self.debug, Color::red(), "{died} died of sickness");
        died
    }

    // A resident killed by raiders (docs/plans/defence.md, §3a): one fewer, the house's workers
    // following at once. False if no one lives there.
    pub fn lose_resident(&mut self, context: &BuildingContextMut) -> bool {
        if self.population.count() == 0 {
            return false;
        }
        self.population.remove(1);
        self.adjust_workers_available(context);
        true
    }

    // Like remove_population, but the evicted residents leave the city (head for the
    // map exit) instead of trying to resettle elsewhere.
    fn emigrate_population(&mut self, cmds: &mut SimCmds, context: &BuildingContext, count: u32) -> u32 {
        if count != 0 && self.population.count() != 0 {
            let amount_removed = self.population.remove(count);
            self.evict_population(cmds, context, amount_removed, true);
            cmds.defer_building_update(context.kind_and_id(), |sim_ctx, building| {
                let context = building.new_context_mut(sim_ctx);
                building.as_house_mut().adjust_workers_available(&context);
            });
            return amount_removed;
        }
        0
    }

    fn adjust_population(&mut self, cmds: &mut SimCmds, context: &BuildingContextMut, new_population: u32, new_max: u32) {
        let prev_population = self.population.count();
        let curr_population = self.population.set_max_and_count(new_max, new_population);

        if curr_population != prev_population {
            self.adjust_workers_available(context);

            if curr_population < prev_population {
                let amount_to_evict = prev_population - curr_population;
                self.evict_population(cmds, context, amount_to_evict, false);
            }
        }
    }

    fn adjust_workers_available(&mut self, context: &BuildingContextMut) {
        // Percentage of current household residents that are workers: [0,100].
        let worker_percentage = (self.current_level_config().worker_percentage as f32) / 100.0;
        let curr_population = self.population.count() as f32;
        let workers_available = (curr_population * worker_percentage).round() as u32;

        let workers = self.workers.as_household_worker_pool_mut().unwrap();

        let curr_employed = workers.employed_count();
        let new_employed = curr_employed.min(workers_available);
        let new_unemployed = workers_available - new_employed;

        if new_employed < curr_employed {
            let mut difference = curr_employed - new_employed;
            debug_popup_msg_color!(self.debug, Color::magenta(), "-{difference} workers");

            workers.for_each_employer_mut(context.sim_ctx.world_mut(), |employer, employed_count| {
                let removed_count = employer.remove_workers((*employed_count).min(difference), context.kind_and_id());

                *employed_count -= removed_count;

                difference = difference.saturating_sub(removed_count);
                if difference == 0 {
                    return false; // stop
                }
                true // continue
            });
        }

        workers.set_counts(new_employed, new_unemployed);
    }

    // ----------------------
    // Household Tax:
    // ----------------------

    #[inline]
    pub fn tax_available(&self) -> u32 {
        self.tax_available
    }

    // The tax the house generates each tax cycle at `tax_percent` of its base tax (the tax
    // level's percentage: Normal is 100).
    pub fn tax_generated(&self, tax_percent: u32) -> u32 {
        let workers = self.workers.as_household_worker_pool().unwrap();
        let level_config = self.current_level_config();

        let employed_residents = workers.employed_count();
        let total_residents = self.population.count();

        let base_tax_generated = level_config.base_tax_generated;
        let tax_bonus = level_config.tax_bonus.min(100); // 0-100%

        Self::calc_household_tax(employed_residents, total_residents, base_tax_generated, tax_bonus, tax_percent)
    }

    // - `base_tax_generated`: base tax per employed resident
    // - `tax_bonus`: percentage bonus applied if all residents are employed (0–100)
    // - `tax_percent`: the tax level's percentage of the base tax (Normal is 100)
    pub(crate) fn calc_household_tax(
        employed_residents: u32,
        total_residents: u32,
        base_tax_generated: u32,
        tax_bonus: u32,
        tax_percent: u32,
    ) -> u32 {
        if employed_residents == 0 || total_residents == 0 || base_tax_generated == 0 {
            // If we have no working population we can't generate any tax income!
            return 0;
        }

        let mut tax = (employed_residents * base_tax_generated) as f32 * (tax_percent as f32 / 100.0);

        // Apply bonus if the household is fully employed.
        if employed_residents == total_residents && tax_bonus != 0 {
            tax += tax * (tax_bonus as f32 / 100.0);
        }

        tax.round() as u32
    }

    fn generate_tax(&mut self, tax_percent: u32) {
        let tax_generated = self.tax_generated(tax_percent);
        if tax_generated != 0 {
            self.tax_available += tax_generated;
            debug_popup_msg_color!(self.debug, Color::yellow(), "Tax available +{tax_generated}");
        }
    }

    fn visited_by_tax_collector(&mut self, unit: &mut Unit, _context: &BuildingContext) -> BuildingVisitResult {
        if self.tax_available != 0 {
            let tax_collected = self.tax_available;
            self.tax_available = 0;

            // Tax collected in units of gold.
            let received_amount = unit.receive_resources(ResourceKind::Gold, tax_collected);
            debug_assert!(received_amount == tax_collected);

            debug_popup_msg_color!(self.debug, Color::red(), "Tax collected -{tax_collected}");
            return BuildingVisitResult::Accepted;
        }

        BuildingVisitResult::Refused
    }

    // ----------------------
    // Ambient Patrol Unit:
    // ----------------------

    pub(crate) fn spawn_ambient_patrol(&mut self, cmds: &mut SimCmds, context: &BuildingContext, force_spawn: bool) {
        let config = BuildingConfigs::get().house_config();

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
// HouseLevel
// ----------------------------------------------

#[repr(u8)]
#[derive(
    Copy,
    Clone,
    Display,
    PartialOrd,
    Ord,
    PartialEq,
    Eq,
    IntoPrimitive,
    TryFromPrimitive,
    EnumCount,
    EnumIter,
    Serialize,
    Deserialize,
)]
pub enum HouseLevel {
    Level0,
    Level1,
    Level2,
    Level3,
    Level4,
}

impl HouseLevel {
    #[inline]
    #[must_use]
    pub const fn count() -> usize {
        Self::COUNT
    }

    #[inline]
    #[must_use]
    pub fn min() -> Self {
        Self::try_from_primitive(0).unwrap()
    }

    #[inline]
    #[must_use]
    pub fn max() -> Self {
        Self::try_from_primitive((Self::COUNT - 1) as u8).unwrap()
    }

    #[inline]
    #[must_use]
    pub fn is_min(self) -> bool {
        self == Self::min()
    }

    #[inline]
    #[must_use]
    pub fn is_max(self) -> bool {
        self == Self::max()
    }

    #[inline]
    #[must_use]
    pub fn next(self) -> Self {
        let curr: u8 = self.into();
        let next = curr + 1;
        Self::try_from(next).expect("Max HouseLevel exceeded!")
    }

    #[inline]
    #[must_use]
    pub fn prev(self) -> Self {
        let curr: u8 = self.into();
        let next = curr - 1;
        Self::try_from(next).expect("Min HouseLevel exceeded!")
    }

    #[inline]
    fn upgrade(&mut self) {
        *self = self.next();
    }

    #[inline]
    fn downgrade(&mut self) {
        *self = self.prev();
    }
}

// ----------------------------------------------
// HouseLevelRequirements
// ----------------------------------------------

pub struct HouseLevelRequirements {
    pub(crate) level_config: &'static HouseLevelConfig,
    pub(crate) services_available: ServiceKind, // From the level requirements, which ones we have access to.
    pub(crate) resources_available: ResourceKind, // From the level requirements, which ones we have in stock.
}

impl HouseLevelRequirements {
    pub(crate) fn new(context: &BuildingContext, level_config: &'static HouseLevelConfig, stock: &BuildingStock) -> Self {
        let mut reqs =
            Self { level_config, services_available: ServiceKind::empty(), resources_available: ResourceKind::empty() };

        level_config.services_required.for_each(|service| {
            // TODO:
            // Should we make house access to services depend on it being visited by the
            // service patrol unit? Right now access to a service is simply based on
            // proximity to the building, measured from the house's road link tile.
            if context.has_access_to_service(service) {
                reqs.services_available.insert(service);
            }
            true
        });

        level_config.resources_required.for_each(|resource| {
            if stock.has_any_of(resource) {
                reqs.resources_available.insert(resource);
            }
            true
        });

        reqs
    }

    #[inline]
    pub(crate) fn services_available_count(&self) -> usize {
        self.services_available.bits().count_ones() as usize
    }

    #[inline]
    pub(crate) fn resources_available_count(&self) -> usize {
        self.resources_available.bits().count_ones() as usize
    }

    #[inline]
    pub fn has_required_services(&self) -> bool {
        if self.services_available_count() < self.level_config.services_required.len() {
            return false;
        }

        for service in self.level_config.services_required.iter() {
            if !self.services_available.intersects(*service) {
                return false;
            }
        }
        true
    }

    #[inline]
    pub fn has_required_resources(&self) -> bool {
        if self.resources_available_count() < self.level_config.resources_required.len() {
            return false;
        }

        for resource in self.level_config.resources_required.iter() {
            if !self.resources_available.intersects(*resource) {
                return false;
            }
        }
        true
    }

    pub fn services_missing(&self) -> ServiceKind {
        let mut missing = ServiceKind::empty();

        for service in self.level_config.services_required.iter() {
            if !self.services_available.intersects(*service) {
                missing.insert(*service);
            }
        }

        missing
    }

    pub fn resources_missing(&self) -> ResourceKind {
        let mut missing = ResourceKind::empty();

        for resource in self.level_config.resources_required.iter() {
            if !self.resources_available.intersects(*resource) {
                missing.insert(*resource);
            }
        }

        missing
    }
}

// ----------------------------------------------
// HouseUpgradeDirection
// ----------------------------------------------

#[derive(Copy, Clone)]
pub enum HouseUpgradeDirection {
    Upgrade,
    Downgrade,
}

// ----------------------------------------------
// HouseUpgradeState
// ----------------------------------------------

// What an upgrade update decided (HouseUpgradeState::advance_timers).
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum HouseUpgradeEvent {
    None,
    RenovationStarted,
    RenovationFinished,
    RenovationAborted,
    Downgrade,
}

// Shows the house as being renovated, or not. The tile map is locked during the update, so the
// change is queued.
fn set_renovating_tile_flag(cmds: &mut SimCmds, context: &BuildingContext, renovating: bool) {
    cmds.defer_building_update(context.kind_and_id(), move |context, building| {
        context.tile_map_mut().set_tile_flags(building.base_cell(), TileKind::Building, TileFlags::Renovating, renovating);
    });
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct HouseUpgradeState {
    pub(crate) level: HouseLevel,

    // Simulated seconds in a row the house has met the next level's needs; once past
    // HouseConfig::renovation_delay_secs, a renovation starts.
    pub(crate) upgrade_ready_secs: Seconds,
    // Seconds left of a renovation in progress; it upgrades the house when it ends.
    pub(crate) renovation_secs_left: Option<Seconds>,
    // Simulated seconds in a row the house hasn't met its own level's needs; once past
    // HouseConfig::downgrade_grace_secs, it downgrades.
    pub(crate) downgrade_pending_secs: Seconds,

    #[serde(skip)]
    pub(crate) curr_level_config: Option<&'static HouseLevelConfig>,
    #[serde(skip)]
    pub(crate) next_level_config: Option<&'static HouseLevelConfig>,
    #[serde(skip)]
    pub(crate) has_room_to_upgrade: bool, // [Debug] Result of last attempt to expand the house.
}

impl HouseUpgradeState {
    fn new(level: HouseLevel, configs: &'static BuildingConfigs) -> Self {
        let curr_level_config = Some(configs.find_house_level_config(level));
        let next_level_config =
            if !level.is_max() { Some(configs.find_house_level_config(level.next())) } else { curr_level_config };

        Self {
            level,
            upgrade_ready_secs: 0.0,
            renovation_secs_left: None,
            downgrade_pending_secs: 0.0,
            curr_level_config,
            next_level_config,
            has_room_to_upgrade: true,
        }
    }

    #[inline]
    pub(crate) fn is_renovating(&self) -> bool {
        self.renovation_secs_left.is_some()
    }

    fn reset_timers(&mut self) {
        self.upgrade_ready_secs = 0.0;
        self.renovation_secs_left = None;
        self.downgrade_pending_secs = 0.0;
    }

    // Advances the renovation and downgrade timers by one upgrade update
    // (HouseConfig::upgrade_update_frequency_secs). Returns what the house should do now.
    fn advance_timers(&mut self, can_upgrade: bool, can_downgrade: bool, config: &HouseConfig) -> HouseUpgradeEvent {
        let step = config.upgrade_update_frequency_secs;

        if can_downgrade {
            // Its own level's needs are unmet: no renovation, and the grace period runs.
            let was_renovating = self.is_renovating();
            self.upgrade_ready_secs = 0.0;
            self.renovation_secs_left = None;
            self.downgrade_pending_secs += step;

            if self.downgrade_pending_secs >= config.downgrade_grace_secs {
                self.downgrade_pending_secs = 0.0;
                return HouseUpgradeEvent::Downgrade;
            }
            return if was_renovating { HouseUpgradeEvent::RenovationAborted } else { HouseUpgradeEvent::None };
        }

        self.downgrade_pending_secs = 0.0;

        if let Some(secs_left) = self.renovation_secs_left {
            let secs_left = secs_left - step;
            if secs_left > 0.0 {
                self.renovation_secs_left = Some(secs_left);
                return HouseUpgradeEvent::None;
            }

            // Done: upgrade if the needs still hold, else wait out the delay again.
            self.renovation_secs_left = None;
            self.upgrade_ready_secs = 0.0;
            return if can_upgrade { HouseUpgradeEvent::RenovationFinished } else { HouseUpgradeEvent::RenovationAborted };
        }

        if !can_upgrade {
            self.upgrade_ready_secs = 0.0;
            return HouseUpgradeEvent::None;
        }

        self.upgrade_ready_secs += step;
        if self.upgrade_ready_secs >= config.renovation_delay_secs {
            self.upgrade_ready_secs = 0.0;
            if config.renovation_secs > 0.0 {
                self.renovation_secs_left = Some(config.renovation_secs);
                return HouseUpgradeEvent::RenovationStarted;
            }
            return HouseUpgradeEvent::RenovationFinished;
        }

        HouseUpgradeEvent::None
    }

    fn post_load(&mut self) {
        let configs = BuildingConfigs::get();
        self.curr_level_config = Some(configs.find_house_level_config(self.level));

        if self.level.is_max() {
            self.next_level_config = self.curr_level_config;
        } else {
            self.next_level_config = Some(configs.find_house_level_config(self.level.next()));
        }
    }

    fn can_upgrade(&self, context: &BuildingContext, stock: &BuildingStock) -> bool {
        // A sick house neither renovates nor upgrades (building::risks).
        if self.level.is_max() || context.has_outbreak {
            return false;
        }

        let next_level_requirements = HouseLevelRequirements::new(context, self.next_level_config.unwrap(), stock);

        // Upgrade if we have the required services and resources for the next level.
        next_level_requirements.has_required_services() && next_level_requirements.has_required_resources()
    }

    fn can_downgrade(&self, context: &BuildingContext, stock: &BuildingStock) -> bool {
        if self.level.is_min() {
            return false;
        }

        let curr_level_requirements = HouseLevelRequirements::new(context, self.curr_level_config.unwrap(), stock);

        // Downgrade if we don't have the required services and resources for the current level.
        !curr_level_requirements.has_required_services() || !curr_level_requirements.has_required_resources()
    }

    fn try_upgrade(&mut self, cmds: &mut SimCmds, context: &BuildingContextMut, debug: &mut HouseDebug) -> bool {
        let mut upgraded_successfully = false;

        let configs = BuildingConfigs::get();
        let next_level = self.level.next();
        let next_level_config = configs.find_house_level_config(next_level);

        if let Some(new_tile_def) = context.find_tile_def(next_level_config.tile_def_name_hash) {
            // Try placing new. Might fail if there isn't enough space.
            if self.try_replace_tile(cmds, context, self.level, next_level, new_tile_def) {
                self.level.upgrade();
                debug_assert!(self.level == next_level);

                self.curr_level_config = Some(next_level_config);
                if !next_level.is_max() {
                    self.next_level_config = Some(configs.find_house_level_config(next_level.next()));
                }

                // Set a random variation for the new building tile:
                context.set_random_building_variation();

                debug_popup_msg!(*debug, "[U] {} -> {}", self.curr_level_config.unwrap().tile_def_name, self.level);
                upgraded_successfully = true;
            }
        } else {
            log::error!(
                log::channel!("house"),
                "Cannot find TileDef '{}' for house level {}.",
                next_level_config.tile_def_name,
                next_level
            );
        }

        if !upgraded_successfully {
            debug_popup_msg_color!(
                *debug,
                Color::yellow(),
                "[U] {}: No space",
                self.curr_level_config.unwrap().tile_def_name
            );
        }

        self.has_room_to_upgrade = upgraded_successfully;
        upgraded_successfully
    }

    fn try_downgrade(&mut self, cmds: &mut SimCmds, context: &BuildingContextMut, debug: &mut HouseDebug) -> bool {
        let mut downgraded_successfully = false;

        let configs = BuildingConfigs::get();
        let prev_level = self.level.prev();
        let prev_level_config = configs.find_house_level_config(prev_level);

        if let Some(new_tile_def) = context.find_tile_def(prev_level_config.tile_def_name_hash) {
            // Try placing new. Should always be able to place a lower-tier
            // (smaller or same size) house tile.
            if self.try_replace_tile(cmds, context, self.level, prev_level, new_tile_def) {
                self.level.downgrade();
                debug_assert!(self.level == prev_level);

                self.curr_level_config = Some(prev_level_config);
                self.next_level_config = Some(configs.find_house_level_config(prev_level.next()));

                // Set a random variation for the new building:
                context.set_random_building_variation();

                debug_popup_msg!(*debug, "[D] {} -> {}", self.curr_level_config.unwrap().tile_def_name, self.level);
                downgraded_successfully = true;
            }
        } else {
            log::error!(
                log::channel!("house"),
                "Cannot find TileDef '{}' for house level {}.",
                prev_level_config.tile_def_name,
                prev_level
            );
        }

        if !downgraded_successfully {
            debug_popup_msg_color!(*debug, Color::red(), "[D] {}: Failed!", self.curr_level_config.unwrap().tile_def_name);
        }

        self.has_room_to_upgrade = downgraded_successfully;
        downgraded_successfully
    }

    // Replaces the give tile if the placement is valid, fails and leaves the map
    // unchanged otherwise.
    fn try_replace_tile(
        &self,
        cmds: &mut SimCmds,
        context: &BuildingContextMut,
        current_level: HouseLevel,
        target_level: HouseLevel,
        target_tile_def: &'static TileDef,
    ) -> bool {
        debug_assert!(current_level != target_level);
        debug_assert!(target_tile_def.is_valid());

        let house_id = context.id;

        let wants_to_expand =
            target_level > current_level && house_upgrade::requires_expansion(context, current_level, target_level);

        if wants_to_expand {
            // Upgrade to larger tile:
            house_upgrade::try_expand_house(cmds, context, house_id, current_level, target_level)
        } else {
            // Downgrade or upgrade to same size:
            // - No expansion required, but we still have to place a new tile.
            let new_cell_range = target_tile_def.cell_range(context.base_cell());
            house_upgrade::try_replace_tile(context, house_id, target_tile_def, new_cell_range)
        }
    }

    // Check if we can increment the level and if there's enough space to expand the house.
    fn is_upgrade_available(&self, context: &BuildingContext) -> bool {
        if self.level.is_max() {
            return false;
        }

        let current_level = self.level;
        let target_level = current_level.next();

        if !house_upgrade::requires_expansion(context, current_level, target_level) {
            return true; // No expansion required, upgrade is possible.
        }

        // Check if we have enough space to expand this house to a larger tile size
        // (possibly merging with others).
        house_upgrade::can_expand_house(context, context.id, current_level, target_level)
    }
}

// ----------------------------------------------
// Unit Tests
// ----------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn upgrade_state() -> HouseUpgradeState {
        HouseUpgradeState {
            level: HouseLevel::Level0,
            upgrade_ready_secs: 0.0,
            renovation_secs_left: None,
            downgrade_pending_secs: 0.0,
            curr_level_config: None,
            next_level_config: None,
            has_room_to_upgrade: true,
        }
    }

    // Updates every 10 s; renovation starts after 30 s of needs met, takes 10 s; downgrade after 40 s.
    fn config() -> HouseConfig {
        HouseConfig {
            upgrade_update_frequency_secs: 10.0,
            renovation_delay_secs: 30.0,
            renovation_secs: 10.0,
            downgrade_grace_secs: 40.0,
            ..HouseConfig::default()
        }
    }

    use HouseUpgradeEvent::{Downgrade, RenovationAborted, RenovationFinished, RenovationStarted};
    const NOTHING: HouseUpgradeEvent = HouseUpgradeEvent::None;

    fn run(state: &mut HouseUpgradeState, updates: &[(bool, bool)]) -> Vec<HouseUpgradeEvent> {
        let config = config();
        updates
            .iter()
            .map(|&(can_upgrade, can_downgrade)| state.advance_timers(can_upgrade, can_downgrade, &config))
            .collect()
    }

    const UP: (bool, bool) = (true, false);
    const STAY: (bool, bool) = (false, false);
    const DOWN: (bool, bool) = (false, true);

    #[test]
    fn test_upgrade_waits_for_delay_then_renovates() {
        let mut state = upgrade_state();
        assert_eq!(run(&mut state, &[UP, UP, UP]), [NOTHING, NOTHING, RenovationStarted]);
        assert!(state.is_renovating());
        assert_eq!(run(&mut state, &[UP]), [RenovationFinished]);
        assert!(!state.is_renovating());
    }

    #[test]
    fn test_flickering_needs_never_upgrade() {
        let mut state = upgrade_state();
        let events = run(&mut state, &[UP, UP, STAY, UP, UP, STAY, UP, UP, STAY]);
        assert!(events.iter().all(|event| *event == NOTHING), "{events:?}");
    }

    #[test]
    fn test_renovation_aborts_if_needs_are_lost() {
        let mut state = upgrade_state();
        assert_eq!(run(&mut state, &[UP, UP, UP, STAY]), [NOTHING, NOTHING, RenovationStarted, RenovationAborted]);

        // The delay starts over.
        assert_eq!(run(&mut state, &[UP, UP, UP]), [NOTHING, NOTHING, RenovationStarted]);

        // Losing its own level's needs also stops it.
        assert_eq!(run(&mut state, &[DOWN]), [RenovationAborted]);
        assert!(!state.is_renovating());
    }

    #[test]
    fn test_downgrade_waits_out_the_grace_period() {
        let mut state = upgrade_state();
        // Needs lost for 30 s, then back: no downgrade, and the grace period starts over.
        assert_eq!(run(&mut state, &[DOWN, DOWN, DOWN, STAY]), [NOTHING, NOTHING, NOTHING, NOTHING]);
        assert_eq!(state.downgrade_pending_secs, 0.0);

        assert_eq!(run(&mut state, &[DOWN, DOWN, DOWN, DOWN]), [NOTHING, NOTHING, NOTHING, Downgrade]);
    }

    #[test]
    fn tax_levels_scale_the_household_tax() {
        // 6 of 8 residents employed at a base tax of 2, so no full-employment bonus: 12 at 100%.
        let tax = |percent| HouseBuilding::calc_household_tax(6, 8, 2, 20, percent);
        assert_eq!([tax(0), tax(50), tax(100), tax(150), tax(200)], [0, 6, 12, 18, 24]);

        // Fully employed, the bonus applies on top of the level: 12 at 100% plus 20%.
        assert_eq!(HouseBuilding::calc_household_tax(6, 6, 2, 20, 100), 14);
        assert_eq!(HouseBuilding::calc_household_tax(6, 6, 2, 20, 50), 7);
    }
}
