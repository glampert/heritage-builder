// The city's defence and the raids it answers (docs/plans/defence.md). Saved in `Simulation` and
// read through `SimContext::defence()`.
//
// A game has raids when its mission's `defence` block lists them (campaign::config::MissionDefenceDef),
// each scheduled from the mission's start, or when its custom game's Raids switch is on: then a raid
// comes every few years, drawn from the simulation's RNG (decision Q9). The state keeps the raids to
// come, those on the map, the log of those that ended, each wall cell's condition, the towers' reload
// and tally, the arrows in flight (docs/plans/defence.md, §4a: saved, so a save in the middle of a
// volley loads the same) and the garrisons' and fortresses' militia (§5).

use common::coords::Cell;
use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::{
    campaign::config::MissionDefenceDef,
    config::DefenceRules,
    sim::resources::{RESOURCE_KIND_COUNT, per_kind_map},
    tile::minimap::MinimapTrack,
    unit::UnitId,
    world::stats::WorldStats,
};

// ----------------------------------------------
// WallTier
// ----------------------------------------------

// A wall's tier (GDD 5.16: wood, earth, then brick or stone; decision Q3), each its own tile and
// strength; a gatehouse takes its walls' tier.
#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallTier {
    Palisade,
    Rampart,
    CityWall,
}

impl WallTier {
    pub const ALL: [WallTier; 3] = [WallTier::Palisade, WallTier::Rampart, WallTier::CityWall];

    // Its tile's name, and its name in data and automation.
    pub fn name(self) -> &'static str {
        match self {
            Self::Palisade => "palisade",
            Self::Rampart => "rampart",
            Self::CityWall => "city_wall",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tier| tier.name() == name)
    }

    // What a new piece of it holds out against (DefenceRules).
    pub fn strength(self, rules: &DefenceRules) -> f32 {
        match self {
            Self::Palisade => rules.palisade_strength,
            Self::Rampart => rules.rampart_strength,
            Self::CityWall => rules.city_wall_strength,
        }
        .max(1.0)
    }
}

// ----------------------------------------------
// RaidKind, MapSide, RaidFrom
// ----------------------------------------------

// What a raid is after (decision Q6): raiders go for loot (stores, granaries, the treasury through a
// tax office) and houses; a war party for the palace too.
#[derive(Copy, Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RaidKind {
    #[default]
    Raiders,
    WarParty,
}

impl RaidKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Raiders => "raiders",
            Self::WarParty => "war_party",
        }
    }
}

// A side of the map, as the grid names them (north is +x, the upper-right edge on screen; east is -y).
#[derive(Copy, Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MapSide {
    North,
    East,
    South,
    West,
}

impl MapSide {
    pub const ALL: [MapSide; 4] = [MapSide::North, MapSide::East, MapSide::South, MapSide::West];

    pub fn name(self) -> &'static str {
        match self {
            Self::North => "north",
            Self::East => "east",
            Self::South => "south",
            Self::West => "west",
        }
    }
}

// Where a raid comes in: a side of the map (its edge's middle, where raiders can stand) or a cell.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RaidFrom {
    Side(MapSide),
    Cell([i32; 2]),
}

// ----------------------------------------------
// ScheduledRaid, RaidUnderWay, RaidRecord
// ----------------------------------------------

// A raid to come: the mission's (or a custom game's random one), its ordinal months (year x 12 +
// month - 1) of arrival and of first warning, and the warnings sent so far.
#[derive(Clone, Serialize, Deserialize)]
pub struct ScheduledRaid {
    pub id: String,
    pub kind: RaidKind,
    pub from: RaidFrom,
    // It comes by water (§7, Phase 6): its raiders' boats sail in from the open water at the map's
    // edge on its side and land them at the shore (crate::defence::naval).
    pub by_water: bool,
    pub size: u32,
    // A Realm text key naming the enemy in its warnings; None: its kind's words.
    pub enemy: Option<String>,
    pub arrives: u32,
    pub warn_from: u32,
    pub warnings_sent: u32,
}

