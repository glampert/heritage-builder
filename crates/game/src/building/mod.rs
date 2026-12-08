use std::collections::BTreeMap;

use arrayvec::ArrayVec;
use bitflags::Flags;
use common::{
    Color,
    bitflags_with_display,
    coords::{Cell, CellRange, WorldToScreenTransform},
    hash::StringHash,
    mem::Mutable,
    time::Seconds,
};
use config::{BuildingConfig, BuildingConfigs};
use engine::{log, ui::UiSystem};
use enum_dispatch::enum_dispatch;
use house::HouseBuilding;
use producer::ProducerBuilding;
use rand::Rng;
use serde::{Deserialize, Serialize};
use service::ServiceBuilding;
use smallvec::SmallVec;
use storage::StorageBuilding;
use strum::{Display, EnumCount, EnumDiscriminants, EnumIter, IntoDiscriminant};

use super::{
    sim::{
        SimCmdQueue,
        SimCmds,
        SimContext,
        SimContextMut,
        commands::ImmediateModeSimCmds,
        resources::{
            Population,
            RESOURCE_KIND_COUNT,
            ResourceKind,
            ResourceKinds,
            ResourceStock,
            ServiceKind,
            StockItem,
            Workers,
            per_kind_map,
        },
    },
    undo_redo::GameObjectSavedState,
    unit::{Unit, harvester::Harvester, patrol::Patrol, runner::Runner},
    world::{
        object::{GameObject, GenerationalIndex},
        stats::WorldStats,
    },
};
use crate::{
    config::GameConfigs,
    debug::{
        DebugUiMode,
        game_object_debug::{GameObjectDebugOptions, debug_popup_msg_color},
    },
    messages::MessageTarget,
    pathfind,
    save_context::*,
    tile::{
        Tile,
        TileFlags,
        TileGameObjectHandle,
        TileKind,
        TileMap,
        TileMapLayerKind,
        minimap::{MINIMAP_ICON_DEFAULT_LIFETIME, MinimapIcon},
        sets::{OBJECTS_BUILDINGS_CATEGORY, TileDef},
    },
};

pub mod config;
pub mod construction;
pub mod destruction;
pub mod risks;
use destruction::{Destruction, FIRE_ALERT_TINT};
use risks::{BuildingRisks, MAX_RISK, RiskKind, RiskNoticeKind};

// The minimap alert at a sick house.
pub const OUTBREAK_ALERT_TINT: Color = Color::new(0.75, 0.85, 0.25, 1.0);
use construction::{CONSTRUCTION_STAGES, ConstructionSite};
pub use house::{HouseLevel, HouseUpgradeDirection};
pub use service::PatrolVisits;

pub(crate) mod house;
pub(crate) mod house_upgrade;
pub(crate) mod producer;
pub(crate) mod service;
pub(crate) mod storage;

// ----------------------------------------------
// BuildingKind
// ----------------------------------------------

bitflags_with_display! {
    #[derive(Copy, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
    pub struct BuildingKind: u64 {
        // Archetype: House
        const House          = 1 << 0;

        // Archetype: Producer
        const Farm           = 1 << 1;
        const FishingWharf   = 1 << 2;
        const Factory        = 1 << 3;
        const Mine           = 1 << 4;
        const Lumberyard     = 1 << 5;

        // Archetype: Storage
        const Granary        = 1 << 6;
        const StorageYard    = 1 << 7;

        // Archetype: Service
        const SmallWell      = 1 << 8;
        const LargeWell      = 1 << 9;
        const Market         = 1 << 10;
        const TaxOffice      = 1 << 11;
        const Shrine         = 1 << 12;
        const Temple         = 1 << 13;
        const Citadel        = 1 << 14;
        const GovernorPalace = 1 << 15;
        const PoliceStation  = 1 << 16;
        const Theater        = 1 << 17;
        const University     = 1 << 18;
        const Apothecary     = 1 << 19;
        const Hospital       = 1 << 20;
        const Garden         = 1 << 21;
        const FireWatch      = 1 << 22;
        const BuildersGuild  = 1 << 23;
        const FestivalSquare = 1 << 24; // Where the city holds its festivals (faith).
        const SluiceGate     = 1 << 25; // Waters the fields behind a dyke (crate::farms).
        const Dock           = 1 << 26; // Where trade ships moor, its dockers carrying their goods (crate::trade::ships).

        // Defence (docs/plans/defence.md):
        const Gatehouse      = 1 << 27; // Where a road crosses a wall: the city's walkers pass, attackers don't.
        const Tower          = 1 << 28; // On or beside a wall: shoots attackers in range.
        const Watchtower     = 1 << 29; // Warns of raids earlier and shows their approach.
        const Garrison       = 1 << 30; // Trains militia who fight attackers within its radius.
        const Fortress       = 1 << 31; // A larger garrison, with archers.
        const RiverStakes    = 1 << 32; // On the river: no ship passes them, and enemy boats beside them are holed.

        // Monuments (docs/plans/monuments.md): a config per monument, by its tile (per_tile_configs).
        const Monument       = 1 << 33; // Built in stages from materials delivered and specialists' work.
        const Guild          = 1 << 34; // Sends its specialty's specialists to work on the monuments.

        // Culture (docs/plans/missions-1-5.md, Q5):
        const CommunalHall   = 1 << 35; // A village's hall for its guardian spirit: houses need one from level 4.
    }
}

impl BuildingKind {
    #[inline]
    pub const fn is_single_building(self) -> bool {
        self.bits().count_ones() == 1
    }

    #[inline]
    pub const fn count() -> usize {
        Self::FLAGS.len()
    }

    #[inline]
    pub const fn producer_count() -> usize {
        Self::producers().bits().count_ones() as usize
    }

    #[inline]
    pub const fn producers() -> Self {
        Self::from_bits_retain(
            Self::Farm.bits()
                | Self::FishingWharf.bits()
                | Self::Factory.bits()
                | Self::Mine.bits()
                | Self::Lumberyard.bits(),
        )
    }

    #[inline]
    pub const fn storage_count() -> usize {
        Self::storage().bits().count_ones() as usize
    }

    #[inline]
    pub const fn storage() -> Self {
        Self::from_bits_retain(Self::Granary.bits() | Self::StorageYard.bits())
    }

    #[inline]
    pub const fn services_count() -> usize {
        Self::services().bits().count_ones() as usize
    }

    #[inline]
    pub const fn services() -> Self {
        Self::from_bits_retain(
            Self::SmallWell.bits()
                | Self::LargeWell.bits()
                | Self::Market.bits()
                | Self::TaxOffice.bits()
                | Self::Shrine.bits()
                | Self::Temple.bits()
                | Self::Citadel.bits()
                | Self::GovernorPalace.bits()
                | Self::PoliceStation.bits()
                | Self::Theater.bits()
                | Self::University.bits()
                | Self::Apothecary.bits()
                | Self::Hospital.bits()
                | Self::Garden.bits()
                | Self::FireWatch.bits()
                | Self::BuildersGuild.bits()
                | Self::FestivalSquare.bits()
                | Self::SluiceGate.bits()
                | Self::Dock.bits()
                | Self::Gatehouse.bits()
                | Self::Tower.bits()
                | Self::Watchtower.bits()
                | Self::Garrison.bits()
                | Self::Fortress.bits()
                | Self::RiverStakes.bits()
                | Self::Monument.bits()
                | Self::Guild.bits()
                | Self::CommunalHall.bits(),
        )
    }

    // Kinds whose buildings each have a config of their own, found by their tile, not by their kind:
    // every monument is a Monument and every guild a Guild (docs/plans/monuments.md).
    #[inline]
    pub const fn per_tile_configs() -> Self {
        Self::from_bits_retain(Self::Monument.bits() | Self::Guild.bits())
    }

    // The defence's buildings (docs/plans/defence.md).
    #[inline]
    pub const fn defences() -> Self {
        Self::from_bits_retain(
            Self::Gatehouse.bits()
                | Self::Tower.bits()
                | Self::Watchtower.bits()
                | Self::Garrison.bits()
                | Self::Fortress.bits()
                | Self::RiverStakes.bits(),
        )
    }

    #[inline]
    pub fn from_game_object_handle(handle: TileGameObjectHandle) -> Self {
        Self::from_bits(handle.kind()).expect("TileGameObjectHandle does not contain a valid BuildingKind enum value!")
    }

    #[inline]
    pub fn archetype_kind(self) -> BuildingArchetypeKind {
        if self.intersects(Self::producers()) {
            BuildingArchetypeKind::ProducerBuilding
        } else if self.intersects(Self::storage()) {
            BuildingArchetypeKind::StorageBuilding
        } else if self.intersects(Self::services()) {
            BuildingArchetypeKind::ServiceBuilding
        } else if self.intersects(Self::House) {
            BuildingArchetypeKind::HouseBuilding
        } else {
            panic!("Unknown archetype for building kind: {}", self);
        }
    }
}

// ----------------------------------------------
// Helper Macros
// ----------------------------------------------

