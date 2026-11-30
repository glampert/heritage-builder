use std::any::Any;

use common::coords::Cell;
use engine::ui::{DrawDebugUi, UiSystem};
use proc_macros::DrawDebugUi;
use serde::{Deserialize, Serialize};

use super::{UnitPostDespawnCb, UnitTask, UnitTaskContext, UnitTaskState, UnitTaskTransition};
use crate::{
    building::{Building, BuildingKind, BuildingKindAndId},
    config::GameConfigs,
    pathfind::{NodeCost, NodeKind as PathNodeKind, Path, STRAIGHT_STEP_COST, SearchResult},
    sim::{SimContext, SimContextMut, defence::RaidKind, resources::ResourceKind},
    tile::water,
    unit::{Unit, UnitId, navigation::UnitNavGoal},
    world::city_stock::FESTIVAL_STOCK_BUILDINGS,
};

// ----------------------------------------------
// UnitTaskRaid
// ----------------------------------------------

// A raider (docs/plans/defence.md, §3): it comes in at its raid's entry, finds the nearest thing worth
// raiding (decision Q6: a store, granary or tax office holding something, a war party's palace too;
// then houses), and walks to it, round the walls where it can and through the weakest where it
// can't (Search::find_path_breaking_through: it stops before the wall piece or closed gate and strikes
// it until it gives way). At its target it loots a load (goods, or gold from the treasury) or strikes
// it, then looks for the next; once it carries a load, or its raid turns back, it walks back to its
// entry and leaves the map. On its way it attacks the city's walkers within its reach.
//
// This task finds the ways and walks them; what a raider does where it stands (loot, strike a wall,
// a building or a walker) is crate::defence::raids's, on the world step after the commands, with
// the world unlocked: it reads this task's state and sets the next.

// The ground a raider walks: open land and roads, eight ways (a closed gate's road is gone).
pub const RAIDER_NODE_KINDS: PathNodeKind = PathNodeKind::from_bits_retain(
    PathNodeKind::EmptyLand.bits()
        | PathNodeKind::Road.bits()
        | PathNodeKind::VacantLot.bits()
        | PathNodeKind::SettlersSpawnPoint.bits(),
);

// What a raider's steps may take it onto as it follows a way: the ground it walks and the canals it
// wades (decision Q21; never the river or a moat, which its ways never cross: find_way).
pub const RAIDER_WADING_KINDS: PathNodeKind =
    PathNodeKind::from_bits_retain(RAIDER_NODE_KINDS.bits() | PathNodeKind::Water.bits());

// What wading a canal adds to a step's cost in a raider's search: twice a step more, as it takes three
// times as long (UnitNavigation::WADE_TIME_SCALE).
pub const WADE_COST: NodeCost = 2 * STRAIGHT_STEP_COST;

// What a raider breaks its way through: wall pieces and closed gates.
pub const RAIDER_BREAKABLE_KINDS: PathNodeKind =
    PathNodeKind::from_bits_retain(PathNodeKind::Wall.bits() | PathNodeKind::Gate.bits());

// The stores whose goods raiders carry off, and the buildings that hold the treasury.
pub const LOOTED_STORES: BuildingKind = FESTIVAL_STOCK_BUILDINGS;
pub const TREASURY_BUILDINGS: BuildingKind = BuildingKind::TaxOffice;
// What a war party also goes for: the city's seat.
pub const PALACE_BUILDINGS: BuildingKind = BuildingKind::GovernorPalace.union(BuildingKind::Citadel);

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnitTaskRaidState {
    // Looking for its next target (or, retreating, its way out).
    #[default]
    FindingWay,

    // Walking to its goal.
    Walking,

    // At a building: crate::defence::raids loots or strikes it.
    AtTarget,

    // Beside a wall piece or a closed gate on its way: striking it until it gives way.
    AtWall,

    // Attacking one of the city's walkers: closing in, then striking.
    Fighting,
}

// Where a raider's walk ends.
#[derive(Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RaidGoal {
    Building(BuildingKindAndId),
    Wall(Cell),
    Exit,
}