impl ScheduledRaid {
    // The months left until it arrives, at `now` (an ordinal month); 0 in its month.
    #[inline]
    pub fn months_left(&self, now: u32) -> u32 {
        self.arrives.saturating_sub(now)
    }
}

// What a raid cost the city, so far or in all.
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
pub struct RaidLosses {
    // The city's walkers and militia killed (each a resident lost: decision Q16).
    pub walkers_killed: u32,
    pub militia_killed: u32,
    // All the residents lost: one for each death, all of a house's when a raider destroyed it.
    pub residents_lost: u32,
    pub buildings_destroyed: u32,
    pub houses_destroyed: u32,
    #[serde(with = "per_kind_map")]
    pub goods_taken: [u32; RESOURCE_KIND_COUNT],
    pub gold_taken: u32,
}

impl RaidLosses {
    // Whether the raid took nothing and destroyed nothing: repelled (docs/plans/defence.md, §2).
    pub fn is_none(&self) -> bool {
        self.buildings_destroyed == 0 && self.gold_taken == 0 && self.goods_taken.iter().all(|count| *count == 0)
    }
}

// A raid on the map: its raiders (those on the map: they come in over a few seconds), how many have
// fallen and how many left, its losses so far, and whether it has turned back (decision Q7).
#[derive(Clone, Serialize, Deserialize)]
pub struct RaidUnderWay {
    pub id: String,
    pub kind: RaidKind,
    pub enemy: Option<String>,
    // Where it came in: open ground at the map's edge, or by water the open water its boats came in
    // on (crate::defence::naval).
    pub entry: Cell,
    pub by_water: bool,
    // By water: its boats on the map (each with the raiders still aboard), the raiders put in them so
    // far, and the boats the river stakes sank.
    pub boats: Vec<RaidBoat>,
    pub launched: u32,
    pub boats_sunk: u32,
    pub size: u32,
    pub arrived: u32,
    pub spawned: u32,
    pub raiders: Vec<UnitId>,
    pub fallen: u32,
    pub left: u32,
    pub losses: RaidLosses,
    pub palace_lost: bool,
    // Simulated seconds on the map, and towards the next raider coming in.
    pub secs: f32,
    pub spawn_timer: f32,
    pub retreating: bool,
    // Whether the log heard of its first killing (one line a raid: its end sums the dead).
    pub killing_told: bool,
}

impl RaidUnderWay {
    // All its raiders came in (or stopped coming, or drowned), and none of them or their boats is left
    // on the map.
    #[inline]
    pub fn is_over(&self) -> bool {
        self.spawned >= self.size && self.raiders.is_empty() && self.boats.is_empty()
    }
}

// A naval raid's boat on the map (§7): its unit, the raiders still aboard, and whether it has come to
// its landing.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct RaidBoat {
    pub unit: UnitId,
    pub aboard: u32,
    pub landed: bool,
    // Towards the next raider going ashore, in seconds.
    pub unload_timer: f32,
}

// A raid that ended: everyone it sent left the map or fell.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct RaidRecord {
    pub id: String,
    pub kind: RaidKind,
    pub by_water: bool,
    pub size: u32,
    pub arrived: u32,
    pub ended: u32,
    pub fallen: u32,
    pub losses: RaidLosses,
    // The palace (or citadel) was destroyed (decision Q10).
    pub palace_lost: bool,
    // Its boats the river stakes sank (§7).
    pub boats_sunk: u32,
}

impl RaidRecord {
    // Repelled: it destroyed and took nothing (the `RaidsRepelled` goal, Security's driver).
    #[inline]
    pub fn repelled(&self) -> bool {
        self.losses.is_none() && !self.palace_lost
    }

