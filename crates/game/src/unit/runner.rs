#![allow(clippy::too_many_arguments)]

use common::{callback::Callback, coords::Cell};
use serde::{Deserialize, Serialize};

use super::{
    SpawnedUnitWithTask,
    Unit,
    UnitId,
    UnitSpawnState,
    UnitTaskHelper,
    config::UnitConfigKey,
    task::{
        UnitTaskDeliverToBuilding,
        UnitTaskDeliverToBuildingState,
        UnitTaskDeliverToStorage,
        UnitTaskDeliveryCompletionCallback,
        UnitTaskDeliveryState,
        UnitTaskDespawn,
        UnitTaskFetchCompletionCallback,
        UnitTaskFetchFromStorage,
        UnitTaskFetchState,
    },
};
use crate::{
    building::{BuildingContext, BuildingKind, BuildingKindAndId, BuildingTileInfo},
    sim::{
        commands::{SimCmds, SpawnPromise},
        resources::{ResourceKind, ShoppingList},
    },
};

// ----------------------------------------------
// Runner Unit helper
// ----------------------------------------------

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Runner {
    unit: SpawnedUnitWithTask,
}

impl UnitTaskHelper for Runner {
    #[inline]
    fn reset(&mut self) {
        self.unit.reset();
    }

    #[inline]
    fn get_pending_promise(&mut self) -> Option<SpawnPromise<Unit>> {
        self.unit.get_pending_promise()
    }

    #[inline]
    fn set_spawn_state(&mut self, state: UnitSpawnState) {
        self.unit.set_spawn_state(state);
    }

    #[inline]
    fn spawn_state(&self) -> &UnitSpawnState {
        self.unit.spawn_state()
    }

    #[inline]
    fn unit_id(&self) -> UnitId {
        self.unit.unit_id()
    }
}

impl Runner {
    // Delivers to a store that takes the goods, else to a producer that does.
    pub fn try_deliver_to_storage(
        &mut self,
        cmds: &mut SimCmds,
        context: &BuildingContext,
        unit_origin: Cell,
        storage_buildings_accepted: BuildingKind,
        resource_kind_to_deliver: ResourceKind,
        resource_count: u32,
        completion_callback: Callback<UnitTaskDeliveryCompletionCallback>,
    ) {
        self.try_spawn_delivery(
            cmds,
            context,
            unit_origin,
            storage_buildings_accepted,
            resource_kind_to_deliver,
            resource_count,
            completion_callback,
            true,
        );
    }

    // Carries goods out of a store to another that takes them, never to a producer (a store's
    // Empty).
    pub fn try_carry_to_storage(
        &mut self,
        cmds: &mut SimCmds,
        context: &BuildingContext,
        unit_origin: Cell,
        storage_buildings_accepted: BuildingKind,
        resource_kind_to_deliver: ResourceKind,
        resource_count: u32,
        completion_callback: Callback<UnitTaskDeliveryCompletionCallback>,
    ) {
        self.try_spawn_delivery(
            cmds,
            context,
            unit_origin,
            storage_buildings_accepted,
            resource_kind_to_deliver,
            resource_count,
            completion_callback,
            false,
        );
    }

    fn try_spawn_delivery(
        &mut self,
        cmds: &mut SimCmds,
        context: &BuildingContext,
        unit_origin: Cell,
        storage_buildings_accepted: BuildingKind,
        resource_kind_to_deliver: ResourceKind,
        resource_count: u32,
        completion_callback: Callback<UnitTaskDeliveryCompletionCallback>,
        allow_producer_fallback: bool,
    ) {
        self.try_spawn_with_task(
            context.debug_name(),
            cmds,
            context.sim_ctx,
            unit_origin,
            UnitConfigKey::Runner,
            UnitTaskDeliverToStorage {
                origin_building: context.kind_and_id(),
                origin_building_tile: context.tile_info(),
                storage_buildings_accepted,
                resource_kind_to_deliver,
                resource_count,
                completion_callback,
                completion_task: context.sim_ctx.task_manager_mut().new_task(UnitTaskDespawn::default()),
                // If we can't find a Storage that will take our goods, try delivering directly to
                // other Producers.
                allow_producer_fallback,
                state: UnitTaskDeliveryState::default(),
                visit_delivered: None,
            },
        );
    }

    // Carries a load to one building and brings back what it doesn't take (UnitTaskDeliverToBuilding):
    // a store's runner taking a monument's materials to its site.
    #[allow(clippy::too_many_arguments, reason = "a delivery's origin, target and load")]
    pub fn try_deliver_to_building(
        &mut self,
        cmds: &mut SimCmds,
        context: &BuildingContext,
        unit_origin: Cell,
        target_building: BuildingKindAndId,
        target_building_tile: BuildingTileInfo,
        resource_kind: ResourceKind,
        resource_count: u32,
        completion_callback: Callback<UnitTaskDeliveryCompletionCallback>,
    ) {
        self.try_spawn_with_task(
            context.debug_name(),
            cmds,
            context.sim_ctx,
            unit_origin,
            UnitConfigKey::Runner,
            UnitTaskDeliverToBuilding {
                origin_building: context.kind_and_id(),
                origin_building_tile: context.tile_info(),
                target_building,
                target_building_tile,
                resource_kind,
                resource_count,
                completion_callback,
                completion_task: context.sim_ctx.task_manager_mut().new_task(UnitTaskDespawn::default()),
                state: UnitTaskDeliverToBuildingState::default(),
                visit_outcome: None,
                completion_callback_done: false,
            },
        );
    }

    pub fn try_fetch_from_storage(
        &mut self,
        cmds: &mut SimCmds,
        context: &BuildingContext,
        unit_origin: Cell,
        storage_buildings_accepted: BuildingKind,
        resources_to_fetch: ShoppingList, // Will fetch at most *one* of these. This is a list of desired options.
        completion_callback: Callback<UnitTaskFetchCompletionCallback>,
    ) {
        self.try_spawn_with_task(
            context.debug_name(),
            cmds,
            context.sim_ctx,
            unit_origin,
            UnitConfigKey::Runner,
            UnitTaskFetchFromStorage {
                origin_building: context.kind_and_id(),
                origin_building_tile: context.tile_info(),
                storage_buildings_accepted,
                resources_to_fetch,
                completion_callback,
                completion_task: context.sim_ctx.task_manager_mut().new_task(UnitTaskDespawn::default()),
                state: UnitTaskFetchState::default(),
                visit_outcome: None,
                completion_callback_done: false,
            },
        );
    }
}