impl std::fmt::Debug for RaidGoal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Building(building) => write!(f, "Building({} {})", building.kind, building.id),
            Self::Wall(cell) => write!(f, "Wall({cell})"),
            Self::Exit => write!(f, "Exit"),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct UnitTaskRaid {
    // Its raid (CityDefence's raids under way) and where it came in, and leaves.
    pub raid: String,
    pub kind: RaidKind,
    pub entry: Cell,

    pub state: UnitTaskRaidState,
    pub goal: Option<RaidGoal>,
    // The building it's raiding (its base cell, for the strikes' facing), or the wall it's breaking.
    pub target: Option<BuildingKindAndId>,
    pub target_cell: Cell,
    pub wall: Option<Cell>,

    // The walker it's attacking, and one it couldn't reach (left alone while it moves on).
    pub victim: Option<UnitId>,
    pub unreachable: Option<UnitId>,

    // Time towards its next strike, and the strikes it has spent on its target building.
    pub strike_timer: f32,
    pub strikes: u32,

    // The buildings it has looted or struck already, which it leaves alone.
    pub done: Vec<BuildingKindAndId>,

    // What it carries off: goods, or gold.
    pub load_kind: Option<ResourceKind>,
    pub load: u32,
    pub gold: u32,

    // Walking back to its entry, with its load or because its raid turned back.
    pub retreating: bool,
}

impl UnitTaskRaid {
    pub fn new(raid: &str, kind: RaidKind, entry: Cell) -> Self {
        Self {
            raid: raid.to_string(),
            kind,
            entry,
            state: UnitTaskRaidState::default(),
            goal: None,
            target: None,
            target_cell: Cell::invalid(),
            wall: None,
            victim: None,
            unreachable: None,
            strike_timer: 0.0,
            strikes: 0,
            done: Vec::new(),
            load_kind: None,
            load: 0,
            gold: 0,
            retreating: false,
        }
    }

    #[inline]
    pub fn carries_load(&self) -> bool {
        self.load != 0 || self.gold != 0
    }

    // Back to looking for its way (after an action, a fight, a blocked path).
    pub fn find_way(&mut self) {
        self.state = UnitTaskRaidState::FindingWay;
        self.goal = None;
        self.target = None;
        self.wall = None;
        self.strike_timer = 0.0;
        self.strikes = 0;
    }

