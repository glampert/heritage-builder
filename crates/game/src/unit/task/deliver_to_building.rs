use std::any::Any;

use common::callback::Callback;
use engine::{
    log,
    ui::{DrawDebugUi, UiSystem},
};
use proc_macros::DrawDebugUi;
use serde::{Deserialize, Serialize};

use super::{
    PathFindResult,
    UnitTask,
    UnitTaskContext,
    UnitTaskDeliveryCompletionCallback,
    UnitTaskId,
    UnitTaskOriginBuildingDebug,
    UnitTaskPool,
    UnitTaskState,
    UnitTaskTransition,
    find_delivery_candidate,
    invoke_completion_callback_deferred,
    invoke_completion_callback_immediate,
    visit_destination_deferred,
    with_task,
};
use crate::{
    building::{BuildingKind, BuildingKindAndId, BuildingTileInfo},
    pathfind::SearchResult,
    sim::{SimContextMut, resources::ResourceKind},
    unit::{Unit, navigation::UnitNavGoal},
};

// ----------------------------------------------
// UnitTaskDeliverToBuilding
// ----------------------------------------------

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnitTaskDeliverToBuildingState {
    // Walking to the building the load is for.
    #[default]
    MovingToTarget,

    // At it, waiting for the deferred visit to resolve.
    VisitingTarget,

    // Walking back to the origin with what the building didn't take.
    ReturningToOrigin,

    // At the origin, waiting for the deferred completion callback.
    DeliveringToOrigin,

    // Recovery: the origin is gone or unreachable, so the load goes to any store that takes it.
    RoutingSurplus,

    // At a recovery store, waiting for the deferred unload.
    UnloadingSurplus,

    // Terminal state.
    Done,
}

// Carries a load to one building and brings back what it doesn't take: a store's runner taking a
// monument's materials to its site (docs/plans/monuments.md, §3). Storage -> Monument.
//
// The building takes the load in its visit (crate::monuments::receive). Everything taken, the
// origin's completion callback runs at once and the unit's completion task (a despawn) follows.
// Anything left (the stage took less, the building is gone or out of reach), the unit walks home
// and the callback runs there, the origin taking the rest back; with no origin to go back to, a
// store that takes it does.
#[derive(Serialize, Deserialize)]
pub struct UnitTaskDeliverToBuilding {
    // Origin building info:
    pub origin_building: BuildingKindAndId,
    pub origin_building_tile: BuildingTileInfo,

    // The building the load is for:
    pub target_building: BuildingKindAndId,
    pub target_building_tile: BuildingTileInfo,

    // The load:
    pub resource_kind: ResourceKind,
    pub resource_count: u32,

    // Called on the origin building once the load is delivered, or the unit is back with what's
    // left of it. `|context, origin_building, runner_unit|`
    pub completion_callback: Callback<UnitTaskDeliveryCompletionCallback>,

    // Optional completion task to run after this task.
    pub completion_task: Option<UnitTaskId>,

    pub state: UnitTaskDeliverToBuildingState,

    // Outcome of a deferred visit (`VisitingTarget`, `UnloadingSurplus`).
    #[serde(skip)]
    pub visit_outcome: Option<bool>,

    // Set by the deferred completion callback; consumed by `DeliveringToOrigin`.
    #[serde(skip)]
    pub completion_callback_done: bool,
}

impl UnitTaskDeliverToBuilding {
    // Whether it's on its way to the building with its load, or there: what the building can still
    // count on receiving (crate::monuments::in_transit).
    #[inline]
    pub fn is_heading_to_target(&self) -> bool {
        matches!(self.state, UnitTaskDeliverToBuildingState::MovingToTarget | UnitTaskDeliverToBuildingState::VisitingTarget)
    }

    fn try_move_to(&mut self, ctx: &mut UnitTaskContext, kind_and_id: BuildingKindAndId, tile: BuildingTileInfo) -> bool {
        let sim_context = ctx.sim_context;
        if sim_context.find_building(kind_and_id.kind, kind_and_id.id).is_none() {
            return false;
        }
        let start = ctx.unit.cell();
        match sim_context.find_path(ctx.unit.traversable_node_kinds(), start, tile.road_link) {
            SearchResult::PathFound(path) => {
                let goal = UnitNavGoal::building(
                    self.origin_building.kind,
                    self.origin_building_tile.base_cell,
                    kind_and_id.kind,
                    tile,
                );
                ctx.unit.move_to_goal(path, goal);
                true
            }
            SearchResult::PathNotFound => false,
        }
    }