macro_rules! building_type_casts {
    ($derived_mod:ident, $derived_struct:ident) => {
        paste::paste! {
            #[inline]
            pub fn [<as_ $derived_mod>](&self) -> &$derived_struct {
                match self.archetype() {
                    BuildingArchetype::$derived_struct(inner) => inner,
                    _ => panic!("Building archetype is not {}!", stringify!($derived_struct))
                }
            }
            #[inline]
            pub fn [<as_ $derived_mod _mut>](&mut self) -> &mut $derived_struct {
                match self.archetype_mut() {
                    BuildingArchetype::$derived_struct(inner) => inner,
                    _ => panic!("Building archetype is not {}!", stringify!($derived_struct))
                }
            }
        }
    };
}

// ----------------------------------------------
// BuildingVisitResult
// ----------------------------------------------

#[derive(Copy, Clone, Debug, Display, PartialEq, Eq)]
pub enum BuildingVisitResult {
    Accepted,
    Refused,
}

// ----------------------------------------------
// Building
// ----------------------------------------------

pub type BuildingId = GenerationalIndex;

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Building {
    id: BuildingId,
    map_cells: CellRange,
    road_link: Cell,
    kind: BuildingKind,
    // The inspector's Pause work: a paused building gets no workers (crate::labour), so it stops.
    paused: bool,
    archetype: Option<BuildingArchetype>,
    // Some while the building is a construction site: inert until it completes.
    construction: Option<Box<ConstructionSite>>,
    // Fire, collapse and disease risk (docs/plans/city-risks.md).
    risks: BuildingRisks,
}

impl GameObject for Building {
    // ----------------------
    // GameObject Interface:
    // ----------------------

    #[inline]
    fn id(&self) -> BuildingId {
        self.id
    }

    fn update(&mut self, cmds: &mut SimCmds, context: &SimContext) {
        debug_assert!(self.is_spawned());

        // Refresh cached road link cell.
        self.update_road_link(cmds, context);

        // A site does nothing but build until it completes.
        if self.construction.is_some() {
            self.update_construction(cmds, context);
            return;
        }

        // A burning building does nothing but burn, and one about to be destroyed nothing at all.
        if self.risks.is_burning() || self.risks.is_doomed() {
            self.update_fire(cmds, context);
            return;
        }

        {
            let context = self.new_context(context);
            self.archetype_mut().update(cmds, &context);
        }

        self.update_risks(cmds, context);
    }

    fn tally(&self, stats: &mut WorldStats) {
        // Sites count towards nothing: no population, workers or stock.
        if !self.is_spawned() || self.is_under_construction() {
            return;
        }

        if let Some(population) = self.archetype().population() {
            stats.population.total += population.count();
        }

        if let Some(workers) = self.archetype().workers() {
            stats.workers.total += workers.count();

            if let Some(worker_pool) = workers.as_household_worker_pool() {
                stats.population.employed += worker_pool.employed_count();
                stats.population.unemployed += worker_pool.unemployed_count();
            } else if let Some(employer) = workers.as_employer()
                && !self.paused
            {
                // A paused building's jobs aren't open.
                stats.workers.min_required += employer.min_employees();
                stats.workers.max_employed += employer.max_employees();

                if employer.is_below_min_required() {
                    stats.workers.buildings_below_min += 1;
                }
                if !employer.is_at_max_capacity() {
                    stats.workers.buildings_below_max += 1;
                }
            }
        }

        self.archetype().tally(stats, self.kind);
    }

    fn pre_save(&mut self, context: &mut PreSaveContext) {
        debug_assert!(self.is_spawned());
        self.archetype_mut().pre_save(context.cmds_mut());
    }

    fn post_save(&mut self, _context: &mut PostSaveContext) {
        debug_assert!(self.is_spawned());
        self.archetype_mut().post_save();
    }

    fn pre_load(&mut self, _context: &mut PreLoadContext) {
        debug_assert!(self.is_spawned());
        // Nothing at the moment.
    }

    fn post_load(&mut self, context: &mut PostLoadContext) {
        debug_assert!(self.is_spawned());

        let kind = self.kind();
        debug_assert!(kind.is_single_building());

        let tile_map = context.tile_map_rc();
        let tile = tile_map.find_tile(self.base_cell(), TileKind::Building).unwrap();
        debug_assert!(tile.is_valid());

        self.archetype_mut().post_load(context, kind, tile);
        self.risks.post_load(self.base_cell(), kind, &context.configs().sim.risks);
    }

    fn undo_redo_record(&self) -> Option<Box<dyn GameObjectSavedState>> {
        self.archetype().undo_redo_record()
    }

    fn undo_redo_apply(&mut self, state: &dyn GameObjectSavedState) {
        self.archetype_mut().undo_redo_apply(state);
    }

    fn draw_debug_ui(&mut self, cmds: &mut SimCmds, context: &SimContextMut, ui_sys: &UiSystem, mode: DebugUiMode) {
        // Debug-UI drawing lives in `crate::debug::building`.
        self.draw_debug_ui_dispatch(cmds, context, ui_sys, mode);
    }

    fn draw_debug_popups(
        &mut self,
        context: &SimContext,
        ui_sys: &UiSystem,
        transform: WorldToScreenTransform,
        visible_range: CellRange,
    ) {
        debug_assert!(self.is_spawned());
        let tile = self.find_tile(context);
        self.archetype_mut().debug_options().draw_popup_messages(
            tile,
            ui_sys,
            transform,
            visible_range,
            context.delta_time_secs(),
        );
    }
}

impl Building {
    // ----------------------
    // Spawning / Despawning:
    // ----------------------

    pub fn spawned(
        &mut self,
        context: &SimContextMut,
        id: BuildingId,
        kind: BuildingKind,
        map_cells: CellRange,
        archetype: BuildingArchetype,
    ) {
        debug_assert!(!self.is_spawned());
        debug_assert!(id.is_valid());
        debug_assert!(kind.is_single_building());
        debug_assert!(map_cells.is_valid());

        self.id = id;
        self.map_cells = map_cells;
        self.kind = kind;
        self.paused = false;
        self.archetype = Some(archetype);
        self.risks = BuildingRisks::new(map_cells.start, kind, &GameConfigs::get().sim.risks);

        // Spawning usually happens inside a deferred command - execute this immediately.
        self.update_road_link_now(context);

        {
            let context = self.new_context_mut(context);
            self.archetype_mut().spawned(&context);
        }
    }

    pub fn despawned(&mut self, context: &SimContextMut) {
        debug_assert!(self.is_spawned());

        // Its fire's or outbreak's alert goes with it (a destruction raises its own for the rubble).
        if self.risks.is_burning() || self.risks.has_outbreak() {
            context.minimap_mut().resolve_alerts(self.base_cell());
        }

        // Don't spawn evicted settlers or perform other cleanups when we are resetting the world/map.
        if !context.is_world_teardown() {
            self.remove_all_workers(context);

            // Despawning usually happens inside a deferred command - execute this immediately.
            let mut cmds = ImmediateModeSimCmds::new(context);
            self.remove_all_population(&mut cmds, context);
        }

        {
            let context = self.new_context_mut(context);
            self.archetype_mut().despawned(&context);
        }

        self.clear_road_link(context.tile_map_mut());

        self.id = BuildingId::default();
        self.map_cells = CellRange::default();
        self.kind = BuildingKind::default();
        self.paused = false;
        self.archetype = None;
        self.construction = None;
        self.risks = BuildingRisks::default();
    }

    // ----------------------
    // Construction:
    // ----------------------

    #[inline]
    pub fn is_under_construction(&self) -> bool {
        self.construction.is_some()
    }

    #[inline]
    pub fn construction_site(&self) -> Option<&ConstructionSite> {
        self.construction.as_deref()
    }

    // Turns a just-spawned building into a construction site, drawn as one from now on. Needs a
    // mutable context: it sets the tile's flags at once.
    pub fn start_construction(&mut self, site: ConstructionSite, context: &SimContextMut) {
        debug_assert!(self.is_spawned());
        debug_assert!(self.construction.is_none());

        set_construction_tile_flags(context.tile_map_mut(), self.base_cell(), Some(site.stage()));
        self.construction = Some(Box::new(site));
    }

    // Advances the site by the world step; queues the stage's tile flags when it changes, and
    // the completion when it's done (the tile map is locked during the update).
    fn update_construction(&mut self, cmds: &mut SimCmds, context: &SimContext) {
        let site = self.construction.as_mut().unwrap();
        let prev_stage = site.stage();
        let finished = site.advance(context.delta_time_secs());
        let stage = site.stage();

        if finished {
            let site = self.construction.take().unwrap();
            let settlers = site.settlers();

            cmds.defer_building_update(self.kind_and_id(), move |context, building| {
                set_construction_tile_flags(context.tile_map_mut(), building.base_cell(), None);

                // Its workers at the end of this step, or a settler house's to give.
                context.labour_mut().request_allocation();

                if settlers != 0 {
                    let mut cmds = ImmediateModeSimCmds::new(context);
                    let added = building.add_population(&mut cmds, context, settlers);
                    if added != settlers {
                        log::warning!(
                            log::channel!("construction"),
                            "{} took {added} of the {settlers} settlers who built it.",
                            building.name()
                        );
                    }
                }

                log::info!(log::channel!("construction"), "{} completed at {}.", building.name(), building.base_cell());

                if settlers == 0 {
                    construction::notify_completed(building.name(), building.kind_and_id(), building.base_cell());
                }
            });
        } else if stage != prev_stage {
            cmds.defer_building_update(self.kind_and_id(), move |context, building| {
                set_construction_tile_flags(context.tile_map_mut(), building.base_cell(), Some(stage));
            });
        }
    }

