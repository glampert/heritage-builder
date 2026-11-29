use std::any::Any;

use common::coords::{Cell, CellRange};
use engine::ui::{DrawDebugUi, UiSystem};
use proc_macros::DrawDebugUi;
use serde::{Deserialize, Serialize};

use super::{RAIDER_NODE_KINDS, UnitPostDespawnCb, UnitTask, UnitTaskContext, UnitTaskState, UnitTaskTransition, within};
use crate::{
    building::BuildingKindAndId,
    config::GameConfigs,
    pathfind::{NodeKind as PathNodeKind, SearchResult},
    sim::{SimContext, SimContextMut, defence::MilitiaKind},
    unit::{Unit, UnitId, navigation::UnitNavGoal},
};

// ----------------------------------------------
// UnitTaskDefend
// ----------------------------------------------

// A garrison's or fortress's militiaman out of it (docs/plans/defence.md, §5): he goes for the
// nearest raider within his garrison's reach (its effect radius around its footprint), a spearman
// to stand next to him, an archer until he's within his bow's range; then crate::defence::militia
// strikes or shoots for him on each world step. Once his foe has fallen or gone he goes on to the
// next within the reach, and walks home once none is left, going back in (despawned: his garrison
// still counts him). He walks open land and roads eight ways, as raiders do, and through an open
// gate but not a shut one; a raider he can't reach he leaves be.