    // Whether its raiders carried off goods or gold (Security's and the Mandate's `attacks`).
    #[inline]
    pub fn looted(&self) -> bool {
        self.losses.gold_taken > 0 || self.losses.goods_taken.iter().any(|count| *count > 0)
    }
}

// ----------------------------------------------
// WallCondition
// ----------------------------------------------

// A wall cell's condition, 0 to its tier's strength (docs/plans/defence.md, §1): raiders lower it, it
// breaches at 0, and a builders' guild walker beside it repairs it; `repaired` is the ordinal month
// one last did.
#[derive(Copy, Clone, Serialize, Deserialize)]
pub struct WallCondition {
    pub cell: Cell,
    pub tier: WallTier,
    pub condition: f32,
    pub repaired: Option<u32>,
}

impl WallCondition {
    #[inline]
    pub fn strength(&self, rules: &DefenceRules) -> f32 {
        self.tier.strength(rules)
    }

    // Below the rules' share of its strength: it shows its cracks.
    #[inline]
    pub fn is_damaged(&self, rules: &DefenceRules) -> bool {
        self.condition < self.strength(rules) * rules.damaged_below
    }
}

// ----------------------------------------------
// TowerState, Arrow
// ----------------------------------------------

// A tower's reload and tally (crate::defence::towers), by its cell: the seconds since its last arrow
// (it shoots once they reach DefenceRules::tower_fire_secs, kept there while nothing's in range),
// and the arrows it loosed, those that hit and the raiders they brought down.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct TowerState {
    pub cell: Cell,
    pub reload_secs: f32,
    pub loosed: u32,
    pub hits: u32,
    pub kills: u32,
}

impl TowerState {
    pub fn new(cell: Cell, rules: &DefenceRules) -> Self {
        // A new tower is ready to shoot.
        Self { cell, reload_secs: rules.tower_fire_secs, loosed: 0, hits: 0, kills: 0 }
    }
}

// Who loosed an arrow: a tower, by its cell, or a militia archer, by his fortress's base cell (its
// tally) and his id.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrowFrom {
    Tower(Cell),
    Archer { garrison: Cell, unit: UnitId },
}

// ----------------------------------------------
// MilitiaKind, GarrisonState
// ----------------------------------------------

// A militiaman's arm (docs/plans/defence.md, §5): a spearman closes in and strikes, an archer stands
// off and shoots arrows (§4a).
#[derive(Copy, Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MilitiaKind {
    Spearman,
    Archer,
}

impl MilitiaKind {
    pub const ALL: [MilitiaKind; 2] = [MilitiaKind::Spearman, MilitiaKind::Archer];

    pub fn name(self) -> &'static str {
        match self {
            Self::Spearman => "spearman",
            Self::Archer => "archer",
        }
    }
}

// A militiaman out of his garrison (on the map, with unit::task::UnitTaskDefend).
#[derive(Copy, Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct MilitiaOut {
    pub unit: UnitId,
    pub kind: MilitiaKind,
}

// A garrison's or fortress's militia (crate::defence::militia), by its base cell: the spearmen and
// archers it has trained (at home or out), the time towards the next, those out on the map, the
// rest it takes after some came back in before they'd come out again, and its tally: its militia
// who fell, its archers' arrows, and the hits and kills of its spearmen's strikes and its arrows.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct GarrisonState {
    pub cell: Cell,
    pub spearmen: u32,
    pub archers: u32,
    pub train_secs: f32,
    pub out: Vec<MilitiaOut>,
    pub rest_secs: f32,
    pub fallen: u32,
    pub loosed: u32,
    pub hits: u32,
    pub kills: u32,
}

impl GarrisonState {
    pub fn new(cell: Cell) -> Self {
        Self {
            cell,
            spearmen: 0,
            archers: 0,
            train_secs: 0.0,
            out: Vec::new(),
            rest_secs: 0.0,
            fallen: 0,
            loosed: 0,
            hits: 0,
            kills: 0,
        }
    }

