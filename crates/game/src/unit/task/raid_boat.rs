use std::any::Any;

use common::coords::Cell;
use engine::{
    log,
    ui::{DrawDebugUi, UiSystem},
};
use proc_macros::DrawDebugUi;
use serde::{Deserialize, Serialize};

use super::{UnitPostDespawnCb, UnitTask, UnitTaskContext, UnitTaskState, UnitTaskTransition};
use crate::{
    defence::naval,
    pathfind::{NodeKind as PathNodeKind, Path},
    sim::{SimContextMut, defence::RaidKind},
    unit::{Unit, navigation::UnitNavGoal},
};

// ----------------------------------------------
// UnitTaskRaidBoat
// ----------------------------------------------

// A naval raid's boat (docs/plans/defence.md, §7): it comes in at its raid's entry, open water at the
// map's edge, with its raiders aboard, sails to its landing (crate::defence::naval::find_landing: the
// shore nearest what its raid goes for, keeping clear of the river stakes) and stays there while
// crate::defence::naval puts its raiders ashore and waits for them; told to leave (`leave`), it sails
// back to its entry and off the map. The boat's raiders and the stakes' damage are the naval
// module's, on each world step; this task only sails.

// The water a boat sails: open water only (its path search keeps it out of canals and moats).
pub const BOAT_NODE_KINDS: PathNodeKind = PathNodeKind::Water;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnitTaskRaidBoatState {
    // Looking for its landing.
    #[default]
    FindingLanding,

    // Sailing to it.
    Sailing,

    // At its landing: its raiders go ashore, and it waits for them.
    Landed,

    // Sailing home to its entry.
    Leaving,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct UnitTaskRaidBoat {
    // Its raid (CityDefence's raids under way) and where it came in, and leaves.
    pub raid: String,
    pub kind: RaidKind,
    pub entry: Cell,

    // The open water it lands at and the shore its raiders step onto.
    pub landing: Option<Cell>,
    pub shore: Option<Cell>,

    // Told to sail home (crate::defence::naval: its raid has no one left on land).
    pub leave: bool,

    pub state: UnitTaskRaidBoatState,
}

impl UnitTaskRaidBoat {
    pub fn new(raid: &str, kind: RaidKind, entry: Cell) -> Self {
        Self {
            raid: raid.to_string(),
            kind,
            entry,
            landing: None,
            shore: None,
            leave: false,
            state: UnitTaskRaidBoatState::default(),
        }
    }

    #[inline]
    pub fn is_landed(&self) -> bool {
        self.state == UnitTaskRaidBoatState::Landed
    }

    fn sail(ctx: &mut UnitTaskContext, path: &Path) {
        let start = ctx.unit.cell();
        ctx.unit.move_to_goal(path, UnitNavGoal::tile(start, path));
    }

    fn update_finding_landing(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskRaidBoatState> {
        if self.leave {
            return UnitTaskTransition::Goto(UnitTaskRaidBoatState::Leaving);
        }
        match naval::find_landing(ctx.sim_context, ctx.unit.cell(), self.kind) {
            Some(landing) => {
                self.landing = Some(landing.landing);
                self.shore = Some(landing.shore);
                if landing.path.len() <= 1 {
                    return UnitTaskTransition::Goto(UnitTaskRaidBoatState::Landed);
                }
                Self::sail(ctx, &landing.path);
                UnitTaskTransition::Goto(UnitTaskRaidBoatState::Sailing)
            }
            None => {
                log::info!(log::channel!("defence"), "A boat of raid '{}' finds no shore to land at.", self.raid);
                self.leave = true;
                UnitTaskTransition::Goto(UnitTaskRaidBoatState::Leaving)
            }
        }
    }

    fn update_sailing(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskRaidBoatState> {
        if self.leave {
            ctx.unit.follow_path(None);
            return UnitTaskTransition::Goto(UnitTaskRaidBoatState::Leaving);
        }
        if ctx.unit.goal().is_none() {
            // Its way was blocked (stakes or a bridge built on it): look again.
            return UnitTaskTransition::Goto(UnitTaskRaidBoatState::FindingLanding);
        }
        if !ctx.unit.has_reached_goal() {
            return UnitTaskTransition::Stay;
        }
        ctx.unit.follow_path(None);
        UnitTaskTransition::Goto(UnitTaskRaidBoatState::Landed)
    }

    fn update_landed(&mut self, _ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskRaidBoatState> {
        if self.leave { UnitTaskTransition::Goto(UnitTaskRaidBoatState::Leaving) } else { UnitTaskTransition::Stay }
    }

    fn update_leaving(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskRaidBoatState> {
        if ctx.unit.goal().is_none() {
            if ctx.unit.cell() == self.entry {
                return UnitTaskTransition::Despawn(UnitPostDespawnCb::none());
            }
            let entry = self.entry;
            return match naval::find_boat_path(ctx.sim_context, ctx.unit.cell(), |cell| cell == entry) {
                Some(path) => {
                    Self::sail(ctx, &path);
                    UnitTaskTransition::Stay
                }
                // No way out: it leaves where it is.
                None => UnitTaskTransition::Despawn(UnitPostDespawnCb::none()),
            };
        }
        if !ctx.unit.has_reached_goal() {
            return UnitTaskTransition::Stay;
        }
        ctx.unit.follow_path(None);
        UnitTaskTransition::Despawn(UnitPostDespawnCb::none())
    }
}

impl UnitTaskState for UnitTaskRaidBoatState {
    type Task = UnitTaskRaidBoat;

    fn update(self, task: &mut UnitTaskRaidBoat, ctx: &mut UnitTaskContext) -> UnitTaskTransition<Self> {
        match self {
            Self::FindingLanding => task.update_finding_landing(ctx),
            Self::Sailing => task.update_sailing(ctx),
            Self::Landed => task.update_landed(ctx),
            Self::Leaving => task.update_leaving(ctx),
        }
    }
}

impl UnitTask for UnitTaskRaidBoat {
    type State = UnitTaskRaidBoatState;

    fn initialize(&mut self, ctx: &mut UnitTaskContext) {
        ctx.unit.set_traversable_node_kinds(BOAT_NODE_KINDS);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn state(&mut self) -> &mut Self::State {
        &mut self.state
    }

    fn draw_debug_ui(&mut self, _unit: &mut Unit, _sim_context: &SimContextMut, ui_sys: &UiSystem) {
        #[derive(DrawDebugUi)]
        struct View {
            raid: String,
            entry: Cell,
            landing: String,
            shore: String,
            leave: bool,
            #[debug_ui(debug)]
            state: UnitTaskRaidBoatState,
        }
        View {
            raid: self.raid.clone(),
            entry: self.entry,
            landing: self.landing.map_or_else(|| "-".to_string(), |cell| cell.to_string()),
            shore: self.shore.map_or_else(|| "-".to_string(), |cell| cell.to_string()),
            leave: self.leave,
            state: self.state,
        }
        .draw_debug_ui(ui_sys);
    }
}