    // Removes the site state, e.g. to refund it when the site is cleared.
    pub fn take_construction_site(&mut self) -> Option<ConstructionSite> {
        self.construction.take().map(|site| *site)
    }

    // ----------------------
    // Risks:
    // ----------------------

    #[inline]
    pub fn risks(&self) -> &BuildingRisks {
        &self.risks
    }

    #[inline]
    pub fn risks_mut(&mut self) -> &mut BuildingRisks {
        &mut self.risks
    }

    // Whether this building has risks to show: a finished building whose config gives it a
    // risk rate. Sites and buildings without the config's `risks` block build up nothing.
    #[inline]
    pub fn has_risks(&self) -> bool {
        !self.is_under_construction() && !self.configs().risk_rates().is_zero()
    }

    // How fast this building's risks build up now, in points per month. A house's disease rate
    // also scales with how full it is: an empty house builds up none.
    pub fn risk_rates(&self) -> risks::RiskRates {
        let mut rates = self.risks.effective_rates(self.configs().risk_rates(), &GameConfigs::get().sim.risks);
        rates.disease *= self.fullness();
        rates
    }

    // Population over capacity, 0 to 1; 0 for a building that houses no one.
    pub fn fullness(&self) -> f32 {
        match self.archetype().population() {
            Some(population) if population.max() != 0 => {
                (population.count() as f32 / population.max() as f32).clamp(0.0, 1.0)
            }
            _ => 0.0,
        }
    }

    // Builds up the risks over the world step, and sets off what a risk at the top brings: a
    // collapse, or a fire. A house rolls for an outbreak, or goes through one. Sites and burning
    // buildings don't get here.
    fn update_risks(&mut self, cmds: &mut SimCmds, context: &SimContext) {
        if !context.risks().is_active() {
            return;
        }

        let config_rates = *self.configs().risk_rates();
        if config_rates.is_zero() {
            return;
        }

        let delta_time_secs = context.delta_time_secs();
        let disease_on = config_rates.disease > 0.0 && context.risks().is_disease_active();

        // Look for a well within reach now and then: it's a path search. A house looks for an
        // apothecary and checks its food then too.
        if self.risks.water_check_due(delta_time_secs) && (config_rates.fire > 0.0 || disease_on) {
            let building_context = self.new_context(context);
            let near_water = building_context.has_access_to_service(BuildingKind::SmallWell)
                || building_context.has_access_to_service(BuildingKind::LargeWell);
            self.risks.set_near_water(near_water);

            if disease_on {
                let near_apothecary = building_context.has_access_to_service(BuildingKind::Apothecary);
                let has_food = self.is(BuildingKind::House) && self.as_house().has_food();
                self.risks.set_disease_needs(near_apothecary, has_food);
            }
        }

        let mut rates = self.risk_rates();
        if !disease_on {
            rates.disease = 0.0;
        }
        self.risks.build_up(&rates, delta_time_secs);

        // A collapse comes first: there's nothing left to burn.
        let collapsed = self.risks.get(RiskKind::Collapse) >= MAX_RISK && self.collapse(cmds);
        if !collapsed && self.risks.get(RiskKind::Fire) >= MAX_RISK {
            self.ignite(cmds);
        }

        if disease_on && !self.risks.is_burning() && !self.risks.is_doomed() {
            self.update_disease(cmds, context, delta_time_secs);
        }
    }

    // A house's disease: an outbreak rolled for now and then while it's well, or one that runs
    // its course while it's sick.
    fn update_disease(&mut self, cmds: &mut SimCmds, context: &SimContext, delta_time_secs: Seconds) {
        let configs = &GameConfigs::get().sim.risks;

        if self.risks.has_outbreak() {
            self.update_outbreak(cmds, context, delta_time_secs);
            return;
        }

        if self.risks.disease_check_due(delta_time_secs) {
            let disease = self.risks.get(RiskKind::Disease);
            // The RNG is drawn only for a house at some risk, with someone in it to fall sick.
            if disease > 0.0 && self.population_count() != 0 {
                let chance = risks::outbreak_chance(disease, configs.disease_check_secs, configs);
                if chance > 0.0 && context.rng_mut().random_bool(f64::from(chance)) {
                    self.start_outbreak(cmds);
                }
            }
        }
    }

    // A sick house's step: its sickness spreads to the houses around it, and once the grace
    // period is over its residents die, a growing share at a time, until a medic cures it or no
    // one is left.
    fn update_outbreak(&mut self, cmds: &mut SimCmds, context: &SimContext, delta_time_secs: Seconds) {
        let configs = &GameConfigs::get().sim.risks;

        self.spread_disease(cmds, context, configs.disease_spread_per_sec * delta_time_secs, configs.disease_spread_cells);

        let population = self.population_count();
        if population == 0 {
            self.end_outbreak(cmds, MAX_RISK / 2.0);
            return;
        }

        let near_apothecary = self.risks.is_near_apothecary();
        let outbreak = self.risks.outbreak_mut().unwrap();
        outbreak.secs += delta_time_secs;
        if outbreak.secs < outbreak.next_death_secs {
            return;
        }

        let mut fraction = outbreak.fraction;
        if near_apothecary {
            fraction *= configs.apothecary_scale;
        }
        let dying = ((population as f32 * fraction).round() as u32).clamp(1, population);

        outbreak.next_death_secs += configs.death_interval_secs.max(0.1);
        outbreak.fraction =
            (outbreak.fraction + configs.death_fraction_step).min(configs.death_fraction_max.max(configs.death_fraction));

        let building_context = self.new_context(context);
        let died = self.as_house_mut().lose_residents_to_disease(cmds, &building_context, dying);
        self.risks.outbreak_mut().unwrap().deaths += died;
        // The city's count is the simulation's, which the world step can't change: queue it.
        cmds.defer_building_update(self.kind_and_id(), move |context, _building| {
            let month = context.calendar().ordinal_month();
            context.risks_mut().add_disease_deaths(died, month);
        });

        log::info!(log::channel!("risks"), "{died} died of sickness in the house at {}.", self.base_cell());

        if died >= population {
            // No one left to fall sick: the outbreak is over.
            self.end_outbreak(cmds, MAX_RISK / 2.0);
        }
    }

    // Adds `amount` disease risk to every house within `cells` cells of this one's footprint.
    fn spread_disease(&self, cmds: &mut SimCmds, context: &SimContext, amount: f32, cells: i32) {
        if amount <= 0.0 || cells <= 0 {
            return;
        }

        let this = self.kind_and_id();
        let footprint = self.cell_range();
        let around = CellRange::new(
            Cell::new(footprint.start.x - cells, footprint.start.y - cells),
            Cell::new(footprint.end.x + cells, footprint.end.y + cells),
        );

        let mut neighbors = SmallVec::<[BuildingKindAndId; 32]>::new();
        for cell in &around {
            if footprint.contains(cell) || !context.tile_map().is_cell_within_bounds(cell) {
                continue;
            }
            if let Some(neighbor) = context.find_building_for_cell(cell) {
                let id = neighbor.kind_and_id();
                if id != this && neighbor.is(BuildingKind::House) && !neighbors.contains(&id) {
                    neighbors.push(id);
                }
            }
        }

        for neighbor in neighbors {
            cmds.defer_building_update(neighbor, move |_context, building| {
                building.add_risk(RiskKind::Disease, amount);
            });
        }
    }

    // A burning building's step: its fire spreads to the buildings next to it, and once it has
    // burnt for `burn_secs` it burns down. Nothing advances while risks are off.
    fn update_fire(&mut self, cmds: &mut SimCmds, context: &SimContext) {
        if self.risks.is_doomed() || !context.risks().is_active() {
            return;
        }

        let configs = &GameConfigs::get().sim.risks;
        let delta_time_secs = context.delta_time_secs();

        self.spread_fire(cmds, context, configs.spread_per_sec * delta_time_secs);

        if self.risks.advance_burning(delta_time_secs) {
            self.risks.set_doomed();
            cmds.destroy_building(self.kind_and_id(), Destruction::BurntDown);
        }
    }

    // Adds `amount` fire risk to every building next to this one's footprint (not diagonally).
    fn spread_fire(&self, cmds: &mut SimCmds, context: &SimContext, amount: f32) {
        if amount <= 0.0 {
            return;
        }

        let this = self.kind_and_id();
        let mut neighbors = ArrayVec::<BuildingKindAndId, 32>::new();
        pathfind::for_each_surrounding_cell(self.cell_range(), |cell| {
            if let Some(neighbor) = context.find_building_for_cell(cell) {
                let id = neighbor.kind_and_id();
                if id != this && !neighbors.contains(&id) && neighbors.try_push(id).is_err() {
                    return false; // A footprint has at most 24 cells around it.
                }
            }
            true
        });

        for neighbor in neighbors {
            cmds.defer_building_update(neighbor, move |_context, building| {
                building.add_risk(RiskKind::Fire, amount);
            });
        }
    }

