// Raids (docs/plans/defence.md, §2, §3, §3a; Phase 2): their warnings, arrival, raiders and end.
//
// The schedule (CityDefence::scheduled) is a mission's raids from its start, or a custom game's
// random ones (decision Q9). Each new month: a random raid is drawn into the schedule as its
// earliest warning comes due; a raid's first warning comes `warning_months` before it (a Warning
// message, an event popup, the minimap's ping where it will come in), `watch_months` more while a
// working watchtower watches its side of the map (crate::defence::towers), and again a month
// before; in its month it arrives: its entry is worked out (the middle of its side of the map's
// playable area, or its cell, on open ground) and its raiders come onto the map one at a time.
//
// The raiders walk by their task (unit::task::UnitTaskRaid). What they do where they stand is here,
// on each world step after its commands, the world unlocked (`step`): loot a store (goods) or a tax
// office (gold from the treasury, LedgerCategory::Plunder), strike a building (its collapse risk:
// at 100 it's destroyed, a house's residents with it) with a chance to set it alight, strike a wall
// piece or a closed gate until it gives way, and attack the city's walkers within their reach
// (decision Q14), who stand where they are while they're attacked (Q15: `held`). A walker who falls
// is a resident lost, from the house that gives his building its workers (Q16), and that building
// loses a worker; he lies where he fell for a while (a `fallen` unit). A raid turns back once enough
// of it has fallen or it has been on the map too long (Q7); it ends when every raider has left the
// map or fallen, and its record goes to the log. Gatehouses shut while a raider is near (Q5).

use common::coords::Cell;
use engine::log;

use crate::{
    building::{
        Building,
        BuildingKind,
        BuildingKindAndId,
        destruction::{self, Destruction},
        risks::RiskKind,
    },
    config::GameConfigs,
    pathfind::NodeKind as PathNodeKind,
    sim::{
        SimContextMut,
        calendar::CalendarDate,
        defence::{
            DefenceNotice,
            MapSide,
            RaidFrom,
            RaidKind,
            RaidRecord,
            RaidUnderWay,
            ScheduledRaid,
            random_raid_months,
            random_raid_size,
        },
        finance::LedgerCategory,
        resources::ResourceKind,
        risks::Disaster,
    },
    tile::{
        TileFlags,
        TileKind,
        TileMap,
        minimap::{MINIMAP_ICON_DEFAULT_LIFETIME, MinimapIcon},
        wall,
    },
    unit::{
        Unit,
        UnitId,
        UnitTaskHelper,
        config::UnitConfigKey,
        task::{
            LOOTED_STORES,
            RAIDER_NODE_KINDS,
            TREASURY_BUILDINGS,
            UnitTaskBuildMonument,
            UnitTaskDefend,
            UnitTaskDeliverToBuilding,
            UnitTaskDeliverToStorage,
            UnitTaskFallen,
            UnitTaskFetchFromStorage,
            UnitTaskHarvestWood,
            UnitTaskRaid,
            UnitTaskRaidState,
            UnitTaskRandomizedPatrol,
            UnitTaskRespond,
            within,
        },
    },
    world::object::{GameObject, Spawner},
};

// The minimap's ping where a raid will come in, and where it came in.
pub const RAID_ALERT_TINT: common::Color = common::Color::new(0.9, 0.2, 0.15, 1.0);

// ----------------------------------------------
// The schedule: warnings and arrivals
// ----------------------------------------------

// Each new month: a custom game's next random raid drawn into the schedule as its warning comes due,
// the warnings due, and the raids due arriving.
pub fn on_new_month(context: &SimContextMut, date: CalendarDate) {
    let now = date.ordinal_month();
    let rules = &GameConfigs::get().sim.defence;

    // Drawn as early as a watchtower could warn of it (its side is drawn with it).
    if context.defence().random_raids()
        && let Some(next) = context.defence().next_random_raid()
        && next.saturating_sub(rules.warning_months + rules.watch_months) <= now
    {
        let side = MapSide::ALL[context.random_range(0..MapSide::ALL.len())];
        let population = context.world().stats().population.total;
        let raid = ScheduledRaid {
            id: format!("random_{next}"),
            kind: RaidKind::Raiders,
            from: RaidFrom::Side(side),
            by_water: false,
            size: random_raid_size(rules, population),
            enemy: None,
            arrives: next.max(now),
            warn_from: next.saturating_sub(rules.warning_months).max(now),
            warnings_sent: 0,
        };
        let following = next.max(now) + random_raid_months(rules, context.rng_mut());
        let defence = context.defence_mut();
        defence.scheduled_mut().push(raid);
        defence.scheduled_mut().sort_by_key(|raid| raid.arrives);
        defence.set_next_random_raid(Some(following));
    }

    let mut index = 0;
    while index < context.defence().scheduled().len() {
        let raid = context.defence().scheduled()[index].clone();
        if now >= raid.arrives {
            context.defence_mut().scheduled_mut().remove(index);
            arrive(context, &raid, now);
            continue;
        }
        // The first warning, earlier while a working watchtower watches its side; then again a
        // month before, unless that was the first.
        let months_left = raid.months_left(now);
        let watched = super::towers::is_watched(context, raid.from);
        let early = if watched { rules.watch_months } else { 0 };
        let warning = if raid.warnings_sent == 0 {
            now + early >= raid.warn_from
        } else {
            raid.warnings_sent == 1 && months_left == 1
        };
        if warning {
            context.defence_mut().scheduled_mut()[index].warnings_sent += 1;
            warn(context, &raid, months_left, watched);
        }
        index += 1;
    }
}