    #[inline]
    pub fn trained(&self, kind: MilitiaKind) -> u32 {
        match kind {
            MilitiaKind::Spearman => self.spearmen,
            MilitiaKind::Archer => self.archers,
        }
    }

    #[inline]
    pub fn trained_mut(&mut self, kind: MilitiaKind) -> &mut u32 {
        match kind {
            MilitiaKind::Spearman => &mut self.spearmen,
            MilitiaKind::Archer => &mut self.archers,
        }
    }

    // Those of `kind` at home: trained and not out.
    #[inline]
    pub fn at_home(&self, kind: MilitiaKind) -> u32 {
        let out = self.out.iter().filter(|militia| militia.kind == kind).count() as u32;
        self.trained(kind).saturating_sub(out)
    }

    #[inline]
    pub fn total(&self) -> u32 {
        self.spearmen + self.archers
    }
}

// An arrow in flight (docs/plans/defence.md, §4a): no unit, tile or path search, only a short arc
// from where it was loosed to where it was aimed, flown with the simulation's clock. As it lands it
// hits its target if the target still stands within DefenceRules::arrow_hit_radius_cells of its
// mark (decision Q17: it misses only one that moved off its way), else it falls and is gone.
// Points are in continuous cells (a cell's centre at whole numbers), heights in logical px above
// level 0 (the ground's height included).
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Arrow {
    pub from: ArrowFrom,
    pub target: UnitId,
    pub start: [f32; 2],
    pub start_px: f32,
    pub end: [f32; 2],
    pub end_px: f32,
    pub flight_secs: f32,
    pub secs: f32,
    pub damage: u16,
}

impl Arrow {
    // How far through its flight it is, 0 to 1.
    #[inline]
    pub fn progress(&self) -> f32 {
        if self.flight_secs <= 0.0 { 1.0 } else { (self.secs / self.flight_secs).clamp(0.0, 1.0) }
    }

    #[inline]
    pub fn has_landed(&self) -> bool {
        self.secs >= self.flight_secs
    }

    // Where it is at `t` (0 to 1 of its flight), along the ground, and how high, in logical px: on a
    // straight line between its ends, lifted by a parabola peaking at `arc_px_per_cell` px for each
    // cell it flies.
    pub fn point_at(&self, t: f32, arc_px_per_cell: f32) -> ([f32; 2], f32) {
        let t = t.clamp(0.0, 1.0);
        let (dx, dy) = (self.end[0] - self.start[0], self.end[1] - self.start[1]);
        let distance = (dx * dx + dy * dy).sqrt();
        let at = [self.start[0] + dx * t, self.start[1] + dy * t];
        let height = self.start_px + (self.end_px - self.start_px) * t + 4.0 * arc_px_per_cell * distance * t * (1.0 - t);
        (at, height)
    }
}

// ----------------------------------------------
// DefenceNotice
// ----------------------------------------------

// What the message log hears of the defence (GameLoop::notify_defence; runtime only).
#[derive(Clone, PartialEq, Debug)]
pub enum DefenceNotice {
    // A wall piece gave way: a gap in its place.
    Breach {
        cell: Cell,
        tier: WallTier,
    },
    // A gatehouse gave way: its road runs through the gap.
    GateBroken {
        cell: Cell,
        tier: WallTier,
    },
    // A raid is coming (its first warning, then again a month before): its enemy key, kind, side
    // and size, and the months left; `entry` where it will come in (the minimap's ping); `watched`
    // while a working watchtower watches its side.
    RaidWarning {
        raid: String,
        enemy: Option<String>,
        kind: RaidKind,
        by_water: bool,
        side: Option<MapSide>,
        size: u32,
        months_left: u32,
        entry: Option<Cell>,
        watched: bool,
    },
    // A raid came onto the map at `entry`.
    RaidArrived {
        raid: String,
        enemy: Option<String>,
        kind: RaidKind,
        by_water: bool,
        side: Option<MapSide>,
        size: u32,
        entry: Cell,
    },
    // A raid's first killing of the city's people (one line a raid).
    Killing {
        raid: String,
        enemy: Option<String>,
        kind: RaidKind,
        cell: Cell,
    },
    // A raid's boat went down on the river stakes, `drowned` raiders with it (§7).
    BoatSunk {
        raid: String,
        enemy: Option<String>,
        cell: Cell,
        drowned: u32,
    },
    // A raid ended: everyone it sent left or fell.
    RaidEnded {
        record: RaidRecord,
        enemy: Option<String>,
        entry: Cell,
    },
}