// The ground militia walk: a raider's (open land, roads, an open gate's road).
pub const MILITIA_NODE_KINDS: PathNodeKind = RAIDER_NODE_KINDS;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnitTaskDefendState {
    // Looking for the nearest raider in reach, or (none) his way home.
    #[default]
    Seeking,

    // Walking to his foe: next to him (a spearman) or into range (an archer).
    Closing,

    // A spearman next to his foe: crate::defence::militia strikes.
    Fighting,

    // An archer with his foe in range: crate::defence::militia shoots.
    Shooting,

    // Walking home, to go back in.
    Returning,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct UnitTaskDefend {
    // His garrison (its kind and id, and its base cell: its militia in CityDefence), its footprint
    // and the reach around it he fights within, and the cell he came out at and goes back in at.
    pub origin_building: BuildingKindAndId,
    pub garrison: Cell,
    pub area: CellRange,
    pub reach: i32,
    pub home: Cell,
    pub kind: MilitiaKind,

    pub state: UnitTaskDefendState,
    // The raider he's after, and the cell that raider stood on when he set out after him (he looks
    // again once the raider has moved on from it).
    pub foe: Option<UnitId>,
    pub chased_to: Cell,
    // Raiders he found no way to, left be until he goes home.
    pub unreachable: Vec<UnitId>,

    // Time towards his next strike (a spearman) or arrow (an archer).
    pub strike_timer: f32,
}

impl UnitTaskDefend {
    pub fn new(
        origin_building: BuildingKindAndId,
        garrison: Cell,
        area: CellRange,
        reach: i32,
        home: Cell,
        kind: MilitiaKind,
    ) -> Self {
        Self {
            origin_building,
            garrison,
            area,
            reach,
            home,
            kind,
            state: UnitTaskDefendState::default(),
            foe: None,
            chased_to: Cell::invalid(),
            unreachable: Vec::new(),
            strike_timer: 0.0,
        }
    }

    // Whether `cell` is within his garrison's reach.
    #[inline]
    pub fn in_reach(&self, cell: Cell) -> bool {
        cells_from_area(cell, self.area) <= self.reach
    }

    fn update_seeking(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskDefendState> {
        let context = ctx.sim_context;
        let start = ctx.unit.cell();
        if ctx.unit.is_following_path() {
            ctx.unit.follow_path(None);
        }

        let Some((foe, at)) = nearest_foe(context, self, start) else {
            return self.go_home(ctx);
        };
        self.foe = Some(foe);
        if self.is_close_enough(start, at) {
            return UnitTaskTransition::Goto(self.engaged_state());
        }
        let max = self.reach * 2 + 4;
        match context.find_path_next_to(MILITIA_NODE_KINDS, start, Some(max), |cell| cell == at) {
            SearchResult::PathFound(path) if path.len() > 1 => {
                ctx.unit.move_to_goal(path, UnitNavGoal::tile(start, path));
                self.chased_to = at;
                UnitTaskTransition::Goto(UnitTaskDefendState::Closing)
            }
            SearchResult::PathFound(_) => UnitTaskTransition::Goto(self.engaged_state()),
            SearchResult::PathNotFound => {
                // No way to him (a wall, a shut gate between them): left be.
                self.unreachable.push(foe);
                self.foe = None;
                UnitTaskTransition::Stay
            }
        }
    }

    fn go_home(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskDefendState> {
        let start = ctx.unit.cell();
        self.foe = None;
        if start == self.home {
            return UnitTaskTransition::Despawn(UnitPostDespawnCb::none());
        }
        match ctx.sim_context.find_path(MILITIA_NODE_KINDS, start, self.home) {
            SearchResult::PathFound(path) if path.len() > 1 => {
                ctx.unit.move_to_goal(path, UnitNavGoal::tile(start, path));
                UnitTaskTransition::Goto(UnitTaskDefendState::Returning)
            }
            // There, or no way home: he goes in where he stands.
            _ => UnitTaskTransition::Despawn(UnitPostDespawnCb::none()),
        }
    }

    // A spearman stands next to his foe; an archer is close enough within his bow's range.
    fn is_close_enough(&self, from: Cell, at: Cell) -> bool {
        match self.kind {
            MilitiaKind::Spearman => within(from, at, 1),
            MilitiaKind::Archer => in_bow_range(from, at),
        }
    }

    fn engaged_state(&self) -> UnitTaskDefendState {
        match self.kind {
            MilitiaKind::Spearman => UnitTaskDefendState::Fighting,
            MilitiaKind::Archer => UnitTaskDefendState::Shooting,
        }
    }

    // His foe while he still stands within the reach: its cell.
    fn foe_cell(&self, context: &SimContext) -> Option<Cell> {
        let foe = context.find_unit(self.foe?).filter(|unit| unit.health() > 0)?;
        let at = foe.cell();
        self.in_reach(at).then_some(at)
    }

    fn update_closing(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskDefendState> {
        let Some(at) = self.foe_cell(ctx.sim_context) else {
            return self.seek_again(ctx);
        };
        let here = ctx.unit.cell();
        if self.is_close_enough(here, at) {
            ctx.unit.follow_path(None);
            return UnitTaskTransition::Goto(self.engaged_state());
        }
        // Blocked, there with his foe moved on, or his foe moved off from where he set out for.
        if ctx.unit.goal().is_none() || ctx.unit.has_reached_goal() || !within(at, self.chased_to, 1) {
            return self.seek_again(ctx);
        }
        UnitTaskTransition::Stay
    }

    fn update_engaged(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskDefendState> {
        match self.foe_cell(ctx.sim_context) {
            Some(at) if self.is_close_enough(ctx.unit.cell(), at) => UnitTaskTransition::Stay,
            _ => self.seek_again(ctx),
        }
    }

    fn update_returning(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskDefendState> {
        // Another raider in reach: he turns back to it.
        if nearest_foe(ctx.sim_context, self, ctx.unit.cell()).is_some() {
            return self.seek_again(ctx);
        }
        if ctx.unit.goal().is_none() {
            return self.seek_again(ctx); // Blocked: he looks for his way again.
        }
        if ctx.unit.has_reached_goal() {
            return UnitTaskTransition::Despawn(UnitPostDespawnCb::none());
        }
        UnitTaskTransition::Stay
    }

    fn seek_again(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskDefendState> {
        if ctx.unit.is_following_path() {
            ctx.unit.follow_path(None);
        }
        self.foe = None;
        self.strike_timer = 0.0;
        UnitTaskTransition::Goto(UnitTaskDefendState::Seeking)
    }
}

// The nearest raider standing within the militiaman's reach that he hasn't given up on, and its
// cell; the first of equals in the raids' order.
fn nearest_foe(context: &SimContext, task: &UnitTaskDefend, from: Cell) -> Option<(UnitId, Cell)> {
    let mut nearest: Option<(i32, UnitId, Cell)> = None;
    for raid in context.defence().under_way() {
        for &id in &raid.raiders {
            if task.unreachable.contains(&id) {
                continue;
            }
            let Some(raider) = context.find_unit(id).filter(|unit| unit.health() > 0) else {
                continue;
            };
            let at = raider.cell();
            if !task.in_reach(at) {
                continue;
            }
            let distance = (at.x - from.x).abs().max((at.y - from.y).abs());
            if nearest.is_none_or(|(best, _, _)| distance < best) {
                nearest = Some((distance, id, at));
            }
        }
    }
    nearest.map(|(_, id, at)| (id, at))
}

// Whether `at` is within an archer's bow at `from` (DefenceRules::archer_range_cells, between the
// cells' centres).
#[inline]
pub fn in_bow_range(from: Cell, at: Cell) -> bool {
    let range = GameConfigs::get().sim.defence.archer_range_cells;
    let (dx, dy) = ((at.x - from.x) as f32, (at.y - from.y) as f32);
    dx * dx + dy * dy <= range * range
}

// How many cells from `cell` to the nearest cell of `area`, diagonals counting as one; 0 inside it.
#[inline]
pub fn cells_from_area(cell: Cell, area: CellRange) -> i32 {
    let dx = (area.start.x - cell.x).max(cell.x - area.end.x).max(0);
    let dy = (area.start.y - cell.y).max(cell.y - area.end.y).max(0);
    dx.max(dy)
}

impl UnitTaskState for UnitTaskDefendState {
    type Task = UnitTaskDefend;

    fn update(self, task: &mut UnitTaskDefend, ctx: &mut UnitTaskContext) -> UnitTaskTransition<Self> {
        // Struck down between world steps: he does nothing more until the raids' step makes him fall.
        if ctx.unit.health() == 0 {
            return UnitTaskTransition::Stay;
        }
        match self {
            Self::Seeking => task.update_seeking(ctx),
            Self::Closing => task.update_closing(ctx),
            Self::Fighting | Self::Shooting => task.update_engaged(ctx),
            Self::Returning => task.update_returning(ctx),
        }
    }
}

impl UnitTask for UnitTaskDefend {
    type State = UnitTaskDefendState;

    fn initialize(&mut self, ctx: &mut UnitTaskContext) {
        ctx.unit.set_traversable_node_kinds(MILITIA_NODE_KINDS);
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
            garrison: Cell,
            home: Cell,
            reach: i32,
            #[debug_ui(debug)]
            kind: MilitiaKind,
            #[debug_ui(debug)]
            state: UnitTaskDefendState,
            #[debug_ui(debug)]
            foe: Option<UnitId>,
            unreachable: usize,
        }
        View {
            garrison: self.garrison,
            home: self.home,
            reach: self.reach,
            kind: self.kind,
            state: self.state,
            foe: self.foe,
            unreachable: self.unreachable.len(),
        }
        .draw_debug_ui(ui_sys);
    }
}