fn warn(context: &SimContextMut, raid: &ScheduledRaid, months_left: u32, watched: bool) {
    let entry = raid_entry(context, raid).map(|(cell, _)| cell);
    if let Some(cell) = entry {
        context.minimap_mut().push_icon(MinimapIcon::Alert, cell, RAID_ALERT_TINT, MINIMAP_ICON_DEFAULT_LIFETIME * 2.0);
    }
    log::info!(log::channel!("defence"), "Raid '{}' warned: {} months left, {} raiders.", raid.id, months_left, raid.size);
    context.defence_mut().push_notice(DefenceNotice::RaidWarning {
        raid: raid.id.clone(),
        enemy: raid.enemy.clone(),
        kind: raid.kind,
        by_water: raid.by_water,
        side: side_of(raid.from),
        size: raid.size,
        months_left,
        entry,
        watched,
    });
}

// Where a raid comes in, and whether by water: by water at the open water on the map's edge on its
// side (crate::defence::naval), or on land where the map's edge has none.
fn raid_entry(context: &SimContextMut, raid: &ScheduledRaid) -> Option<(Cell, bool)> {
    if raid.by_water {
        if let Some(cell) = super::naval::boat_entry(context, raid.from) {
            return Some((cell, true));
        }
        log::warning!(log::channel!("defence"), "Raid '{}' finds no open water to come in by: it comes by land.", raid.id);
    }
    entry_cell(context.tile_map(), raid.from).map(|cell| (cell, false))
}

// A raid comes onto the map: its record under way, its first raider (or boat) on the next step.
pub fn arrive(context: &SimContextMut, raid: &ScheduledRaid, now: u32) {
    let rules = &GameConfigs::get().sim.defence;
    let Some((entry, by_water)) = raid_entry(context, raid) else {
        log::warning!(log::channel!("defence"), "Raid '{}' has nowhere to come in: it doesn't come.", raid.id);
        return;
    };
    context.minimap_mut().push_icon(MinimapIcon::Alert, entry, RAID_ALERT_TINT, MINIMAP_ICON_DEFAULT_LIFETIME * 2.0);
    log::info!(log::channel!("defence"), "Raid '{}' arrived at {entry}: {} raiders.", raid.id, raid.size);
    let defence = context.defence_mut();
    defence.under_way_mut().push(RaidUnderWay {
        id: raid.id.clone(),
        kind: raid.kind,
        enemy: raid.enemy.clone(),
        entry,
        by_water,
        boats: Vec::new(),
        launched: 0,
        boats_sunk: 0,
        size: raid.size.max(1),
        arrived: now,
        spawned: 0,
        raiders: Vec::new(),
        fallen: 0,
        left: 0,
        losses: Default::default(),
        palace_lost: false,
        secs: 0.0,
        spawn_timer: rules.raider_spawn_secs,
        retreating: false,
        killing_told: false,
    });
    defence.push_notice(DefenceNotice::RaidArrived {
        raid: raid.id.clone(),
        enemy: raid.enemy.clone(),
        kind: raid.kind,
        by_water,
        side: side_of(raid.from),
        size: raid.size,
        entry,
    });
}

fn side_of(from: RaidFrom) -> Option<MapSide> {
    match from {
        RaidFrom::Side(side) => Some(side),
        RaidFrom::Cell(_) => None,
    }
}