// ----------------------------------------------
// CityDefence
// ----------------------------------------------

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct CityDefence {
    // A custom game with its Raids switch on: raids come at random (decision Q9), the next arriving
    // in `next_random_raid` (an ordinal month).
    random_raids: bool,
    next_random_raid: Option<u32>,
    // The raids to come, by arrival (then by the mission's order).
    scheduled: Vec<ScheduledRaid>,
    under_way: Vec<RaidUnderWay>,
    log: Vec<RaidRecord>,
    // Each wall cell's condition, in row order.
    walls: Vec<WallCondition>,
    // Each tower's reload and tally, in row order, and the arrows in flight, in the order loosed.
    towers: Vec<TowerState>,
    arrows: Vec<Arrow>,
    // Each garrison's and fortress's militia, in row order.
    garrisons: Vec<GarrisonState>,

    // For the message log (runtime only).
    #[serde(skip)]
    notices: Vec<DefenceNotice>,

    // The city's walkers under attack, who stand where they are (decision Q15): worked out from the
    // raiders' tasks on each step (crate::defence::raids::refresh_held), so runtime only; `held_fresh`
    // is false until the first time after a load.
    #[serde(skip)]
    held: Vec<UnitId>,
    #[serde(skip)]
    held_fresh: bool,

    // The raiders' tracks the minimap shows while a watchtower works (crate::defence::towers):
    // worked out every frame of a raid, so runtime only.
    #[serde(skip)]
    tracks: Vec<MinimapTrack>,
}

impl CityDefence {
    pub fn new() -> Self {
        Self::default()
    }

    // A game starts at `now` (an ordinal month): its mission's raids, or a custom game's random ones
    // (the first drawn from `rng` only then, so other games draw nothing).
    pub fn start(
        &mut self,
        mission: Option<&MissionDefenceDef>,
        random_raids: bool,
        now: u32,
        rules: &DefenceRules,
        rng: &mut impl Rng,
    ) {
        // A new game's raids; the walls, towers and garrisons on its map stay as they are.
        let walls = std::mem::take(&mut self.walls);
        let towers = std::mem::take(&mut self.towers);
        let garrisons = std::mem::take(&mut self.garrisons);
        *self = Self::new();
        self.walls = walls;
        self.towers = towers;
        self.garrisons = garrisons;
        if let Some(mission) = mission {
            for raid in &mission.raids {
                let arrives = now + raid.month;
                let warning = raid.warning_months.unwrap_or(rules.warning_months);
                self.scheduled.push(ScheduledRaid {
                    id: raid.id.clone(),
                    kind: raid.kind,
                    from: raid.from,
                    by_water: raid.by_water,
                    size: raid.size,
                    enemy: raid.enemy.clone(),
                    arrives,
                    warn_from: arrives.saturating_sub(warning).max(now),
                    warnings_sent: 0,
                });
            }
            self.scheduled.sort_by_key(|raid| raid.arrives); // A stable sort keeps the mission's order.
        }
        self.set_random_raids(random_raids, now, rules, rng);
    }

    // Turns a custom game's random raids on (the next drawn from `now`) or off.
    pub fn set_random_raids(&mut self, on: bool, now: u32, rules: &DefenceRules, rng: &mut impl Rng) {
        self.random_raids = on;
        self.next_random_raid = on.then(|| now + random_raid_months(rules, rng));
    }