    // Schedules the deferred visit of the building the load is for.
    fn try_visit_target(&mut self, ctx: &mut UnitTaskContext) -> bool {
        visit_destination_deferred(ctx.unit, ctx.sim_cmds, ctx.sim_context, |context, _building, unit, _result| {
            with_task::<Self>(unit, context, |task, unit| {
                if unit.inventory_is_empty() && task.completion_callback.is_valid() {
                    // NOTE: Invoke callback immediately; we are already inside a deferred callback.
                    invoke_completion_callback_immediate(
                        unit,
                        context,
                        task.origin_building.kind,
                        task.origin_building.id,
                        task.completion_callback.get(),
                    );
                }
                task.visit_outcome = Some(unit.inventory_is_empty());
            });
        })
    }

    // Recovery: look for any store that will take what's left.
    fn try_route_surplus_to_storage(&mut self, ctx: &mut UnitTaskContext) -> bool {
        let Some(item) = ctx.unit.peek_inventory() else {
            return false;
        };
        let item_kind = item.kind;
        let start = ctx.unit.cell();
        let traversable_node_kinds = ctx.unit.traversable_node_kinds();
        let path_find_result = find_delivery_candidate(
            ctx.sim_context,
            self.origin_building.kind,
            start,
            traversable_node_kinds,
            BuildingKind::storage(),
            item_kind,
        );
        if let PathFindResult::Success { path, goal } = path_find_result {
            ctx.unit.move_to_goal(path, goal);
            true
        } else {
            false
        }
    }

    fn try_visit_for_surplus(&mut self, ctx: &mut UnitTaskContext) -> bool {
        visit_destination_deferred(ctx.unit, ctx.sim_cmds, ctx.sim_context, |context, _building, unit, _result| {
            with_task::<Self>(unit, context, |task, unit| {
                task.visit_outcome = Some(unit.inventory_is_empty());
            });
        })
    }

    // Schedules the deferred completion callback on the origin building.
    fn schedule_completion_callback(&mut self, ctx: &mut UnitTaskContext) -> bool {
        invoke_completion_callback_deferred(
            ctx.unit,
            ctx.sim_cmds,
            ctx.sim_context,
            self.origin_building.kind,
            self.origin_building.id,
            self.completion_callback.get(),
            |context, _building, unit| {
                with_task::<Self>(unit, context, |task, _unit| {
                    task.completion_callback_done = true;
                });
            },
        )
    }