// Where a raid comes in: on its side of the map, the open ground nearest the middle of the playable
// area's edge (the ray from the map's middle along the side's grid axis); or near its cell. None if
// no open ground is found.
pub fn entry_cell(tile_map: &TileMap, from: RaidFrom) -> Option<Cell> {
    let size = tile_map.size_in_cells();
    let graph = tile_map.graph();
    let open = |cell: Cell| {
        tile_map.is_cell_within_playable_area(cell)
            && graph.node_kind(crate::pathfind::Node::new(cell)).is_some_and(|kind| {
                kind.intersects(RAIDER_NODE_KINDS) && !kind.intersects(PathNodeKind::Building | PathNodeKind::Wall)
            })
    };
    let near = |cell: Cell, radius: i32| -> Option<Cell> {
        for r in 0..=radius {
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx.abs().max(dy.abs()) != r {
                        continue;
                    }
                    let candidate = Cell::new(cell.x + dx, cell.y + dy);
                    if open(candidate) {
                        return Some(candidate);
                    }
                }
            }
        }
        None
    };
    match from {
        RaidFrom::Cell([x, y]) => near(Cell::new(x, y), 8),
        RaidFrom::Side(side) => {
            let (dx, dy) = match side {
                MapSide::North => (1, 0),
                MapSide::East => (0, -1),
                MapSide::South => (-1, 0),
                MapSide::West => (0, 1),
            };
            // Out from the middle to the playable area's edge along the side's axis...
            let middle = Cell::new(size.width / 2, size.height / 2);
            let mut edge = middle;
            let mut cell = middle;
            while tile_map.is_cell_within_bounds(cell) {
                if tile_map.is_cell_within_playable_area(cell) {
                    edge = cell;
                }
                cell = Cell::new(cell.x + dx, cell.y + dy);
            }
            // ...then back in from there to the first open ground, a little to either side.
            let mut cell = edge;
            while cell != middle {
                for offset in [0, 1, -1, 2, -2, 3, -3] {
                    let candidate = Cell::new(cell.x + offset * dy.abs(), cell.y + offset * dx.abs());
                    if open(candidate) {
                        return Some(candidate);
                    }
                }
                cell = Cell::new(cell.x - dx, cell.y - dy);
            }
            near(middle, 4)
        }
    }
}

// ----------------------------------------------
// Each world step
// ----------------------------------------------

// Whether the step has anything to do: a raid under way, or a gate shut since one.
pub fn is_active(context: &SimContextMut) -> bool {
    !context.defence().under_way().is_empty()
}

// A world step, after its commands: raiders come in, act where they stand, fall; raids turn back
// and end; gates shut and open; the walkers under attack are worked out.
pub fn step(context: &SimContextMut, delta_time_secs: f32) {
    let rules = &GameConfigs::get().sim.defence;
    let mut falls: Vec<(UnitId, usize)> = Vec::new();

    for raid_index in 0..context.defence().under_way().len() {
        if context.defence().under_way()[raid_index].by_water {
            // Its boats come in, land their raiders, take them off and sink on the stakes.
            super::naval::step_boats(context, raid_index, delta_time_secs);
        } else {
            spawn_raiders(context, raid_index, delta_time_secs);
        }

        // Turning back: too many fallen, or too long on the map.
        let raid = &context.defence().under_way()[raid_index];
        let turn_back = !raid.retreating
            && (raid.secs >= rules.raid_secs || raid.fallen as f32 >= (raid.size as f32 * rules.retreat_share).max(1.0));
        if turn_back {
            turn_raid_back(context, raid_index);
        }

        let raiders = context.defence().under_way()[raid_index].raiders.clone();
        for raider_id in raiders {
            let Some(raider) = context.find_unit_mut(raider_id) else {
                // Gone from the map: it left.
                let raid = &mut context.defence_mut().under_way_mut()[raid_index];
                raid.raiders.retain(|id| *id != raider_id);
                raid.left += 1;
                continue;
            };
            if raider.health() == 0 {
                falls.push((raider_id, raid_index));
                continue;
            }
            act(context, raider, raid_index, delta_time_secs, &mut falls);
        }
    }

    for (unit, raid_index) in falls {
        fall(context, unit, Some(raid_index));
    }

    end_raids(context);
    update_gates(context);
    refresh_held(context);
}

fn spawn_raiders(context: &SimContextMut, raid_index: usize, delta_time_secs: f32) {
    let rules = &GameConfigs::get().sim.defence;
    let raid = &mut context.defence_mut().under_way_mut()[raid_index];
    raid.secs += delta_time_secs;
    if raid.spawned >= raid.size || raid.retreating {
        return;
    }
    raid.spawn_timer += delta_time_secs;
    if raid.spawn_timer < rules.raider_spawn_secs {
        return;
    }
    raid.spawn_timer = 0.0;
    let (id, kind, entry) = (raid.id.clone(), raid.kind, raid.entry);
    match Spawner::new(context).try_spawn_unit_with_config(entry, UnitConfigKey::Raider) {
        Ok(unit) => {
            let task_id = context.task_manager_mut().new_task(UnitTaskRaid::new(&id, kind, entry));
            unit.assign_task(context.task_manager_mut(), task_id);
            let raid = &mut context.defence_mut().under_way_mut()[raid_index];
            raid.raiders.push(unit.id());
            raid.spawned += 1;
        }
        Err(err) => {
            log::warning!(log::channel!("defence"), "A raider of '{id}' couldn't come in at {entry}: {}", err.message);
            // It tries again next time; past the raid's time, it stops coming.
            let raid = &mut context.defence_mut().under_way_mut()[raid_index];
            if raid.secs >= rules.raid_secs {
                raid.size = raid.spawned;
            }
        }
    }
}