    #[inline]
    pub fn random_raids(&self) -> bool {
        self.random_raids
    }

    #[inline]
    pub fn next_random_raid(&self) -> Option<u32> {
        self.next_random_raid
    }

    #[inline]
    pub fn scheduled(&self) -> &[ScheduledRaid] {
        &self.scheduled
    }

    #[inline]
    pub fn under_way(&self) -> &[RaidUnderWay] {
        &self.under_way
    }

    #[inline]
    pub fn log(&self) -> &[RaidRecord] {
        &self.log
    }

    #[inline]
    pub fn walls(&self) -> &[WallCondition] {
        &self.walls
    }

    #[inline]
    pub fn has_raids(&self) -> bool {
        self.random_raids || !self.scheduled.is_empty() || !self.under_way.is_empty()
    }

    #[inline]
    pub fn scheduled_mut(&mut self) -> &mut Vec<ScheduledRaid> {
        &mut self.scheduled
    }

    #[inline]
    pub fn under_way_mut(&mut self) -> &mut Vec<RaidUnderWay> {
        &mut self.under_way
    }

    #[inline]
    pub fn log_mut(&mut self) -> &mut Vec<RaidRecord> {
        &mut self.log
    }

    // A custom game's next random raid moves on to `arrives` (an ordinal month).
    #[inline]
    pub fn set_next_random_raid(&mut self, arrives: Option<u32>) {
        self.next_random_raid = arrives;
    }

    pub fn push_notice(&mut self, notice: DefenceNotice) {
        self.notices.push(notice);
    }

    // ----------------------
    // Walkers under attack:
    // ----------------------

    #[inline]
    pub fn is_held(&self, unit: UnitId) -> bool {
        !self.held.is_empty() && self.held.contains(&unit)
    }

    #[inline]
    pub fn held(&self) -> &[UnitId] {
        &self.held
    }

    // Whether the held walkers need working out (none were since a load).
    #[inline]
    pub fn held_stale(&self) -> bool {
        !self.held_fresh && !self.under_way.is_empty()
    }

    pub fn set_held(&mut self, held: Vec<UnitId>) {
        self.held = held;
        self.held_fresh = true;
    }

    // Moves a scheduled raid to arrive in `arrives` (an ordinal month), its first warning as far
    // before it as it was (automation's `defence.set`). False if there's no such raid.
    pub fn set_raid_arrival(&mut self, id: &str, arrives: u32) -> bool {
        let Some(raid) = self.scheduled.iter_mut().find(|raid| raid.id == id) else {
            return false;
        };
        let warning = raid.arrives - raid.warn_from;
        raid.arrives = arrives;
        raid.warn_from = arrives.saturating_sub(warning);
        raid.warnings_sent = 0;
        self.scheduled.sort_by_key(|raid| raid.arrives);
        true
    }

    // ----------------------
    // Walls:
    // ----------------------

    // Matches the walls' records to the map's wall pieces (`walls`: each cell and its tier, any
    // order): a piece kept keeps its condition (at most its tier's strength), a new piece or one of
    // another tier (drawn over in a stronger one) starts at its tier's full strength, and a piece
    // gone takes its record with it.
    pub fn sync_walls(&mut self, mut walls: Vec<(Cell, WallTier)>, rules: &DefenceRules) {
        walls.sort_by_key(|(cell, _)| row_order(*cell));
        let old = std::mem::take(&mut self.walls);
        self.walls = walls
            .into_iter()
            .map(|(cell, tier)| match old.binary_search_by_key(&row_order(cell), |wall| row_order(wall.cell)) {
                Ok(index) if old[index].tier == tier => {
                    let wall = old[index];
                    WallCondition { condition: wall.condition.min(tier.strength(rules)), ..wall }
                }
                _ => WallCondition { cell, tier, condition: tier.strength(rules), repaired: None },
            })
            .collect();
    }