    // Raises a risk, as a neighbour's fire and a flood do (crate::floods). A site, a building about
    // to be destroyed, and one whose config gives it no such risk take none: false. What a risk at
    // the top sets off happens on the building's next step.
    pub fn add_risk(&mut self, kind: RiskKind, amount: f32) -> bool {
        if self.is_under_construction() || self.risks.is_doomed() || self.configs().risk_rates().get(kind) <= 0.0 {
            return false;
        }
        self.risks.add(kind, amount);
        true
    }

    #[inline]
    pub fn is_burning(&self) -> bool {
        self.risks.is_burning()
    }

    // Whether the house is sick (an outbreak).
    #[inline]
    pub fn has_outbreak(&self) -> bool {
        self.risks.has_outbreak()
    }

    // Whether the building can fall sick now: a finished house with people in it, not sick,
    // burning or about to be destroyed, with a disease rate in its config.
    pub fn can_fall_sick(&self) -> bool {
        !self.is_under_construction()
            && !self.risks.is_burning()
            && !self.risks.is_doomed()
            && !self.risks.has_outbreak()
            && self.configs().risk_rates().disease > 0.0
            && self.population_count() != 0
    }

    // Makes the house sick, as a roll against its disease risk does: on the world step, so its
    // tile shows it once the step's commands run. Returns false if it can't fall sick.
    pub fn start_outbreak(&mut self, cmds: &mut SimCmds) -> bool {
        debug_assert!(cmds.is_deferred(), "Queue the outbreak's tile change; start_outbreak_now applies it at once.");
        if !self.begin_outbreak() {
            return false;
        }
        cmds.defer_building_update(self.kind_and_id(), Self::show_outbreak);
        true
    }

    // As start_outbreak, with the tile changed at once (the developer inspector, automation).
    pub fn start_outbreak_now(&mut self, context: &SimContextMut) -> bool {
        if !self.begin_outbreak() {
            return false;
        }
        Self::show_outbreak(context, self);
        true
    }

    fn begin_outbreak(&mut self) -> bool {
        if !self.can_fall_sick() {
            return false;
        }
        self.risks.start_outbreak(&GameConfigs::get().sim.risks);
        true
    }

    fn show_outbreak(context: &SimContextMut, building: &mut Building) {
        let base_cell = building.base_cell();
        context.tile_map_mut().set_tile_flags(base_cell, TileKind::Building, TileFlags::Diseased, true);
        context.minimap_mut().push_icon(MinimapIcon::Alert, base_cell, OUTBREAK_ALERT_TINT, MINIMAP_ICON_DEFAULT_LIFETIME);
        risks::notify(
            RiskNoticeKind::Outbreak,
            format!("Sickness has broken out in a {}.", building.notice_name().to_lowercase()),
            MessageTarget::Building(building.kind_and_id(), base_cell),
        );
    }

    // Ends the house's outbreak, with no one left, its disease risk set to `disease`, on the
    // world step: the tile and the notice that tells how many died follow once the step's
    // commands run.
    fn end_outbreak(&mut self, cmds: &mut SimCmds, disease: f32) {
        debug_assert!(cmds.is_deferred(), "Queue the outbreak's end; end_outbreak_now applies it at once.");
        if !self.risks.has_outbreak() {
            return;
        }
        let deaths = self.risks.end_outbreak(disease);
        cmds.defer_building_update(self.kind_and_id(), move |context, building| {
            Self::show_outbreak_over(context, building, deaths);
        });
    }

    // As end_outbreak, with the tile changed at once.
    fn end_outbreak_now(&mut self, context: &SimContextMut, disease: f32) {
        if !self.risks.has_outbreak() {
            return;
        }
        let deaths = self.risks.end_outbreak(disease);
        Self::show_outbreak_over(context, self, deaths);
    }

    fn show_outbreak_over(context: &SimContextMut, building: &mut Building, deaths: u32) {
        let base_cell = building.base_cell();
        context.tile_map_mut().set_tile_flags(base_cell, TileKind::Building, TileFlags::Diseased, false);
        context.minimap_mut().resolve_alerts(base_cell);
        let name = building.notice_name().to_lowercase();
        let text = match deaths {
            0 => format!("The sickness at the {name} is over."),
            1 => format!("The sickness at the {name} is over. 1 person died."),
            _ => format!("The sickness at the {name} is over. {deaths} people died."),
        };
        risks::notify(RiskNoticeKind::OutbreakOver, text, MessageTarget::Building(building.kind_and_id(), base_cell));
    }

    // A medic's visit cures the house: no more deaths, and no disease risk. Runs with the
    // step's commands, so the tile map takes the change at once.
    fn cure_outbreak(&mut self, context: &SimContextMut) {
        debug_assert!(self.risks.has_outbreak());
        self.end_outbreak_now(context, 0.0);
    }

    // Whether the building can catch fire now: finished, not burning or about to be destroyed,
    // with a fire rate in its config.
    pub fn can_catch_fire(&self) -> bool {
        !self.is_under_construction()
            && !self.risks.is_burning()
            && !self.risks.is_doomed()
            && self.configs().risk_rates().fire > 0.0
    }

    // Whether the building can collapse now: finished, not burning or about to be destroyed,
    // with a collapse rate in its config.
    pub fn can_collapse(&self) -> bool {
        !self.is_under_construction()
            && !self.risks.is_burning()
            && !self.risks.is_doomed()
            && self.configs().risk_rates().collapse > 0.0
    }

    // Sets the building on fire, on the world step: its tile shows the fire once the step's
    // commands run. Returns false if it can't catch fire.
    pub fn ignite(&mut self, cmds: &mut SimCmds) -> bool {
        debug_assert!(cmds.is_deferred(), "Queue the fire's tile change; ignite_now applies it at once.");
        if !self.begin_fire() {
            return false;
        }
        cmds.defer_building_update(self.kind_and_id(), Self::show_fire);
        true
    }

    // As ignite, with the tile changed at once (the developer inspector, automation).
    pub fn ignite_now(&mut self, context: &SimContextMut) -> bool {
        if !self.begin_fire() {
            return false;
        }
        Self::show_fire(context, self);
        true
    }

    fn begin_fire(&mut self) -> bool {
        if !self.can_catch_fire() {
            return false;
        }
        self.risks.start_burning(GameConfigs::get().sim.risks.burn_secs);
        true
    }

    fn show_fire(context: &SimContextMut, building: &mut Building) {
        let base_cell = building.base_cell();
        context.tile_map_mut().set_tile_flags(base_cell, TileKind::Building, TileFlags::Burning, true);
        context.minimap_mut().push_icon(MinimapIcon::Alert, base_cell, FIRE_ALERT_TINT, MINIMAP_ICON_DEFAULT_LIFETIME);
        risks::notify(
            RiskNoticeKind::Fire,
            format!("Fire! The {} is burning.", building.notice_name().to_lowercase()),
            MessageTarget::Building(building.kind_and_id(), base_cell),
        );
    }

    // A fire watcher's visit puts the fire out: the building works again, unharmed, with no
    // fire risk. Runs with the step's commands, so the tile map takes the change at once.
    fn put_out_fire(&mut self, context: &SimContextMut) {
        debug_assert!(self.risks.is_burning());
        self.risks.put_out();

        let base_cell = self.base_cell();
        context.tile_map_mut().set_tile_flags(base_cell, TileKind::Building, TileFlags::Burning, false);
        context.minimap_mut().resolve_alerts(base_cell);
        risks::notify(
            RiskNoticeKind::FireOut,
            format!("The fire at the {} is out.", self.notice_name().to_lowercase()),
            MessageTarget::Building(self.kind_and_id(), base_cell),
        );
    }

    // Queues the building's collapse, which leaves rubble at the end of the step (see
    // destruction). Needs deferred `cmds`: it despawns the building. Returns false if it can't
    // collapse.
    pub fn collapse(&mut self, cmds: &mut SimCmds) -> bool {
        debug_assert!(cmds.is_deferred(), "A collapse despawns the building; queue it.");
        if !self.can_collapse() {
            return false;
        }
        self.risks.set_doomed();
        cmds.destroy_building(self.kind_and_id(), Destruction::Collapsed);
        true
    }