// The raid turns back (decision Q7): no more raiders come in, and each one walks back to its entry.
pub fn turn_raid_back(context: &SimContextMut, raid_index: usize) {
    let raid = &mut context.defence_mut().under_way_mut()[raid_index];
    if raid.retreating {
        return;
    }
    raid.retreating = true;
    raid.size = raid.spawned;
    log::info!(log::channel!("defence"), "Raid '{}' turns back.", raid.id);
    for raider_id in raid.raiders.clone() {
        if let Some(raider) = context.find_unit_mut(raider_id)
            && let Some(task) = raider.current_task_as_mut::<UnitTaskRaid>(context.task_manager_mut())
            && !task.retreating
        {
            task.retreating = true;
            task.victim = None;
            task.find_way();
            raider.follow_path(None);
        }
    }
}

// What a raider does where it stands, by its task's state.
fn act(
    context: &SimContextMut,
    raider: &mut Unit,
    raid_index: usize,
    delta_time_secs: f32,
    falls: &mut Vec<(UnitId, usize)>,
) {
    let rules = &GameConfigs::get().sim.defence;
    let raider_id = raider.id();
    let Some(task) = raider.current_task_as_mut::<UnitTaskRaid>(context.task_manager_mut()) else {
        return;
    };

    // A militiaman come up beside it while it loots or breaks its way through: it turns on him.
    if !task.retreating
        && matches!(task.state, UnitTaskRaidState::AtTarget | UnitTaskRaidState::AtWall)
        && let Some(militiaman) = nearest_militia(context, raider.cell(), 1)
    {
        task.victim = Some(militiaman);
        task.state = UnitTaskRaidState::Fighting;
        task.strike_timer = 0.0;
        raider.follow_path(None);
        raider.idle(context);
        return;
    }

    match task.state {
        UnitTaskRaidState::FindingWay | UnitTaskRaidState::Walking => {
            if task.retreating {
                return;
            }
            // A walker within its reach: it turns on him, and he stands where he is.
            if let Some(victim) = nearest_walker(context, raider.cell(), rules.raider_reach_cells, task.unreachable) {
                task.victim = Some(victim);
                task.state = UnitTaskRaidState::Fighting;
                task.strike_timer = 0.0;
                raider.follow_path(None);
                raider.idle(context);
            }
        }
        UnitTaskRaidState::Fighting => {
            let Some(victim_id) = task.victim else {
                return;
            };
            let Some(victim) = context.find_unit_mut(victim_id).filter(|unit| unit.health() > 0) else {
                task.victim = None;
                task.find_way();
                return;
            };
            if !within(raider.cell(), victim.cell(), 1) {
                return; // Still closing in.
            }
            let victim_cell = victim.cell();
            if !strike_due(raider, &mut task.strike_timer, delta_time_secs) {
                return;
            }
            raider.strike_toward(context, victim_cell);
            let damage = raider.config().damage.max(1);
            victim.set_health(victim.health().saturating_sub(damage));
            if victim.health() == 0 {
                task.victim = None;
                task.find_way();
                if !falls.iter().any(|(unit, _)| *unit == victim_id) {
                    falls.push((victim_id, raid_index));
                }
            }
        }
        UnitTaskRaidState::AtWall => {
            let Some(cell) = task.wall else {
                task.find_way();
                return;
            };
            if context.defence().wall_at(cell).is_none() {
                task.find_way(); // Gone: another broke it, or it was never there.
                return;
            }
            if !strike_due(raider, &mut task.strike_timer, delta_time_secs) {
                return;
            }
            raider.strike_toward(context, cell);
            let gate = wall::is_gatehouse(context.tile_map(), cell);
            let breached = super::damage_wall(context, cell, rules.raider_wall_damage);
            if breached != Some(false) {
                if breached == Some(true) && gate {
                    // A gatehouse broken is a building lost.
                    context.defence_mut().under_way_mut()[raid_index].losses.buildings_destroyed += 1;
                }
                task.find_way();
            }
        }
        UnitTaskRaidState::AtTarget => {
            let Some(target) = task.target else {
                task.find_way();
                return;
            };
            let Some(building) = context.find_building_mut(target.kind, target.id) else {
                task.find_way();
                return;
            };
            raid_building(context, raider_id, task, building, raid_index, delta_time_secs);
        }
    }
}

// Whether a strike is due: its timer runs on the step's time, a strike every `strike_secs`.
fn strike_due(raider: &Unit, timer: &mut f32, delta_time_secs: f32) -> bool {
    let every = raider.config().strike_secs.max(0.1);
    *timer += delta_time_secs;
    if *timer < every {
        return false;
    }
    *timer -= every;
    true
}