    fn update_finding_way(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskRaidState> {
        let context = ctx.sim_context;
        let start = ctx.unit.cell();

        if self.retreating {
            if start == self.entry {
                return UnitTaskTransition::Despawn(UnitPostDespawnCb::none());
            }
            let entry = self.entry;
            return match find_way(context, start, |cell| cell == entry) {
                Some((path, breakable)) => self.set_out(ctx, path, breakable, RaidGoal::Exit),
                // No way out: it leaves where it stands.
                None => UnitTaskTransition::Despawn(UnitPostDespawnCb::none()),
            };
        }

        // Loot first (a war party's palace with it), then houses (decision Q6).
        let treasury = context.finance().balance() > 0;
        let war_party = self.kind == RaidKind::WarParty;
        let first = move |building: &Building| {
            (building.is(LOOTED_STORES) && building.stock().iter().any(|item| item.count != 0))
                || (building.is(TREASURY_BUILDINGS) && treasury)
                || (war_party && building.is(PALACE_BUILDINGS))
        };
        let then = |building: &Building| building.is(BuildingKind::House);
        let tiers: [&dyn Fn(&Building) -> bool; 2] = [&first, &then];
        for wanted in tiers {
            let mut found: Option<(BuildingKindAndId, Cell)> = None;
            let done = &self.done;
            let result = find_way(context, start, |cell| {
                let Some(building) = target_beside(context, cell, done, wanted) else {
                    return false;
                };
                found = Some((building.kind_and_id(), building.base_cell()));
                true
            });
            if let (Some((path, breakable)), Some((target, base_cell))) = (result, found) {
                self.target = Some(target);
                self.target_cell = base_cell;
                return self.set_out(ctx, path, breakable, RaidGoal::Building(target));
            }
        }

        // Nothing left to raid that it can reach: it goes home.
        self.retreating = true;
        UnitTaskTransition::Stay
    }

    // Sets out along `path`: up to the first wall or closed gate on it (`breakable`, its index), else
    // to `goal`. A path of its own cell alone is there already.
    fn set_out(
        &mut self,
        ctx: &mut UnitTaskContext,
        path: Path,
        breakable: Option<usize>,
        goal: RaidGoal,
    ) -> UnitTaskTransition<UnitTaskRaidState> {
        let start = ctx.unit.cell();
        let (walk, goal) = match breakable {
            Some(index) => (&path[..index], RaidGoal::Wall(path[index].cell)),
            None => (&path[..], goal),
        };
        if let RaidGoal::Wall(cell) = goal {
            self.wall = Some(cell);
        }
        self.goal = Some(goal);
        if walk.len() <= 1 {
            return UnitTaskTransition::Goto(self.arrived_state());
        }
        let walk: Path = walk.to_vec();
        // Its steps may wade a canal its way crosses (a save made before stepped on land only).
        ctx.unit.set_traversable_node_kinds(RAIDER_WADING_KINDS);
        ctx.unit.move_to_goal(&walk, UnitNavGoal::tile(start, &walk));
        UnitTaskTransition::Goto(UnitTaskRaidState::Walking)
    }

    fn arrived_state(&self) -> UnitTaskRaidState {
        match self.goal {
            Some(RaidGoal::Building(_)) => UnitTaskRaidState::AtTarget,
            Some(RaidGoal::Wall(_)) => UnitTaskRaidState::AtWall,
            Some(RaidGoal::Exit) | None => UnitTaskRaidState::FindingWay,
        }
    }

    fn update_walking(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskRaidState> {
        if ctx.unit.goal().is_none() {
            // The way was blocked: look again.
            self.find_way();
            return UnitTaskTransition::Goto(UnitTaskRaidState::FindingWay);
        }
        if !ctx.unit.has_reached_goal() {
            return UnitTaskTransition::Stay;
        }
        ctx.unit.follow_path(None);
        if self.goal == Some(RaidGoal::Exit) {
            return UnitTaskTransition::Despawn(UnitPostDespawnCb::none());
        }
        UnitTaskTransition::Goto(self.arrived_state())
    }

    fn update_fighting(&mut self, ctx: &mut UnitTaskContext) -> UnitTaskTransition<UnitTaskRaidState> {
        let context = ctx.sim_context;
        let Some(victim) = self.victim.and_then(|id| context.find_unit(id)) else {
            self.victim = None;
            self.find_way();
            return UnitTaskTransition::Goto(UnitTaskRaidState::FindingWay);
        };
        let at = victim.cell();
        if within(ctx.unit.cell(), at, 1) {
            if ctx.unit.is_following_path() {
                ctx.unit.follow_path(None);
            }
            return UnitTaskTransition::Stay;
        }
        if ctx.unit.is_following_path() {
            return UnitTaskTransition::Stay;
        }
        // Closes in on it, next to where it stands.
        let start = ctx.unit.cell();
        let reach = GameConfigs::get().sim.defence.raider_reach_cells.max(1) + 2;
        match context.find_path_next_to(RAIDER_NODE_KINDS, start, Some(reach), |cell| cell == at) {
            SearchResult::PathFound(path) if path.len() > 1 => {
                ctx.unit.move_to_goal(path, UnitNavGoal::tile(start, path));
                UnitTaskTransition::Stay
            }
            SearchResult::PathFound(_) => UnitTaskTransition::Stay,
            SearchResult::PathNotFound => {
                // Out of its reach (a wall between them): it leaves it be.
                self.unreachable = self.victim.take();
                self.find_way();
                UnitTaskTransition::Goto(UnitTaskRaidState::FindingWay)
            }
        }
    }
}

// A raider's way from `start` to the first cell `is_goal` accepts, through walls where it must and
// wading canals (not a moat, too deep: decision Q21): the path and the index of its first wall piece
// or closed gate, if it crosses one.
fn find_way(context: &SimContext, start: Cell, is_goal: impl FnMut(Cell) -> bool) -> Option<(Path, Option<usize>)> {
    let rules = &GameConfigs::get().sim.defence;
    let defence = context.defence();
    let graph = context.graph();
    let break_cost = |cell: Cell| -> NodeCost {
        let condition = defence.wall_at(cell).map_or(rules.palisade_strength, |wall| wall.condition);
        (condition * rules.wall_cost_per_condition).round() as NodeCost
    };
    let tile_map = context.tile_map();
    let wade_cost = |cell: Cell| (water::is_canal(tile_map, cell) && !water::is_moat(tile_map, cell)).then_some(WADE_COST);
    match context.find_path_breaking_through(
        RAIDER_NODE_KINDS,
        RAIDER_BREAKABLE_KINDS,
        start,
        None,
        break_cost,
        wade_cost,
        is_goal,
    ) {
        SearchResult::PathFound(path) => {
            // The first cell it must break (not a canal it wades, nor an open gate it walks through).
            let breakable = path.iter().position(|node| {
                graph
                    .node_kind(*node)
                    .is_some_and(|kind| !kind.intersects(RAIDER_NODE_KINDS) && kind.intersects(RAIDER_BREAKABLE_KINDS))
            });
            Some((path.clone(), breakable))
        }
        SearchResult::PathNotFound => None,
    }
}

// The building beside `cell` (one of the four next to it, its ground joining) that `wanted` takes:
// finished, not burning, not one it has done.
fn target_beside<'a>(
    context: &'a SimContext,
    cell: Cell,
    done: &[BuildingKindAndId],
    wanted: &dyn Fn(&Building) -> bool,
) -> Option<&'a Building> {
    let elevation = context.tile_map().elevation();
    [
        Cell::new(cell.x + 1, cell.y),
        Cell::new(cell.x - 1, cell.y),
        Cell::new(cell.x, cell.y + 1),
        Cell::new(cell.x, cell.y - 1),
    ]
    .into_iter()
    .filter(|neighbour| elevation.is_cell_within_bounds(*neighbour) && elevation.joins(cell, *neighbour))
    .filter_map(|neighbour| context.find_building_for_cell(neighbour))
    .find(|building| {
        !building.is_under_construction()
            && !building.is_burning()
            && !building.is(BuildingKind::Gatehouse)
            && !done.contains(&building.kind_and_id())
            && wanted(building)
    })
}