    #[inline]
    fn wall_index(&self, cell: Cell) -> Result<usize, usize> {
        self.walls.binary_search_by_key(&row_order(cell), |wall| row_order(wall.cell))
    }

    #[inline]
    pub fn wall_at(&self, cell: Cell) -> Option<&WallCondition> {
        self.wall_index(cell).ok().map(|index| &self.walls[index])
    }

    // Sets a piece's condition, within 0 and its strength; false where there's no wall.
    pub fn set_wall_condition(&mut self, cell: Cell, condition: f32, rules: &DefenceRules) -> bool {
        let Ok(index) = self.wall_index(cell) else {
            return false;
        };
        let wall = &mut self.walls[index];
        wall.condition = condition.clamp(0.0, wall.strength(rules));
        true
    }

    // Lowers a piece's condition; the condition left (None where there's no wall). At 0 the caller
    // breaches it (crate::defence::damage_wall).
    pub fn damage_wall(&mut self, cell: Cell, amount: f32) -> Option<f32> {
        let index = self.wall_index(cell).ok()?;
        let wall = &mut self.walls[index];
        wall.condition = (wall.condition - amount.max(0.0)).max(0.0);
        Some(wall.condition)
    }

    // Mends a piece by the rules' share of its strength, at `now` (an ordinal month), once a month at
    // most; false where there's no wall, it's whole, or it was mended this month.
    pub fn repair_wall(&mut self, cell: Cell, now: u32, rules: &DefenceRules) -> bool {
        let Ok(index) = self.wall_index(cell) else {
            return false;
        };
        let wall = &mut self.walls[index];
        let strength = wall.strength(rules);
        if wall.condition >= strength || wall.repaired == Some(now) {
            return false;
        }
        wall.condition = (wall.condition + strength * rules.repair_share).min(strength);
        wall.repaired = Some(now);
        true
    }

    // A breached piece's (or gate's) record goes.
    pub fn remove_wall(&mut self, cell: Cell) -> Option<WallCondition> {
        let index = self.wall_index(cell).ok()?;
        Some(self.walls.remove(index))
    }

    // ----------------------
    // Towers and arrows:
    // ----------------------

    #[inline]
    pub fn towers(&self) -> &[TowerState] {
        &self.towers
    }

    #[inline]
    pub fn tower_at(&self, cell: Cell) -> Option<&TowerState> {
        self.tower_index(cell).ok().map(|index| &self.towers[index])
    }

    #[inline]
    fn tower_index(&self, cell: Cell) -> Result<usize, usize> {
        self.towers.binary_search_by_key(&row_order(cell), |tower| row_order(tower.cell))
    }

    // The tower at `cell`'s state, made (ready to shoot) if it has none yet.
    pub fn tower_mut(&mut self, cell: Cell, rules: &DefenceRules) -> &mut TowerState {
        let index = match self.tower_index(cell) {
            Ok(index) => index,
            Err(index) => {
                self.towers.insert(index, TowerState::new(cell, rules));
                index
            }
        };
        &mut self.towers[index]
    }

    // Keeps the states of the towers standing at `cells` (any order) only.
    pub fn retain_towers(&mut self, cells: &[Cell]) {
        self.towers.retain(|tower| cells.contains(&tower.cell));
    }

    #[inline]
    pub fn arrows(&self) -> &[Arrow] {
        &self.arrows
    }

    #[inline]
    pub fn arrows_mut(&mut self) -> &mut Vec<Arrow> {
        &mut self.arrows
    }

    // ----------------------
    // Garrisons:
    // ----------------------

    #[inline]
    pub fn garrisons(&self) -> &[GarrisonState] {
        &self.garrisons
    }

    #[inline]
    fn garrison_index(&self, cell: Cell) -> Result<usize, usize> {
        self.garrisons.binary_search_by_key(&row_order(cell), |garrison| row_order(garrison.cell))
    }