// At a building: loot it (goods from a store, gold through a tax office), else strike it.
fn raid_building(
    context: &SimContextMut,
    raider_id: UnitId,
    task: &mut UnitTaskRaid,
    building: &mut Building,
    raid_index: usize,
    delta_time_secs: f32,
) {
    let rules = &GameConfigs::get().sim.defence;
    let target = building.kind_and_id();

    // Goods: the good it holds most of, a load of it.
    if !task.carries_load() && building.is(LOOTED_STORES) {
        let most = building.stock().into_iter().filter(|item| item.count != 0).max_by_key(|item| item.count);
        if let Some(item) = most {
            let taken = building.remove_resources(item.kind, item.count.min(rules.raider_load.max(1)));
            if taken != 0 {
                task.load_kind = Some(item.kind);
                task.load = taken;
                let raid = &mut context.defence_mut().under_way_mut()[raid_index];
                raid.losses.goods_taken[item.kind.index()] += taken;
                log::info!(
                    log::channel!("defence"),
                    "A raider took {taken} {} from the {} at {}.",
                    item.kind.display_name().to_lowercase(),
                    building.notice_name().to_lowercase(),
                    building.base_cell()
                );
                set_alight(context, building);
                done_with(task, target, true);
                return;
            }
        }
    }

    // Gold: from the treasury, through a tax office.
    if !task.carries_load() && building.is(TREASURY_BUILDINGS) {
        let balance = context.finance().balance();
        if balance > 0 {
            let gold = (balance as u64).min(u64::from(rules.raider_gold.max(1))) as u32;
            context.finance_mut().spend(LedgerCategory::Plunder, gold);
            task.gold = gold;
            context.defence_mut().under_way_mut()[raid_index].losses.gold_taken += gold;
            log::info!(log::channel!("defence"), "A raider took {gold} gold from the treasury at {}.", building.base_cell());
            set_alight(context, building);
            done_with(task, target, true);
            return;
        }
    }

    // Strike it: its collapse risk climbs, and at the top it's destroyed.
    let Some(raider) = context.find_unit_mut(raider_id) else {
        return;
    };
    if !strike_due(raider, &mut task.strike_timer, delta_time_secs) {
        return;
    }
    raider.strike_toward(context, building.base_cell());
    task.strikes += 1;
    building.add_risk(RiskKind::Collapse, rules.raider_building_damage);
    if building.risks().get(RiskKind::Collapse) >= crate::building::risks::MAX_RISK && building.can_collapse() {
        destroy(context, building, raid_index);
        done_with(task, target, false);
        return;
    }
    set_alight(context, building);
    if task.strikes >= rules.raider_building_strikes.max(1) || building.is_burning() {
        done_with(task, target, false);
    }
}

// Done with a building: it moves on (home, once it carries a load).
fn done_with(task: &mut UnitTaskRaid, target: BuildingKindAndId, loaded: bool) {
    task.done.push(target);
    if loaded {
        task.retreating = true;
    }
    task.find_way();
}

// A raider's torch: the building catches fire by the rules' chance, from the simulation's RNG.
fn set_alight(context: &SimContextMut, building: &mut Building) {
    let chance = GameConfigs::get().sim.defence.raider_fire_chance;
    if chance > 0.0 && building.can_catch_fire() && context.random_range(0.0..1.0_f32) < chance {
        building.ignite_now(context);
    }
}

// Raiders bring a building down: its losses go to the raid (a house's residents), then M6 destroys
// it (rubble, its notice, the disasters, and the palace: destruction::destroy_building).
fn destroy(context: &SimContextMut, building: &mut Building, raid_index: usize) {
    let kind_and_id = building.kind_and_id();
    let is_house = building.is(BuildingKind::House);
    let residents = if is_house { building.population().map_or(0, |population| population.count()) } else { 0 };
    {
        // The palace's loss is destruction's to count, whatever brought it down.
        let raid = &mut context.defence_mut().under_way_mut()[raid_index];
        raid.losses.buildings_destroyed += 1;
        if is_house {
            raid.losses.houses_destroyed += 1;
            raid.losses.residents_lost += residents;
        }
    }
    if residents != 0 {
        let month = context.calendar().ordinal_month();
        context.risks_mut().record_disaster(Disaster::Deaths(residents), month);
    }
    destruction::destroy_building(context, kind_and_id, Destruction::Collapsed);
}

// The nearest of the city's walkers within `reach` cells of `cell` (diagonals counting as one), but
// for `except`; in the world's order where two are as near.
fn nearest_walker(context: &SimContextMut, cell: Cell, reach: i32, except: Option<UnitId>) -> Option<UnitId> {
    let mut nearest: Option<(i32, UnitId)> = None;
    context.world().for_each_unit(|unit| {
        if Some(unit.id()) != except && unit.health() > 0 && is_city_walker(unit) && within(cell, unit.cell(), reach) {
            let distance = (unit.cell().x - cell.x).abs().max((unit.cell().y - cell.y).abs());
            if nearest.is_none_or(|(best, _)| distance < best) {
                nearest = Some((distance, unit.id()));
            }
        }
        true
    });
    nearest.map(|(_, id)| id)
}