    fn update_moving(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskDeliverToBuildingState> {
        if ctx.unit.goal().is_none() {
            if self.try_move_to(ctx, self.target_building, self.target_building_tile) {
                return UnitTaskTransition::Stay;
            }
            // The building is gone or out of reach: take the load home.
            return UnitTaskTransition::Goto(UnitTaskDeliverToBuildingState::ReturningToOrigin);
        }
        if !ctx.unit.has_reached_goal() {
            return UnitTaskTransition::Stay;
        }
        let scheduled = self.try_visit_target(ctx);
        ctx.unit.follow_path(None);
        if scheduled {
            UnitTaskTransition::Goto(UnitTaskDeliverToBuildingState::VisitingTarget)
        } else {
            UnitTaskTransition::Goto(UnitTaskDeliverToBuildingState::ReturningToOrigin)
        }
    }

    fn update_visiting(&mut self, _ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskDeliverToBuildingState> {
        match self.visit_outcome.take() {
            None => UnitTaskTransition::Stay,
            Some(true) => UnitTaskTransition::Goto(UnitTaskDeliverToBuildingState::Done),
            Some(false) => UnitTaskTransition::Goto(UnitTaskDeliverToBuildingState::ReturningToOrigin),
        }
    }

    fn update_returning(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskDeliverToBuildingState> {
        if ctx.unit.goal().is_none() {
            if self.try_move_to(ctx, self.origin_building, self.origin_building_tile) {
                return UnitTaskTransition::Stay;
            }
            log::info!(
                log::channel!("task"),
                "DeliverToBuilding: its origin is gone or unreachable; the rest goes to a store."
            );
            return UnitTaskTransition::Goto(UnitTaskDeliverToBuildingState::RoutingSurplus);
        }
        if !ctx.unit.has_reached_goal() {
            return UnitTaskTransition::Stay;
        }
        ctx.unit.follow_path(None);
        if self.completion_callback.is_valid() && self.schedule_completion_callback(ctx) {
            UnitTaskTransition::Goto(UnitTaskDeliverToBuildingState::DeliveringToOrigin)
        } else if !ctx.unit.inventory_is_empty() {
            UnitTaskTransition::Goto(UnitTaskDeliverToBuildingState::RoutingSurplus)
        } else {
            UnitTaskTransition::Goto(UnitTaskDeliverToBuildingState::Done)
        }
    }

    fn update_delivering(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskDeliverToBuildingState> {
        if !self.completion_callback_done {
            return UnitTaskTransition::Stay;
        }
        if ctx.unit.inventory_is_empty() {
            UnitTaskTransition::Goto(UnitTaskDeliverToBuildingState::Done)
        } else {
            UnitTaskTransition::Goto(UnitTaskDeliverToBuildingState::RoutingSurplus)
        }
    }

    fn update_routing_surplus(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskDeliverToBuildingState> {
        if ctx.unit.goal().is_none() {
            if self.try_route_surplus_to_storage(ctx) {
                return UnitTaskTransition::Stay;
            }
            if !ctx.unit.inventory_is_empty() {
                log::error!(log::channel!("task"), "DeliverToBuilding: no store takes what's left of the load.");
                ctx.unit.clear_inventory();
            }
            return UnitTaskTransition::Goto(UnitTaskDeliverToBuildingState::Done);
        }
        if !ctx.unit.has_reached_goal() {
            return UnitTaskTransition::Stay;
        }
        let scheduled = self.try_visit_for_surplus(ctx);
        ctx.unit.follow_path(None);
        if scheduled {
            UnitTaskTransition::Goto(UnitTaskDeliverToBuildingState::UnloadingSurplus)
        } else {
            UnitTaskTransition::Goto(UnitTaskDeliverToBuildingState::RoutingSurplus)
        }
    }

    fn update_unloading_surplus(
        &mut self,
        _ctx: &mut UnitTaskContext,
    ) -> UnitTaskTransition<UnitTaskDeliverToBuildingState> {
        match self.visit_outcome.take() {
            None => UnitTaskTransition::Stay,
            Some(true) => UnitTaskTransition::Goto(UnitTaskDeliverToBuildingState::Done),
            Some(false) => UnitTaskTransition::Goto(UnitTaskDeliverToBuildingState::RoutingSurplus),
        }
    }

    fn update_done(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskDeliverToBuildingState> {
        if !ctx.unit.inventory_is_empty() {
            log::error!(log::channel!("task"), "DeliverToBuilding: dropping a load nothing took.");
            ctx.unit.clear_inventory();
        }
        UnitTaskTransition::Done
    }
}

impl UnitTaskState for UnitTaskDeliverToBuildingState {
    type Task = UnitTaskDeliverToBuilding;

    fn update(self, task: &mut UnitTaskDeliverToBuilding, ctx: &mut UnitTaskContext) -> UnitTaskTransition<Self> {
        match self {
            Self::MovingToTarget => task.update_moving(ctx),
            Self::VisitingTarget => task.update_visiting(ctx),
            Self::ReturningToOrigin => task.update_returning(ctx),
            Self::DeliveringToOrigin => task.update_delivering(ctx),
            Self::RoutingSurplus => task.update_routing_surplus(ctx),
            Self::UnloadingSurplus => task.update_unloading_surplus(ctx),
            Self::Done => task.update_done(ctx),
        }
    }
}

impl UnitTask for UnitTaskDeliverToBuilding {
    type State = UnitTaskDeliverToBuildingState;

    fn initialize(&mut self, ctx: &mut UnitTaskContext) {
        debug_assert!(ctx.unit.goal().is_none());
        debug_assert!(ctx.unit.inventory_is_empty());
        debug_assert!(self.origin_building.is_valid() && self.origin_building_tile.is_valid());
        debug_assert!(self.target_building.is_valid() && self.target_building_tile.is_valid());
        debug_assert!(self.resource_kind.is_single_resource());
        debug_assert_ne!(self.resource_count, 0);

        // Give the unit its load:
        let received_count = ctx.unit.receive_resources(self.resource_kind, self.resource_count);
        debug_assert_eq!(received_count, self.resource_count);
    }

    fn terminate(&mut self, task_pool: &mut UnitTaskPool) {
        if let Some(task_id) = self.completion_task {
            task_pool.free(task_id);
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn state(&mut self) -> &mut Self::State {
        &mut self.state
    }

    fn completion_task(&mut self) -> Option<UnitTaskId> {
        self.completion_task.take()
    }

    fn post_load(&mut self) {
        self.completion_callback.post_load();
    }

    fn draw_debug_ui(&mut self, _unit: &mut Unit, _sim_context: &SimContextMut, ui_sys: &UiSystem) {
        #[derive(DrawDebugUi)]
        struct View {
            origin_building: UnitTaskOriginBuildingDebug,
            target_building: UnitTaskOriginBuildingDebug,
            #[debug_ui(debug, separator)]
            state: UnitTaskDeliverToBuildingState,
            resource_kind: ResourceKind,
            #[debug_ui(separator)]
            resource_count: u32,
            has_completion_callback: bool,
            has_completion_task: bool,
        }
        View {
            origin_building: UnitTaskOriginBuildingDebug::new(self.origin_building, self.origin_building_tile),
            target_building: UnitTaskOriginBuildingDebug::new(self.target_building, self.target_building_tile),
            state: self.state,
            resource_kind: self.resource_kind,
            resource_count: self.resource_count,
            has_completion_callback: self.completion_callback.is_valid(),
            has_completion_task: self.completion_task.is_some(),
        }
        .draw_debug_ui(ui_sys);
    }
}