    // The building's name in notices: "House" for any house, its own otherwise.
    pub fn notice_name(&self) -> &'static str {
        if self.is(BuildingKind::House) { "House" } else { self.name() }
    }

    // ----------------------
    // Utilities:
    // ----------------------

    #[inline]
    pub fn new_context<'game>(&self, sim_ctx: &'game SimContext) -> BuildingContext<'game> {
        BuildingContext::new(
            self.map_cells,
            self.id,
            self.kind,
            self.archetype_kind(),
            self.road_link(),
            self.risks.has_outbreak(),
            sim_ctx,
        )
    }

    #[inline]
    pub fn new_context_mut<'game>(&self, sim_ctx: &'game SimContextMut) -> BuildingContextMut<'game> {
        BuildingContextMut { base: self.new_context(sim_ctx), sim_ctx }
    }

    #[inline]
    pub(crate) fn archetype(&self) -> &BuildingArchetype {
        self.archetype.as_ref().unwrap()
    }

    #[inline]
    pub(crate) fn archetype_mut(&mut self) -> &mut BuildingArchetype {
        self.archetype.as_mut().unwrap()
    }

    building_type_casts! { producer, ProducerBuilding } // as_producer()
    building_type_casts! { storage,  StorageBuilding  } // as_storage()
    building_type_casts! { service,  ServiceBuilding  } // as_service()
    building_type_casts! { house,    HouseBuilding    } // as_house()

    #[inline]
    pub fn name(&self) -> &'static str {
        self.archetype().name()
    }

    #[inline]
    pub fn configs(&self) -> &dyn BuildingConfig {
        self.archetype().configs()
    }

    #[inline]
    pub fn debug_options(&mut self) -> &mut dyn GameObjectDebugOptions {
        self.archetype_mut().debug_options()
    }

    #[inline]
    pub fn cell_range(&self) -> CellRange {
        self.map_cells
    }

    // Whether `other` is within `radius` cells of this building: from its footprint's nearest
    // cell, as the crow flies along the grid (the larger of the two axes' gaps). Roughly a
    // service's reach, without a path search: the inspector's "in reach", a patron's coverage.
    pub fn is_within_reach_of(&self, other: &Building, radius: i32) -> bool {
        footprints_within_reach(self.map_cells, other.map_cells, radius)
    }

    #[inline]
    pub fn base_cell(&self) -> Cell {
        self.map_cells.start
    }

    #[inline]
    pub fn kind_and_id(&self) -> BuildingKindAndId {
        BuildingKindAndId { kind: self.kind, id: self.id }
    }

    #[inline]
    pub fn tile_info(&self) -> BuildingTileInfo {
        BuildingTileInfo {
            road_link: self.road_link().unwrap_or_default(), // We may or may not be connected to a road.
            base_cell: self.base_cell(),
        }
    }

    #[inline]
    pub fn is(&self, kinds: BuildingKind) -> bool {
        self.kind.intersects(kinds)
    }

    #[inline]
    pub fn kind(&self) -> BuildingKind {
        self.kind
    }

    #[inline]
    pub fn archetype_kind(&self) -> BuildingArchetypeKind {
        self.archetype().discriminant()
    }

    #[inline]
    pub fn is_operational(&self) -> bool {
        !self.is_under_construction() && !self.risks.is_burning() && self.archetype().is_operational()
    }

    #[inline]
    pub fn is_production_halted(&self) -> bool {
        self.archetype().is_production_halted()
    }

    #[inline]
    pub fn has_min_required_resources(&self) -> bool {
        self.archetype().has_min_required_resources()
    }

    #[inline]
    pub fn has_min_required_workers(&self) -> bool {
        self.archetype().has_min_required_workers()
    }

    pub fn visited_by(&mut self, unit: &mut Unit, context: &SimContextMut) -> BuildingVisitResult {
        debug_assert!(self.is_spawned());
        if self.is_under_construction() || self.risks.is_doomed() {
            return BuildingVisitResult::Refused;
        }

        let reset = risks::risk_reset_by(unit, context);

        // A burning building takes no one but a fire watcher, who puts the fire out.
        if self.risks.is_burning() {
            if reset == Some(RiskKind::Fire) {
                self.put_out_fire(context);
                return BuildingVisitResult::Accepted;
            }
            return BuildingVisitResult::Refused;
        }

        // A medic's visit cures a sick house.
        if self.risks.has_outbreak() && reset == Some(RiskKind::Disease) {
            self.cure_outbreak(context);
            return BuildingVisitResult::Accepted;
        }

        // A fire watcher, a builder or a medic resets a risk, whatever the building is.
        if let Some(kind) = reset {
            self.risks.reset(kind);
            return BuildingVisitResult::Accepted;
        }
        // A monument's site takes its materials' loads (crate::monuments).
        if self.kind() == BuildingKind::Monument {
            return crate::monuments::visited_by(self.base_cell(), unit, context);
        }
        let context = self.new_context_mut(context);
        self.archetype_mut().visited_by(unit, &context)
    }

    pub fn teleport(&mut self, tile_map: &mut TileMap, destination_cell: Cell) -> bool {
        debug_assert!(self.is_spawned());
        if self.base_cell() == destination_cell {
            return true;
        }

        if tile_map.try_move_tile(self.base_cell(), destination_cell, TileMapLayerKind::Objects) {
            let tile = tile_map.find_tile_mut(destination_cell, TileKind::Building).unwrap();

            debug_assert!(tile.base_cell() == destination_cell);
            self.map_cells = tile.cell_range();
            self.risks.refresh_jitter(destination_cell, self.kind, &GameConfigs::get().sim.risks);
            return true;
        }

        false
    }

    // A random variation of its tile: for a tile whose variations the player picks (a shrine's
    // patron), one of those offered in the game's realm.
    pub fn set_random_variation(&self, context: &SimContextMut) {
        let context = self.new_context_mut(context);
        context.set_random_building_variation();
    }

    // The variation of its tile at `index` (a variation picked in the build palette).
    pub fn set_variation(&self, context: &SimContextMut, index: usize) {
        let context = self.new_context_mut(context);
        context.find_tile_mut().set_variation_index(index);
    }

    #[inline]
    fn find_tile<'game>(&self, context: &'game SimContext) -> &'game Tile {
        context
            .find_tile(self.base_cell(), TileKind::Building)
            .expect("Building should have an associated Tile in the TileMap!")
    }

    #[inline]
    fn find_tile_mut<'game>(&self, context: &'game SimContextMut) -> &'game mut Tile {
        context
            .find_tile_mut(self.base_cell(), TileKind::Building)
            .expect("Building should have an associated Tile in the TileMap!")
    }

    // ----------------------
    // Building Resources:
    // ----------------------

    #[inline]
    pub fn available_resources(&self, kind: ResourceKind) -> u32 {
        debug_assert!(kind.is_single_resource());
        debug_assert!(self.is_spawned());
        if self.is_under_construction() || self.risks.is_burning() {
            return 0;
        }
        self.archetype().available_resources(kind)
    }

    #[inline]
    pub fn receivable_resources(&self, kind: ResourceKind) -> u32 {
        debug_assert!(kind.is_single_resource());
        debug_assert!(self.is_spawned());
        if self.is_under_construction() || self.risks.is_burning() {
            return 0;
        }
        self.archetype().receivable_resources(kind)
    }

    #[inline]
    pub fn receive_resources(&mut self, kind: ResourceKind, count: u32) -> u32 {
        debug_assert!(kind.is_single_resource());
        debug_assert!(self.is_spawned());
        if self.is_under_construction() || self.risks.is_burning() {
            return 0;
        }
        self.archetype_mut().receive_resources(kind, count)
    }

    #[inline]
    pub fn remove_resources(&mut self, kind: ResourceKind, count: u32) -> u32 {
        debug_assert!(kind.is_single_resource());
        debug_assert!(self.is_spawned());
        if self.is_under_construction() || self.risks.is_burning() {
            return 0;
        }
        self.archetype_mut().remove_resources(kind, count)
    }

    #[inline]
    pub fn stock(&self) -> ArrayVec<StockItem, RESOURCE_KIND_COUNT> {
        self.archetype().stock()
    }

    // ----------------------
    // Patrol/Runner Units:
    // ----------------------

    #[inline]
    pub fn active_patrol(&mut self) -> Option<&mut Patrol> {
        self.archetype_mut().active_patrol()
    }

    #[inline]
    pub fn active_runner(&mut self) -> Option<&mut Runner> {
        self.archetype_mut().active_runner()
    }

    #[inline]
    pub fn active_harvester(&mut self) -> Option<&mut Harvester> {
        self.archetype_mut().active_harvester()
    }

    // ----------------------
    // Population:
    // ----------------------

    #[inline]
    pub fn population(&self) -> Option<Population> {
        self.archetype().population()
    }

    #[inline]
    pub fn population_count(&self) -> u32 {
        self.archetype().population().map_or(0, |population| population.count())
    }

    #[inline]
    pub fn population_is_maxed(&self) -> bool {
        self.archetype().population().is_none_or(|population| population.is_max())
    }

    #[inline]
    pub fn add_population(&mut self, cmds: &mut SimCmds, context: &SimContext, count: u32) -> u32 {
        debug_assert!(self.is_spawned());
        if self.is_under_construction() {
            return 0; // Residents move in when it's built.
        }
        let context = self.new_context(context);
        self.archetype_mut().add_population(cmds, &context, count)
    }

    #[inline]
    pub fn remove_population(&mut self, cmds: &mut SimCmds, context: &SimContext, count: u32) -> u32 {
        debug_assert!(self.is_spawned());
        let context = self.new_context(context);
        self.archetype_mut().remove_population(cmds, &context, count)
    }

    #[inline]
    pub(crate) fn remove_all_population(&mut self, cmds: &mut SimCmds, context: &SimContext) {
        self.remove_population(cmds, context, self.population_count());
    }

    // ----------------------
    // Workers:
    // ----------------------

    #[inline]
    pub fn workers(&self) -> Option<&Workers> {
        self.archetype().workers()
    }

    #[inline]
    pub fn workers_count(&self) -> u32 {
        self.archetype().workers().map_or(0, |workers| workers.count())
    }

    #[inline]
    pub fn workers_is_maxed(&self) -> bool {
        self.archetype().workers().is_none_or(|workers| workers.is_max())
    }

    // These return the amount added/removed, which can be <= the `count` parameter.
    pub fn add_workers(&mut self, count: u32, source: BuildingKindAndId) -> u32 {
        debug_assert!(self.is_spawned());
        let mut workers_added = 0;
        if count != 0 && !self.workers_is_maxed() {
            if let Some(workers) = self.archetype_mut().workers_mut() {
                workers_added = workers.add(count, source);
            }

            if workers_added != 0 {
                debug_popup_msg_color!(self.archetype_mut().debug_options(), Color::cyan(), "+{workers_added} workers");
            }
        }
        workers_added
    }

    pub fn remove_workers(&mut self, count: u32, source: BuildingKindAndId) -> u32 {
        debug_assert!(self.is_spawned());
        let mut workers_removed = 0;
        if count != 0 && self.workers_count() != 0 {
            if let Some(workers) = self.archetype_mut().workers_mut() {
                workers_removed = workers.remove(count, source);
            }

            if workers_removed != 0 {
                debug_popup_msg_color!(self.archetype_mut().debug_options(), Color::magenta(), "-{workers_removed} workers");
            }
        }
        workers_removed
    }

    pub(crate) fn remove_all_workers(&mut self, context: &SimContextMut) {
        if let Some(workers) = self.archetype().workers() {
            if let Some(employer) = workers.as_employer() {
                employer.for_each_employee_household(context.world_mut(), |household, employee_count| {
                    // Put worker back into the house's worker pool.
                    household.add_workers(employee_count, self.kind_and_id());
                    true
                });
            } else if let Some(household) = workers.as_household_worker_pool() {
                household.for_each_employer(context.world_mut(), |employer, employed_count| {
                    // Tell employer workers are no longer available from this household.
                    employer.remove_workers(employed_count, self.kind_and_id());
                    true
                });
            } else {
                panic!("Unhandled Workers kind!");
            }
        }

        if let Some(workers) = self.archetype_mut().workers_mut() {
            workers.clear();
        }
    }

    // The labour allocation's result for an employer (crate::labour): how many workers each house
    // sends. Returns whether anything changed.
    pub(crate) fn assign_employees(&mut self, households: BTreeMap<BuildingId, u32>) -> bool {
        let before = self.workers_count();
        let changed = self
            .archetype_mut()
            .workers_mut()
            .and_then(|workers| workers.as_employer_mut())
            .is_some_and(|employer| employer.assign(households));
        let after = self.workers_count();
        if after > before {
            debug_popup_msg_color!(self.archetype_mut().debug_options(), Color::cyan(), "+{} workers", after - before);
        } else if after < before {
            debug_popup_msg_color!(self.archetype_mut().debug_options(), Color::magenta(), "-{} workers", before - after);
        }
        changed
    }

    // And for a house: who employs how many of its workers.
    pub(crate) fn assign_employers(&mut self, employers: BTreeMap<BuildingKindAndId, u32>) -> bool {
        self.archetype_mut()
            .workers_mut()
            .and_then(|workers| workers.as_household_worker_pool_mut())
            .is_some_and(|pool| pool.assign(employers))
    }

    // ----------------------
    // Pause work:
    // ----------------------

    #[inline]
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    // Use labour::set_paused, which lets its workers go and hands them out again at once.
    #[inline]
    pub(crate) fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    // Whether the building takes workers (its Pause work): a finished workplace with jobs.
    pub fn has_jobs(&self) -> bool {
        self.workers().and_then(|workers| workers.as_employer()).is_some_and(|employer| employer.max_employees() > 0)
    }

    // ----------------------
    // Building Road Link:
    // ----------------------

    #[inline]
    pub fn is_linked_to_road(&self) -> bool {
        self.road_link().is_some()
    }

    #[inline]
    pub fn road_link(&self) -> Option<Cell> {
        debug_assert!(self.is_spawned());
        if self.road_link.is_valid() { Some(self.road_link) } else { None }
    }

    pub fn is_showing_road_link_debug(&self, context: &SimContext) -> bool {
        if let Some(road_link_tile) = self.find_road_link_tile(context) {
            return road_link_tile.has_flags(TileFlags::DrawDebugBounds);
        }
        false
    }

    pub fn set_show_road_link_debug(&self, context: &SimContextMut, show: bool) {
        if let Some(road_link) = self.road_link() {
            context.tile_map_mut().set_tile_flags(road_link, TileKind::Terrain, TileFlags::DrawDebugBounds, show);
        }
    }

    fn find_road_link_tile<'game>(&self, context: &'game SimContext) -> Option<&'game Tile> {
        if let Some(road_link) = self.road_link() {
            return context.find_tile(road_link, TileKind::Terrain);
        }
        None
    }

    // Refreshes the cached road link cell on the world step: the road link tiles' flags change
    // once the step's commands run.
    fn update_road_link(&mut self, cmds: &mut SimCmds, context: &SimContext) {
        if let Some((new_road_link, prev_road_link)) = self.refresh_road_link(context) {
            cmds.defer_building_update(self.kind_and_id(), move |context, _| {
                Self::set_road_link_tile_flags(context.tile_map_mut(), new_road_link, prev_road_link);
            });
        }
    }

    // As update_road_link, with the flags changed at once (spawning runs inside a command).
    fn update_road_link_now(&mut self, context: &SimContextMut) {
        if let Some((new_road_link, prev_road_link)) = self.refresh_road_link(context) {
            Self::set_road_link_tile_flags(context.tile_map_mut(), new_road_link, prev_road_link);
        }
    }

    // Looks the road link up again. Returns the new and the previous one if connected to a road.
    fn refresh_road_link(&mut self, context: &SimContext) -> Option<(Cell, Cell)> {
        if let Some(new_road_link) = context.find_nearest_road_link(self.cell_range()) {
            debug_assert!(new_road_link.is_valid());
            let prev_road_link = self.road_link;
            self.road_link = new_road_link;
            Some((new_road_link, prev_road_link))
        } else {
            // Building not connected to a road.
            self.road_link = Cell::invalid();
            None
        }
    }

    fn set_road_link_tile_flags(tile_map: &mut TileMap, new_road_link: Cell, prev_road_link: Cell) {
        if new_road_link != prev_road_link && prev_road_link.is_valid() {
            // Clear previous underlying tile flag:
            tile_map.set_tile_flags(prev_road_link, TileKind::Terrain, TileFlags::BuildingRoadLink, false);
        }

        // Set new underlying tile flag:
        tile_map.set_tile_flags(new_road_link, TileKind::Terrain, TileFlags::BuildingRoadLink, true);
    }

    fn clear_road_link(&mut self, tile_map: &mut TileMap) {
        if self.road_link.is_valid() {
            tile_map.set_tile_flags(self.road_link, TileKind::Terrain, TileFlags::BuildingRoadLink, false);
        }
        self.road_link = Cell::invalid();
    }

    // ----------------------
    // Callbacks:
    // ----------------------

    pub fn register_callbacks() {
        ProducerBuilding::register_callbacks();
        StorageBuilding::register_callbacks();
        ServiceBuilding::register_callbacks();
        HouseBuilding::register_callbacks();
    }
}