    #[inline]
    pub fn garrison_at(&self, cell: Cell) -> Option<&GarrisonState> {
        self.garrison_index(cell).ok().map(|index| &self.garrisons[index])
    }

    #[inline]
    pub fn garrison_at_mut(&mut self, cell: Cell) -> Option<&mut GarrisonState> {
        self.garrison_index(cell).ok().map(|index| &mut self.garrisons[index])
    }

    // The garrison at `cell`'s militia, made (none trained) if it has none yet.
    pub fn garrison_mut(&mut self, cell: Cell) -> &mut GarrisonState {
        let index = match self.garrison_index(cell) {
            Ok(index) => index,
            Err(index) => {
                self.garrisons.insert(index, GarrisonState::new(cell));
                index
            }
        };
        &mut self.garrisons[index]
    }

    // Keeps the militia of the garrisons standing at `cells` (any order) only.
    pub fn retain_garrisons(&mut self, cells: &[Cell]) {
        self.garrisons.retain(|garrison| cells.contains(&garrison.cell));
    }

    // The garrison a militiaman out on the map belongs to, if any.
    pub fn garrison_of_mut(&mut self, unit: UnitId) -> Option<&mut GarrisonState> {
        self.garrisons.iter_mut().find(|garrison| garrison.out.iter().any(|militia| militia.unit == unit))
    }

    #[inline]
    pub fn tracks(&self) -> &[MinimapTrack] {
        &self.tracks
    }

    pub fn set_tracks(&mut self, tracks: Vec<MinimapTrack>) {
        self.tracks = tracks;
    }

    pub fn take_notices(&mut self) -> Vec<DefenceNotice> {
        std::mem::take(&mut self.notices)
    }

    // Raids that ended without the palace lost (the `SurviveAttacks` goal) and those repelled.
    pub fn survived(&self) -> u32 {
        self.log.iter().filter(|raid| !raid.palace_lost).count() as u32
    }

    pub fn repelled(&self) -> u32 {
        self.log.iter().filter(|raid| raid.repelled()).count() as u32
    }

    // Whether the game knows raids: random ones, or raids to come, under way or over. The defence
    // drivers count only then (crate::ratings), as the floods' do only while the river floods.
    #[inline]
    pub fn faces_raids(&self) -> bool {
        self.has_raids() || !self.log.is_empty()
    }

    // Whether raiders destroyed the palace (or citadel) in a raid under way or over (decision Q10).
    pub fn palace_lost(&self) -> bool {
        self.under_way.iter().any(|raid| raid.palace_lost) || self.log.iter().any(|raid| raid.palace_lost)
    }

    // The palace destroyed while raids are under way: each counts it (crate::building::destruction).
    // Whether one was under way.
    pub fn record_palace_lost(&mut self) -> bool {
        for raid in &mut self.under_way {
            raid.palace_lost = true;
        }
        !self.under_way.is_empty()
    }

    // What the world stats count of it: the raids over, survived and repelled.
    pub fn tally(&self, stats: &mut WorldStats) {
        stats.defence.raids = self.log.len() as u32;
        stats.defence.survived = self.survived();
        stats.defence.repelled = self.repelled();
    }
}

#[inline]
fn row_order(cell: Cell) -> (i32, i32) {
    (cell.y, cell.x)
}

// Months until a custom game's next random raid: between DefenceRules' least and most years.
pub fn random_raid_months(rules: &DefenceRules, rng: &mut impl Rng) -> u32 {
    let min = rules.random_raid_min_years.max(1) * 12;
    let max = (rules.random_raid_max_years * 12).max(min);
    rng.random_range(min..=max)
}

// A random raid's size for a city of `population` (DefenceRules: a raider for so many residents,
// within its bounds).
pub fn random_raid_size(rules: &DefenceRules, population: u32) -> u32 {
    let min = rules.random_raid_min_size.max(1);
    (population / rules.residents_per_raider.max(1)).clamp(min, rules.random_raid_max_size.max(min))
}