// The nearest militiaman standing within `reach` cells of `cell`.
fn nearest_militia(context: &SimContextMut, cell: Cell, reach: i32) -> Option<UnitId> {
    let mut nearest: Option<(i32, UnitId)> = None;
    for garrison in context.defence().garrisons() {
        for militia in &garrison.out {
            if let Some(unit) = context.find_unit(militia.unit).filter(|unit| unit.health() > 0)
                && within(cell, unit.cell(), reach)
            {
                let distance = (unit.cell().x - cell.x).abs().max((unit.cell().y - cell.y).abs());
                if nearest.is_none_or(|(best, _)| distance < best) {
                    nearest = Some((distance, unit.id()));
                }
            }
        }
    }
    nearest.map(|(_, id)| id)
}

// The city's walkers raiders attack (decision Q14): anyone walking its streets and land, militia
// among them, but not raiders, the fallen, ships or animals.
pub fn is_city_walker(unit: &Unit) -> bool {
    !matches!(
        unit.config().key(),
        UnitConfigKey::Raider
            | UnitConfigKey::RaiderBoat
            | UnitConfigKey::Fallen
            | UnitConfigKey::TradeShip
            | UnitConfigKey::Dog
            | UnitConfigKey::Bird
            | UnitConfigKey::Buffalo
    )
}

// ----------------------------------------------
// Falling
// ----------------------------------------------

// A unit falls (its health at 0): a raider lies where it fell, then is gone, and its raid counts it;
// one of the city's walkers is a resident lost (decision Q16: from the house that gives his building
// its workers, the nearest first, else the largest house; none for a settler or a partner's trader)
// and his building a worker, and he lies where he fell. `raid` is the raid that killed him (its
// losses), if any.
pub fn fall(context: &SimContextMut, unit_id: UnitId, raid: Option<usize>) {
    let rules = &GameConfigs::get().sim.defence;
    let Some(unit) = context.find_unit_mut(unit_id) else {
        return;
    };
    unit.set_health(0);
    let cell = unit.cell();

    if unit.is(UnitConfigKey::Raider) {
        let defence = context.defence_mut();
        if let Some(raid) = defence.under_way_mut().iter_mut().find(|raid| raid.raiders.contains(&unit_id)) {
            raid.raiders.retain(|id| *id != unit_id);
            raid.fallen += 1;
        }
        let task_id = context.task_manager_mut().new_task(UnitTaskFallen::new(rules.fallen_secs));
        unit.clear_inventory();
        unit.assign_task(context.task_manager_mut(), task_id);
        unit.fall_down(context);
        log::info!(log::channel!("defence"), "A raider fell at {cell}.");
        return;
    }

    if unit.is(UnitConfigKey::Fallen) {
        return;
    }

    // A militiaman (decision Q16, as any walker): a resident lost from his household and his garrison
    // a worker, and one fewer trained; he lies where he fell, in his own fall, for a while.
    if super::militia::is_militia_key(unit.config().key()) {
        let origin = walker_origin(context, unit);
        let lost = lose_resident(context, origin);
        if let Some(garrison) = context.defence_mut().garrison_of_mut(unit_id)
            && let Some(index) = garrison.out.iter().position(|militia| militia.unit == unit_id)
        {
            let militia = garrison.out.remove(index);
            let trained = garrison.trained_mut(militia.kind);
            *trained = trained.saturating_sub(1);
            garrison.fallen += 1;
        }
        if let Some(raid_index) = raid
            && let Some(raid) = context.defence_mut().under_way_mut().get_mut(raid_index)
        {
            raid.losses.militia_killed += 1;
            raid.losses.residents_lost += u32::from(lost);
        }
        if lost {
            let month = context.calendar().ordinal_month();
            context.risks_mut().record_disaster(Disaster::Deaths(1), month);
        }
        log::info!(
            log::channel!("defence"),
            "A {} of the militia fell at {cell}{}.",
            unit.name().to_lowercase(),
            if lost { ", a resident lost" } else { "" }
        );
        let task_id = context.task_manager_mut().new_task(UnitTaskFallen::new(rules.fallen_secs));
        unit.clear_inventory();
        unit.assign_task(context.task_manager_mut(), task_id);
        unit.fall_down(context);
        return;
    }

    let resident = !matches!(unit.config().key(), UnitConfigKey::Settler | UnitConfigKey::Trader);
    let origin = walker_origin(context, unit);
    let lost = resident && lose_resident(context, origin);
    if let Some(raid_index) = raid
        && let Some(raid) = context.defence_mut().under_way_mut().get_mut(raid_index)
    {
        raid.losses.walkers_killed += 1;
        raid.losses.residents_lost += u32::from(lost);
        if !raid.killing_told {
            raid.killing_told = true;
            let notice = DefenceNotice::Killing { raid: raid.id.clone(), enemy: raid.enemy.clone(), kind: raid.kind, cell };
            context.defence_mut().push_notice(notice);
        }
    }
    if lost {
        let month = context.calendar().ordinal_month();
        context.risks_mut().record_disaster(Disaster::Deaths(1), month);
    }
    log::info!(
        log::channel!("defence"),
        "The {} fell at {cell}{}.",
        unit.name(),
        if lost { ", a resident lost" } else { "" }
    );

    unit.clear_inventory();
    Spawner::new(context).despawn_unit(unit);
    lie_fallen(context, cell);
}