// ----------------------------------------------
// Building Archetypes
// ----------------------------------------------
// Population Building (AKA House/Household):
// - Consumes resources (water, food, goods, etc).
// - Needs access to certain services in the neighborhood.
// - Adds a population number (workers).
// - Pays tax (income).
// - Can evolve/expand (more population capacity).
// - Only evolves if it has required resources and services.
//
// Producer Building:
// - Produces a resource/consumer good (farm, fishing wharf, factory) or raw material (mine, lumberyard).
// - Uses workers (min, max workers needed). Production output depends on number of workers.
// - May need other raw materials to function (factory needs wood, metal, etc).
// - Needs Storage Buildings to store production.
//
// Storage Building:
// - Stores production from Producer Buildings (granary, storage yard).
// - Uses workers (min, max workers needed).
//
// Service Building:
// - Uses workers (min, max workers needed).
// - May consume resources (food, goods, etc) from storage (e.g.: a Market).
// - Provides services to neighborhood.
#[enum_dispatch]
#[derive(Clone, EnumDiscriminants, Serialize, Deserialize)]
#[strum_discriminants(
    repr(u32),
    name(BuildingArchetypeKind),
    derive(Display, EnumCount, EnumIter, PartialOrd, Ord, Serialize, Deserialize)
)]
#[allow(clippy::enum_variant_names)]
pub enum BuildingArchetype {
    ProducerBuilding(ProducerBuilding),
    StorageBuilding(StorageBuilding),
    ServiceBuilding(ServiceBuilding),
    HouseBuilding(HouseBuilding),
}

pub const BUILDING_ARCHETYPE_COUNT: usize = BuildingArchetypeKind::COUNT;

// ----------------------------------------------
// BuildingBehavior
// ----------------------------------------------

// Common behavior for all Building archetypes.
#[enum_dispatch(BuildingArchetype)]
pub(crate) trait BuildingBehavior {
    // ----------------------
    // World Callbacks:
    // ----------------------

    fn name(&self) -> &'static str;
    fn configs(&self) -> &dyn BuildingConfig;

    fn spawned(&mut self, _context: &BuildingContextMut) {}
    fn despawned(&mut self, _context: &BuildingContextMut);

    fn update(&mut self, cmds: &mut SimCmds, context: &BuildingContext);
    fn visited_by(&mut self, _unit: &mut Unit, _context: &BuildingContextMut) -> BuildingVisitResult {
        BuildingVisitResult::Refused
    }