// Whether two cells are within `cells` of each other, diagonals counting as one.
#[inline]
pub fn within(a: Cell, b: Cell, cells: i32) -> bool {
    (a.x - b.x).abs() <= cells && (a.y - b.y).abs() <= cells
}

impl UnitTaskState for UnitTaskRaidState {
    type Task = UnitTaskRaid;

    fn update(self, task: &mut UnitTaskRaid, ctx: &mut UnitTaskContext) -> UnitTaskTransition<Self> {
        // Struck down (an arrow lands between world steps): it does nothing more, not even leave the
        // map, until the raid's step makes it fall (crate::defence::raids::step).
        if ctx.unit.health() == 0 {
            return UnitTaskTransition::Stay;
        }
        match self {
            Self::FindingWay => task.update_finding_way(ctx),
            Self::Walking => task.update_walking(ctx),
            // crate::defence::raids acts here and moves it on.
            Self::AtTarget | Self::AtWall => UnitTaskTransition::Stay,
            Self::Fighting => task.update_fighting(ctx),
        }
    }
}

impl UnitTask for UnitTaskRaid {
    type State = UnitTaskRaidState;

    fn initialize(&mut self, ctx: &mut UnitTaskContext) {
        ctx.unit.set_traversable_node_kinds(RAIDER_WADING_KINDS);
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
            #[debug_ui(debug)]
            state: UnitTaskRaidState,
            #[debug_ui(debug)]
            goal: Option<RaidGoal>,
            load: u32,
            gold: u32,
            retreating: bool,
            buildings_done: usize,
        }
        View {
            raid: self.raid.clone(),
            entry: self.entry,
            state: self.state,
            goal: self.goal,
            load: self.load,
            gold: self.gold,
            retreating: self.retreating,
            buildings_done: self.done.len(),
        }
        .draw_debug_ui(ui_sys);
    }
}

// ----------------------------------------------
// UnitTaskFallen
// ----------------------------------------------

// One who fell to a raider, or a raider who fell (docs/plans/defence.md, §3a): it lies where it fell
// for a while (DefenceRules::fallen_secs), then is gone.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnitTaskFallenState {
    #[default]
    Lying,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct UnitTaskFallen {
    pub secs_left: f32,
    pub state: UnitTaskFallenState,
}

impl UnitTaskFallen {
    pub fn new(secs: f32) -> Self {
        Self { secs_left: secs, state: UnitTaskFallenState::Lying }
    }
}

impl UnitTaskState for UnitTaskFallenState {
    type Task = UnitTaskFallen;

    fn update(self, task: &mut UnitTaskFallen, ctx: &mut UnitTaskContext) -> UnitTaskTransition<Self> {
        task.secs_left -= ctx.sim_context.delta_time_secs();
        if task.secs_left <= 0.0 {
            ctx.unit.clear_inventory();
            return UnitTaskTransition::Despawn(UnitPostDespawnCb::none());
        }
        UnitTaskTransition::Stay
    }
}

impl UnitTask for UnitTaskFallen {
    type State = UnitTaskFallenState;

    fn initialize(&mut self, ctx: &mut UnitTaskContext) {
        ctx.unit.follow_path(None);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn state(&mut self) -> &mut Self::State {
        &mut self.state
    }
}