// A body where one of the city's walkers fell, for a while.
fn lie_fallen(context: &SimContextMut, cell: Cell) {
    let rules = &GameConfigs::get().sim.defence;
    if let Ok(body) = Spawner::new(context).try_spawn_unit_with_config(cell, UnitConfigKey::Fallen) {
        let task_id = context.task_manager_mut().new_task(UnitTaskFallen::new(rules.fallen_secs));
        body.assign_task(context.task_manager_mut(), task_id);
    }
}

// The building a walker works for: his task's origin (a patrol, an errand, a harvest, a response).
fn walker_origin(context: &SimContextMut, unit: &Unit) -> Option<BuildingKindAndId> {
    let tasks = context.task_manager();
    unit.current_task_as::<UnitTaskRandomizedPatrol>(tasks)
        .map(|task| task.origin_building)
        .or_else(|| unit.current_task_as::<UnitTaskDeliverToStorage>(tasks).map(|task| task.origin_building))
        .or_else(|| unit.current_task_as::<UnitTaskFetchFromStorage>(tasks).map(|task| task.origin_building))
        .or_else(|| unit.current_task_as::<UnitTaskHarvestWood>(tasks).map(|task| task.origin_building))
        .or_else(|| unit.current_task_as::<UnitTaskRespond>(tasks).map(|task| task.origin_building))
        .or_else(|| unit.current_task_as::<UnitTaskDefend>(tasks).map(|task| task.origin_building))
        .or_else(|| unit.current_task_as::<UnitTaskDeliverToBuilding>(tasks).map(|task| task.origin_building))
        .or_else(|| unit.current_task_as::<UnitTaskBuildMonument>(tasks).map(|task| task.origin_building))
        .filter(|origin| context.find_building(origin.kind, origin.id).is_some())
}

// A resident lost (decision Q16): from the house nearest `origin` among those giving it workers, who
// takes a worker from it with him; else from the largest house. False if the city has no one.
fn lose_resident(context: &SimContextMut, origin: Option<BuildingKindAndId>) -> bool {
    let world = context.world_mut();

    let mut house: Option<BuildingKindAndId> = None;
    if let Some(origin) = origin
        && let Some(employer) = context.find_building_mut(origin.kind, origin.id)
    {
        let origin_cell = employer.base_cell();
        let mut nearest: Option<(i32, BuildingKindAndId)> = None;
        if let Some(workers) = employer.workers()
            && let Some(employer_workers) = workers.as_employer()
        {
            employer_workers.for_each_employee_household(world, |household, count| {
                if count != 0 {
                    let distance = household.base_cell().manhattan_distance(origin_cell);
                    if nearest.is_none_or(|(best, _)| distance < best) {
                        nearest = Some((distance, household.kind_and_id()));
                    }
                }
                true
            });
        }
        if let Some((_, household)) = nearest {
            // His building loses the worker he was, back to his house's idle hands, then gone.
            if employer.remove_workers(1, household) != 0
                && let Some(home) = context.find_building_mut(household.kind, household.id)
            {
                home.add_workers(1, origin);
            }
            house = Some(household);
        }
    }

    if house.is_none() {
        let mut largest: Option<(u32, BuildingKindAndId)> = None;
        context.world().for_each_building(BuildingKind::House, |building| {
            let count = building.population().map_or(0, |population| population.count());
            if count != 0 && largest.is_none_or(|(best, _)| count > best) {
                largest = Some((count, building.kind_and_id()));
            }
            true
        });
        house = largest.map(|(_, house)| house);
    }

    let Some(house) = house else {
        return false;
    };
    let Some(home) = context.find_building_mut(house.kind, house.id) else {
        return false;
    };
    let home_context = home.new_context_mut(context);
    let lost = home.as_house_mut().lose_resident(&home_context);
    if lost {
        context.labour_mut().request_allocation();
    }
    lost
}

// ----------------------------------------------
// A raid's end, the gates, the walkers held
// ----------------------------------------------

// Raids whose raiders have all left or fallen end: their records go to the log.
fn end_raids(context: &SimContextMut) {
    let now = context.calendar().ordinal_month();
    let mut index = 0;
    while index < context.defence().under_way().len() {
        if !context.defence().under_way()[index].is_over() {
            index += 1;
            continue;
        }
        let raid = context.defence_mut().under_way_mut().remove(index);
        end_raid(context, raid, now);
    }
}