    fn pre_save(&mut self, cmds: &mut SimCmds);
    fn post_save(&mut self);
    fn post_load(&mut self, context: &mut PostLoadContext, kind: BuildingKind, tile: &Tile);

    // ----------------------
    // Resources/Stock:
    // ----------------------

    fn has_stock(&self) -> bool;
    fn is_stock_full(&self) -> bool;
    fn stock(&self) -> ArrayVec<StockItem, RESOURCE_KIND_COUNT>;

    fn has_min_required_resources(&self) -> bool {
        true
    }

    fn is_production_halted(&self) -> bool {
        false
    }

    // How many resources of this kind do we currently hold?
    fn available_resources(&self, kind: ResourceKind) -> u32;

    // How many resources of this kind can we receive?
    fn receivable_resources(&self, kind: ResourceKind) -> u32;

    // Receive resources. Returns number of resources it was able
    // to accommodate, which can be less or equal to `count`.
    fn receive_resources(&mut self, kind: ResourceKind, count: u32) -> u32;

    // Tries to relinquish up to `count` resources. Returns the number of
    // resources it was able to relinquish, which can be less or equal to `count`.
    fn remove_resources(&mut self, kind: ResourceKind, count: u32) -> u32;

    // Add to the world resource counts.
    fn tally(&self, stats: &mut WorldStats, kind: BuildingKind);

    // ----------------------
    // Patrol/Runner Units:
    // ----------------------

    fn active_patrol(&mut self) -> Option<&mut Patrol> {
        None
    }

    fn active_runner(&mut self) -> Option<&mut Runner> {
        None
    }

    fn active_harvester(&mut self) -> Option<&mut Harvester> {
        None
    }

    // ----------------------
    // Population:
    // ----------------------

    fn population(&self) -> Option<Population> {
        None
    }

    // These return the amount added/removed, which can be <= the `count` parameter.
    fn add_population(&mut self, _cmds: &mut SimCmds, _context: &BuildingContext, _count: u32) -> u32 {
        0
    }

    fn remove_population(&mut self, _cmds: &mut SimCmds, _context: &BuildingContext, _count: u32) -> u32 {
        0
    }

    // ----------------------
    // Workers:
    // ----------------------

    fn workers(&self) -> Option<&Workers> {
        None
    }

    fn workers_mut(&mut self) -> Option<&mut Workers> {
        None
    }

    fn is_operational(&self) -> bool {
        self.has_min_required_workers() && self.has_min_required_resources()
    }

    fn has_min_required_workers(&self) -> bool {
        true
    }

    // ----------------------
    // Undo/Redo:
    // ----------------------

    fn undo_redo_record(&self) -> Option<Box<dyn GameObjectSavedState>> {
        None
    }

    fn undo_redo_apply(&mut self, _state: &dyn GameObjectSavedState) {}

    // ----------------------
    // Debug:
    // ----------------------

    fn debug_options(&mut self) -> &mut dyn GameObjectDebugOptions;
    fn draw_debug_ui(&mut self, cmds: &mut SimCmds, context: &BuildingContextMut, ui_sys: &UiSystem);
}

// ----------------------------------------------
// BuildingKindAndId / BuildingTileInfo
// ----------------------------------------------

// Ord gives maps keyed by building a stable iteration order (see sim/resources.rs).
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BuildingKindAndId {
    pub kind: BuildingKind,
    pub id: BuildingId,
}

#[derive(Copy, Clone, Serialize, Deserialize)]
pub struct BuildingTileInfo {
    pub road_link: Cell,
    pub base_cell: Cell,
}

impl BuildingKindAndId {
    #[inline]
    pub fn is_valid(&self) -> bool {
        !self.kind.is_empty() && self.id.is_valid()
    }
}

impl BuildingTileInfo {
    #[inline]
    pub fn is_valid(&self) -> bool {
        self.road_link.is_valid() && self.base_cell.is_valid()
    }
}

// ----------------------------------------------
// BuildingContext / BuildingContextMut
// ----------------------------------------------

// What a building archetype sees of itself and the game. BuildingContext is read-only (the
// archetype's update, on the world step); BuildingContextMut adds the mutable SimContext, for
// spawning, despawning, visits and the debug UI. It derefs to BuildingContext, whose read-only
// `sim_ctx` its own `sim_ctx` shadows.

pub struct BuildingContext<'game> {
    map_cells: Mutable<CellRange>, // Can be updated during a house upgrade if the building tile changes.
    pub id: BuildingId,
    pub kind: BuildingKind,
    pub archetype_kind: BuildingArchetypeKind,
    pub road_link: Option<Cell>,
    // The house is sick (building::risks): it takes in no one, grows no population and doesn't
    // renovate or upgrade.
    pub has_outbreak: bool,
    pub sim_ctx: &'game SimContext<'game>,
}

pub struct BuildingContextMut<'game> {
    base: BuildingContext<'game>,
    pub sim_ctx: &'game SimContextMut<'game>,
}

impl<'game> std::ops::Deref for BuildingContextMut<'game> {
    type Target = BuildingContext<'game>;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        &self.base
    }
}

impl BuildingContextMut<'_> {
    #[inline]
    pub fn find_tile_mut(&self) -> &mut Tile {
        self.sim_ctx
            .find_tile_mut(self.base_cell(), TileKind::Building)
            .expect("Building should have an associated Tile in the TileMap!")
    }

    pub fn set_random_building_variation(&self) {
        let realm = self.sim_ctx.realm();
        let tile = self.find_tile_mut();
        let tile_def = tile.tile_def();
        if tile_def.pick_variation {
            let offered = tile_def.offered_variations(realm);
            if !offered.is_empty() {
                // One offered: no draw from the RNG.
                let pick = if offered.len() == 1 {
                    offered[0]
                } else {
                    offered[self.sim_ctx.rng_mut().random_range(0..offered.len())]
                };
                tile.set_variation_index(pick);
                return;
            }
        }
        tile.set_random_variation_index(self.sim_ctx.rng_mut());
    }
}

impl<'game> BuildingContext<'game> {
    #[inline]
    fn new(
        map_cells: CellRange,
        id: BuildingId,
        kind: BuildingKind,
        archetype_kind: BuildingArchetypeKind,
        road_link: Option<Cell>,
        has_outbreak: bool,
        sim_ctx: &'game SimContext<'game>,
    ) -> Self {
        Self { map_cells: Mutable::new(map_cells), id, kind, archetype_kind, road_link, has_outbreak, sim_ctx }
    }

    #[inline]
    fn update_cell_range(&self, new_cell_range: CellRange) {
        self.map_cells.replace(new_cell_range);
    }

    #[inline]
    pub fn base_cell(&self) -> Cell {
        self.map_cells.start
    }

    #[inline]
    pub fn cell_range(&self) -> CellRange {
        *self.map_cells
    }

    #[inline]
    pub fn kind_and_id(&self) -> BuildingKindAndId {
        BuildingKindAndId { kind: self.kind, id: self.id }
    }

    #[inline]
    pub fn tile_info(&self) -> BuildingTileInfo {
        BuildingTileInfo {
            road_link: self.road_link.unwrap_or_default(), // We may or may not be connected to a road.
            base_cell: self.base_cell(),
        }
    }

    #[inline]
    pub fn is_linked_to_road(&self) -> bool {
        self.road_link.is_some()
    }

    #[inline]
    pub fn debug_name(&self) -> &'static str {
        if cfg!(debug_assertions)
            && let Some(building) = self.sim_ctx.find_building(self.kind, self.id)
        {
            return building.name();
        }
        "<unavailable>"
    }

    #[inline]
    pub fn find_tile_def(&self, tile_name_hash: StringHash) -> Option<&'static TileDef> {
        self.sim_ctx.find_tile_def(TileMapLayerKind::Objects, OBJECTS_BUILDINGS_CATEGORY.hash, tile_name_hash)
    }

    #[inline]
    pub fn find_tile(&self) -> &Tile {
        self.sim_ctx
            .find_tile(self.base_cell(), TileKind::Building)
            .expect("Building should have an associated Tile in the TileMap!")
    }

    #[inline]
    pub fn has_access_to_service(&self, service_kind: ServiceKind) -> bool {
        debug_assert!(service_kind.is_single_building());
        debug_assert!(service_kind.archetype_kind() == BuildingArchetypeKind::ServiceBuilding);

        if let Some(road_link) = self.road_link {
            let config = BuildingConfigs::get().find_service_config(service_kind);
            return self.sim_ctx.is_near_building(
                road_link,
                service_kind,
                config.requires_road_access,
                config.effect_radius,
            );
        }

        false
    }

    // Road link if valid, any unobstructed surrounding cell otherwise.
    pub fn road_link_or_building_access_tile(&self) -> Cell {
        if let Some(road_link) = self.road_link
            && road_link.is_valid()
        {
            return road_link;
        }

        let tile_map = self.sim_ctx.tile_map();
        let mut access_cell = Cell::invalid();

        pathfind::for_each_surrounding_cell(self.cell_range(), |cell| {
            // Take any surrounding cell that is not obstructed by another object.
            if tile_map.try_tile_from_layer(cell, TileMapLayerKind::Objects).is_none() {
                access_cell = cell;
                return false;
            }
            true
        });

        access_cell
    }
}

