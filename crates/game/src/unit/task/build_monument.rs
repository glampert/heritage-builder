use std::any::Any;

use common::coords::Cell;
use engine::ui::{DrawDebugUi, UiSystem};
use proc_macros::DrawDebugUi;
use serde::{Deserialize, Serialize};

use super::{RAIDER_NODE_KINDS, UnitPostDespawnCb, UnitTask, UnitTaskContext, UnitTaskState, UnitTaskTransition};
use crate::{
    building::BuildingKindAndId,
    pathfind::{NodeKind as PathNodeKind, SearchResult},
    sim::SimContextMut,
    unit::{Unit, navigation::UnitNavGoal},
};

// ----------------------------------------------
// UnitTaskBuildMonument
// ----------------------------------------------

// Where a specialist walks: open land and roads, as the militia do, to a spot beside the site.
pub const SPECIALIST_NODE_KINDS: PathNodeKind = RAIDER_NODE_KINDS;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnitTaskBuildMonumentState {
    // Walking to his spot beside the site.
    #[default]
    Going,

    // At it, working his shift: crate::monuments counts his work and plays his work there.
    Working,

    // Walking home to his guild, to go back in.
    Returning,
}

// A guild's specialist working a shift on a monument's site (docs/plans/monuments.md, §4, decision
// Q4): he walks to his spot on the site's edge, works there until his shift is over or his
// specialty's work on the stage is done, then walks home and goes back in (despawned; his guild
// sends someone again in a while). His work is crate::monuments::step's: while he's Working, it adds a
// specialist-day each calendar day to his specialty's work on the stage under way.
#[derive(Clone, Serialize, Deserialize)]
pub struct UnitTaskBuildMonument {
    // His guild, and the cell he came out at and goes back in at (its road link).
    pub origin_building: BuildingKindAndId,
    pub home: Cell,
    // The monument (its building's base cell: CityMonuments::at) and his specialty's id.
    pub monument: Cell,
    pub specialty: String,
    // The cell beside the site he works at.
    pub spot: Cell,
    // What's left of his shift, in simulated seconds (counted while he works).
    pub shift_secs: f32,

    pub state: UnitTaskBuildMonumentState,
}

impl UnitTaskBuildMonument {
    pub fn new(
        origin_building: BuildingKindAndId,
        home: Cell,
        monument: Cell,
        specialty: &str,
        spot: Cell,
        shift_secs: f32,
    ) -> Self {
        Self {
            origin_building,
            home,
            monument,
            specialty: specialty.to_string(),
            spot,
            shift_secs,
            state: UnitTaskBuildMonumentState::default(),
        }
    }

    #[inline]
    pub fn is_working(&self) -> bool {
        self.state == UnitTaskBuildMonumentState::Working
    }

    // Whether his specialty still has work on the monument's stage under way, its materials on site.
    fn has_work(&self, ctx: &UnitTaskContext) -> bool {
        crate::monuments::has_work_for(ctx.sim_context, self.monument, &self.specialty)
    }

    fn update_going(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskBuildMonumentState> {
        if !self.has_work(ctx) {
            return self.go_home(ctx);
        }
        let start = ctx.unit.cell();
        if start == self.spot {
            ctx.unit.follow_path(None);
            return UnitTaskTransition::Goto(UnitTaskBuildMonumentState::Working);
        }
        if ctx.unit.goal().is_none() {
            return match ctx.sim_context.find_path(SPECIALIST_NODE_KINDS, start, self.spot) {
                SearchResult::PathFound(path) if path.len() > 1 => {
                    ctx.unit.move_to_goal(path, UnitNavGoal::tile(start, path));
                    UnitTaskTransition::Stay
                }
                // No way to his spot: he goes home.
                _ => self.go_home(ctx),
            };
        }
        if ctx.unit.has_reached_goal() {
            ctx.unit.follow_path(None);
            return UnitTaskTransition::Goto(UnitTaskBuildMonumentState::Working);
        }
        UnitTaskTransition::Stay
    }

    fn update_working(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskBuildMonumentState> {
        self.shift_secs -= ctx.sim_context.delta_time_secs();
        if self.shift_secs <= 0.0 || !self.has_work(ctx) {
            return self.go_home(ctx);
        }
        UnitTaskTransition::Stay
    }

    fn update_returning(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskBuildMonumentState> {
        if ctx.unit.goal().is_none() {
            return self.go_home(ctx); // Blocked: he looks for his way again.
        }
        if ctx.unit.has_reached_goal() {
            return UnitTaskTransition::Despawn(UnitPostDespawnCb::none());
        }
        UnitTaskTransition::Stay
    }

    fn go_home(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskBuildMonumentState> {
        let start = ctx.unit.cell();
        if ctx.unit.is_following_path() {
            ctx.unit.follow_path(None);
        }
        if start == self.home {
            return UnitTaskTransition::Despawn(UnitPostDespawnCb::none());
        }
        match ctx.sim_context.find_path(SPECIALIST_NODE_KINDS, start, self.home) {
            SearchResult::PathFound(path) if path.len() > 1 => {
                ctx.unit.move_to_goal(path, UnitNavGoal::tile(start, path));
                UnitTaskTransition::Goto(UnitTaskBuildMonumentState::Returning)
            }
            // There, or no way home: he goes in where he stands.
            _ => UnitTaskTransition::Despawn(UnitPostDespawnCb::none()),
        }
    }
}

impl UnitTaskState for UnitTaskBuildMonumentState {
    type Task = UnitTaskBuildMonument;

    fn update(self, task: &mut UnitTaskBuildMonument, ctx: &mut UnitTaskContext) -> UnitTaskTransition<Self> {
        // Struck down between world steps: he does nothing more until the raids' step makes him fall.
        if ctx.unit.health() == 0 {
            return UnitTaskTransition::Stay;
        }
        match self {
            Self::Going => task.update_going(ctx),
            Self::Working => task.update_working(ctx),
            Self::Returning => task.update_returning(ctx),
        }
    }
}

impl UnitTask for UnitTaskBuildMonument {
    type State = UnitTaskBuildMonumentState;

    fn initialize(&mut self, ctx: &mut UnitTaskContext) {
        ctx.unit.set_traversable_node_kinds(SPECIALIST_NODE_KINDS);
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
            home: Cell,
            monument: Cell,
            spot: Cell,
            specialty: String,
            shift_secs: f32,
            #[debug_ui(debug)]
            state: UnitTaskBuildMonumentState,
        }
        View {
            home: self.home,
            monument: self.monument,
            spot: self.spot,
            specialty: self.specialty.clone(),
            shift_secs: self.shift_secs,
            state: self.state,
        }
        .draw_debug_ui(ui_sys);
    }
}