// Ends the raids under way (or the one with the id) at once: their raiders leave the map, and their
// records go to the log (automation's `defence.end_raid`).
pub fn end_raids_now(context: &SimContextMut, id: Option<&str>, now: u32) {
    let mut index = 0;
    while index < context.defence().under_way().len() {
        if id.is_some_and(|id| context.defence().under_way()[index].id != id) {
            index += 1;
            continue;
        }
        let mut raid = context.defence_mut().under_way_mut().remove(index);
        for raider_id in std::mem::take(&mut raid.raiders) {
            if let Some(raider) = context.find_unit_mut(raider_id) {
                raider.clear_inventory();
                Spawner::new(context).despawn_unit(raider);
                raid.left += 1;
            }
        }
        for boat in std::mem::take(&mut raid.boats) {
            if let Some(unit) = context.find_unit_mut(boat.unit) {
                Spawner::new(context).despawn_unit(unit);
            }
            raid.spawned += boat.aboard;
            raid.left += boat.aboard;
        }
        raid.size = raid.spawned;
        end_raid(context, raid, now);
    }
    update_gates(context);
    refresh_held(context);
}

pub fn end_raid(context: &SimContextMut, raid: RaidUnderWay, now: u32) {
    let record = RaidRecord {
        id: raid.id.clone(),
        kind: raid.kind,
        by_water: raid.by_water,
        size: raid.spawned,
        arrived: raid.arrived,
        ended: now,
        fallen: raid.fallen,
        losses: raid.losses,
        palace_lost: raid.palace_lost,
        boats_sunk: raid.boats_sunk,
    };
    log::info!(
        log::channel!("defence"),
        "Raid '{}' ended: {} fell, {} left; {} killed, {} buildings destroyed.",
        record.id,
        record.fallen,
        raid.left,
        record.losses.walkers_killed,
        record.losses.buildings_destroyed
    );
    let defence = context.defence_mut();
    defence.log_mut().push(record.clone());
    defence.push_notice(DefenceNotice::RaidEnded { record, enemy: raid.enemy, entry: raid.entry });
    if defence.under_way().is_empty() {
        defence.set_tracks(Vec::new()); // The minimap tracks no one any more (crate::defence::towers).
    }
}

// Gatehouses shut while a raider is within `gate_close_cells` of them (decision Q5), and open again.
fn update_gates(context: &SimContextMut) {
    let rules = &GameConfigs::get().sim.defence;
    let mut raiders: Vec<Cell> = Vec::new();
    for raid in context.defence().under_way() {
        for id in &raid.raiders {
            if let Some(unit) = context.find_unit(*id) {
                raiders.push(unit.cell());
            }
        }
    }
    let gates: Vec<Cell> = context
        .defence()
        .walls()
        .iter()
        .map(|wall| wall.cell)
        .filter(|cell| wall::is_gatehouse(context.tile_map(), *cell))
        .collect();
    for cell in gates {
        let close = raiders.iter().any(|raider| within(*raider, cell, rules.gate_close_cells));
        set_gate_closed(context.tile_map_mut(), cell, close);
    }
}

pub fn set_gate_closed(tile_map: &mut TileMap, cell: Cell, closed: bool) {
    let is_closed = tile_map
        .try_tile_from_layer(cell, crate::tile::TileMapLayerKind::Objects)
        .is_some_and(|tile| tile.has_flags(TileFlags::GateClosed));
    if is_closed != closed {
        tile_map.set_tile_flags(cell, TileKind::Building, TileFlags::GateClosed, closed);
    }
}

// The city's walkers under attack: those raiders fight (decision Q15). They stand where they are.
pub fn refresh_held(context: &SimContextMut) {
    let mut held: Vec<UnitId> = Vec::new();
    for raid in context.defence().under_way() {
        for id in &raid.raiders {
            if let Some(raider) = context.find_unit(*id)
                && let Some(task) = raider.current_task_as::<UnitTaskRaid>(context.task_manager())
                && task.state == UnitTaskRaidState::Fighting
                && let Some(victim) = task.victim
                && !held.contains(&victim)
            {
                held.push(victim);
            }
        }
    }
    context.defence_mut().set_held(held);
}

// What the goods a raid took come to, by good (for its end's message).
pub fn goods_taken(record: &RaidRecord) -> Vec<(ResourceKind, u32)> {
    ResourceKind::all()
        .iter()
        .filter_map(|good| {
            let count = record.losses.goods_taken[good.index()];
            (count != 0).then_some((good, count))
        })
        .collect()
}

// Forgets the walkers a building sent out that are gone without coming back (fallen to a raider).
pub fn forget_if_gone<T: UnitTaskHelper>(helper: &mut T, context: &crate::sim::SimContext) {
    if helper.is_spawned() && helper.try_unit(context).is_none() {
        helper.reset();
    }
}