// ----------------------------------------------
// BuildingStock
// ----------------------------------------------

#[derive(Clone, Serialize, Deserialize)]
pub struct BuildingStock {
    pub(crate) resources: ResourceStock,
    #[serde(with = "per_kind_map")] // Saved by name: { "Rice": 5 }.
    pub(crate) capacities: [u8; RESOURCE_KIND_COUNT],
}

impl BuildingStock {
    fn with_accepted_list_and_capacity(accepted_resources: &ResourceKinds, capacity: u32) -> Self {
        let mut stock =
            Self { resources: ResourceStock::with_accepted_list(accepted_resources), capacities: [0; RESOURCE_KIND_COUNT] };
        stock.update_capacities(capacity);
        stock
    }

    fn with_accepted_kinds_and_capacity(accepted_kinds: ResourceKind, capacity: u32) -> Self {
        let mut stock =
            Self { resources: ResourceStock::with_accepted_kinds(accepted_kinds), capacities: [0; RESOURCE_KIND_COUNT] };
        stock.update_capacities(capacity);
        stock
    }

    fn available_resources(&self, kind: ResourceKind) -> u32 {
        debug_assert!(kind.is_single_resource());
        self.resources.count(kind)
    }

    fn receivable_resources(&self, kind: ResourceKind) -> u32 {
        debug_assert!(kind.is_single_resource());
        if let Some((index, item)) = self.resources.find(kind) {
            debug_assert!(item.count <= self.capacity_at(index), "{item}");
            return self.capacity_at(index) - item.count;
        }
        0
    }

    fn receive_resources(&mut self, kind: ResourceKind, count: u32) -> u32 {
        debug_assert!(kind.is_single_resource());
        if count != 0 {
            let capacity_left = self.receivable_resources(kind);
            if capacity_left != 0 {
                let add_count = count.min(capacity_left);
                self.resources.add(kind, add_count);
                return add_count;
            }
        }
        0
    }

    fn remove_resources(&mut self, kind: ResourceKind, count: u32) -> u32 {
        debug_assert!(kind.is_single_resource());
        if count != 0 {
            let available_count = self.available_resources(kind);
            if available_count != 0 {
                let remove_count = count.min(available_count);
                if self.resources.remove(kind, remove_count).is_some() {
                    return remove_count;
                }
            }
        }
        0
    }

    // After a load: accept what the owner's config accepts (plus any good still held) at its
    // capacity, so config changes reach saved buildings. Counts over the capacity are clamped.
    pub(crate) fn refresh_from_config(&mut self, accepted_kinds: ResourceKind, capacity: u32) {
        self.resources.set_accepted_kinds_keeping_held(accepted_kinds);
        self.update_capacities(capacity);
    }

    fn update_capacities(&mut self, capacity: u32) {
        let capacity_u8: u8 = capacity.try_into().expect("Stock capacity must be < 256");

        // Accepted goods only, so a save lists no capacities for goods the stock never takes.
        // Clamp any existing resources to the new capacity.
        self.capacities = [0; RESOURCE_KIND_COUNT];
        let capacities = &mut self.capacities;
        self.resources.for_each_mut(|index, item| {
            capacities[index] = capacity_u8;
            item.count = item.count.min(capacity);
        });
    }

    fn merge(&mut self, other: &BuildingStock) -> bool {
        let mut success = true;

        other.for_each(|index, item| {
            let received_count = self.receive_resources(item.kind, item.count);
            if received_count != item.count {
                log::error!(
                    "Stock merge exceeds max capacity for {}. Capacity: {}, trying to merge: {}, merged only: {}",
                    item.kind,
                    self.capacity_at(index),
                    item.count,
                    received_count
                );
                success = false;
            }
        });

        success
    }

    #[inline]
    fn has_any_of(&self, kinds: ResourceKind) -> bool {
        self.resources.has_any_of(kinds)
    }

    #[inline]
    fn capacity_for(&self, kind: ResourceKind) -> u32 {
        debug_assert!(kind.is_single_resource());
        if let Some((index, _)) = self.resources.find(kind) {
            return self.capacity_at(index);
        }
        0
    }

    #[inline]
    fn capacity_at(&self, index: usize) -> u32 {
        self.capacities[index] as u32
    }

    #[inline]
    fn accepts_any(&self) -> bool {
        self.resources.accepts_any()
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.resources.is_empty()
    }

    #[inline]
    fn is_full(&self) -> bool {
        let mut full_count = 0;
        self.resources.for_each(|index, item| {
            let item_capacity = self.capacities[index] as u32;
            if item.count >= item_capacity {
                full_count += 1;
            }
        });
        full_count == self.resources.accepted_count()
    }

    #[inline]
    pub(crate) fn clear(&mut self) {
        self.resources.clear();
    }

    #[inline]
    pub(crate) fn fill(&mut self) {
        self.resources.for_each_mut(|index, item| {
            item.count = self.capacities[index] as u32;
        });
    }

    #[inline]
    fn for_each<F>(&self, visitor_fn: F)
    where
        F: FnMut(usize, &StockItem),
    {
        self.resources.for_each(visitor_fn);
    }
}

// ----------------------------------------------
// Construction site tile flags
// ----------------------------------------------

// Shows the building at `base_cell` as a site at `stage` (0 to CONSTRUCTION_STAGES - 1), or as
// finished with None. The renderer only sees tiles, so the site's state reaches it this way.
pub(crate) fn set_construction_tile_flags(tile_map: &mut TileMap, base_cell: Cell, stage: Option<u8>) {
    let site_flags = TileFlags::UnderConstruction | TileFlags::ConstructionStage0 | TileFlags::ConstructionStage1;
    tile_map.set_tile_flags(base_cell, TileKind::Building, site_flags, false);

    if let Some(stage) = stage {
        debug_assert!(stage < CONSTRUCTION_STAGES);
        let mut flags = TileFlags::UnderConstruction;
        flags.set(TileFlags::ConstructionStage0, stage & 1 != 0);
        flags.set(TileFlags::ConstructionStage1, stage & 2 != 0);
        tile_map.set_tile_flags(base_cell, TileKind::Building, flags, true);
    }
}

// The drawn stage of a site's tile (see set_construction_tile_flags), None for anything else.
pub fn construction_stage_from_tile_flags(flags: TileFlags) -> Option<u8> {
    if !flags.intersects(TileFlags::UnderConstruction) {
        return None;
    }
    let low = u8::from(flags.intersects(TileFlags::ConstructionStage0));
    let high = u8::from(flags.intersects(TileFlags::ConstructionStage1));
    Some(low | (high << 1))
}

// Whether two footprints are within `radius` cells of each other, along the grid (the larger of
// the two axes' gaps between their nearest cells): Building::is_within_reach_of.
pub fn footprints_within_reach(a: CellRange, b: CellRange, radius: i32) -> bool {
    let dx = (b.start.x - a.end.x).max(a.start.x - b.end.x).max(0);
    let dy = (b.start.y - a.end.y).max(a.start.y - b.end.y).max(0);
    dx.max(dy) <= radius
}

#[cfg(test)]
mod tests {
    use super::*;

    // BuildingStock looks capacities up by the index its stock's visitors pass, which must be
    // the one capacity_for uses, even for goods that don't start ResourceKind's bit order.
    #[test]
    fn stock_visitors_index_capacities_by_kind() {
        let mut stock = BuildingStock::with_accepted_kinds_and_capacity(ResourceKind::Wood | ResourceKind::Bricks, 4);
        stock.capacities[ResourceKind::Bricks.index()] = 2;
        assert!(!stock.is_full());

        stock.fill();
        assert_eq!(stock.available_resources(ResourceKind::Wood), 4);
        assert_eq!(stock.available_resources(ResourceKind::Bricks), stock.capacity_for(ResourceKind::Bricks));
        assert_eq!(stock.available_resources(ResourceKind::Bricks), 2);
        assert!(stock.is_full());
    }

    #[test]
    fn stock_saves_capacities_by_name() {
        let stock = BuildingStock::with_accepted_kinds_and_capacity(ResourceKind::Wood | ResourceKind::Bricks, 4);
        let json = serde_json::to_value(&stock).unwrap();
        assert_eq!(json["capacities"], serde_json::json!({ "Wood": 4, "Bricks": 4 }));

        let loaded: BuildingStock = serde_json::from_value(json).unwrap();
        assert_eq!(loaded.capacity_for(ResourceKind::Bricks), 4);
    }

    // After a load a stock takes its config's goods and capacity, keeping what it holds.
    #[test]
    fn stock_refresh_from_config_keeps_held_goods() {
        let mut stock = BuildingStock::with_accepted_kinds_and_capacity(ResourceKind::Wood | ResourceKind::Bricks, 4);
        stock.receive_resources(ResourceKind::Bricks, 3);

        stock.refresh_from_config(ResourceKind::Wood | ResourceKind::Pottery, 2);
        assert_eq!(stock.capacity_for(ResourceKind::Pottery), 2);
        assert_eq!(stock.receivable_resources(ResourceKind::Pottery), 2);
        // Bricks are still held, so still accepted, clamped to the new capacity.
        assert_eq!(stock.available_resources(ResourceKind::Bricks), 2);
    }
}
