use common::{Size, coords::Cell};
use game::{
    building::{BuildingKind, BuildingKindAndId, construction::ConstructionMode, risks::RiskKind},
    campaign::config::MissionDefenceDef,
    cheats,
    config::{DefenceRules, GameConfigs},
    debug::game_object_debug::GameObjectDebugVarRef,
    defence,
    labour,
    menu::{PlaceOrClearResult, RoadSegmentError, TilePlacement},
    pathfind::{Graph, Node, NodeKind, SearchResult},
    sim::{
        RandomGenerator,
        SimCmdQueue,
        calendar::CalendarDate,
        defence::{
            ArrowFrom,
            CityDefence,
            DefenceNotice,
            MapSide,
            MilitiaKind,
            RaidFrom,
            RaidKind,
            ScheduledRaid,
            WallTier,
            random_raid_size,
        },
        resources::ResourceKind,
    },
    tile::{
        TileFlags,
        TileGameObjectHandle,
        TileKind,
        TileMapLayerKind,
        bridge::{self, BridgeRefusal},
        road::{self, RoadKind},
        rubble,
        wall,
    },
    undo_redo,
    unit::{
        UnitId,
        config::{DEFAULT_MAX_HEALTH, UnitConfigKey},
        task::{UnitTaskDefend, UnitTaskDefendState, UnitTaskFallen, UnitTaskRaid, UnitTaskRaidBoat, UnitTaskRaidState},
    },
    world::object::{GameObject, Spawner},
};
use rand::{Rng, SeedableRng};
use serde_json::json;

mod test_utils;
use test_utils::TestEnvironment;

// ----------------------------------------------
// Defence and attacks (docs/plans/defence.md), Phase 0: the data and the state.
// ----------------------------------------------

fn main() {
    test_utils::run_tests("Defence", &[
        test_utils::test_fn!(test_mission_raids_parse),
        test_utils::test_fn!(test_mission_raid_problems),
        test_utils::test_fn!(test_start_schedules_the_missions_raids),
        test_utils::test_fn!(test_random_raids),
        test_utils::test_fn!(test_games_without_random_raids_draw_nothing),
        test_utils::test_fn!(test_moving_a_raid),
        test_utils::test_fn!(test_random_raid_size),
        test_utils::test_fn!(test_saved_shape_matches_the_migration),
        test_utils::test_fn!(test_units_spawn_with_full_health),
        test_utils::test_fn!(test_defence_building_kinds),
        test_utils::test_fn!(test_object_handles_hold_wide_kinds),
        test_utils::test_fn!(test_campaigns_still_validate),
        // Phase 1: walls and gatehouses.
        test_utils::test_fn!(test_wall_pieces_join),
        test_utils::test_fn!(test_walls_go_on_open_land_only),
        test_utils::test_fn!(test_walls_block_searches),
        test_utils::test_fn!(test_walls_block_searches_after_a_load),
        test_utils::test_fn!(test_gatehouse_lets_the_city_through),
        test_utils::test_fn!(test_gatehouse_needs_a_wall_either_side),
        test_utils::test_fn!(test_gatehouse_on_a_wall_piece),
        test_utils::test_fn!(test_gatehouse_in_a_gap_of_open_land),
        test_utils::test_fn!(test_roads_dont_cross_walls),
        test_utils::test_fn!(test_road_drawn_through_a_gatehouse),
        test_utils::test_fn!(test_undoing_a_gatehouse_on_a_wall),
        test_utils::test_fn!(test_clearing_a_gatehouse),
        test_utils::test_fn!(test_stronger_tier_replaces_a_weaker),
        test_utils::test_fn!(test_clearing_a_piece),
        test_utils::test_fn!(test_undoing_a_wall),
        test_utils::test_fn!(test_undoing_a_stronger_tier),
        test_utils::test_fn!(test_damage_shows_cracks_and_breaches),
        test_utils::test_fn!(test_breached_cell_opens),
        test_utils::test_fn!(test_builders_repair_walls),
        test_utils::test_fn!(test_wall_records_follow_the_map),
        test_utils::test_fn!(test_walls_round_trip_a_save),
        // Phase 2: raids and raiders.
        test_utils::test_fn!(test_raid_warnings_and_arrival),
        test_utils::test_fn!(test_raid_entries),
        test_utils::test_fn!(test_raiders_come_in_one_at_a_time),
        test_utils::test_fn!(test_raiders_loot_a_store_and_leave),
        test_utils::test_fn!(test_raiders_take_gold_through_a_tax_office),
        test_utils::test_fn!(test_raiders_go_round_a_wall),
        test_utils::test_fn!(test_raiders_break_the_weakest_stretch),
        test_utils::test_fn!(test_breaking_a_closed_gate),
        test_utils::test_fn!(test_gate_shuts_while_raiders_are_near),
        test_utils::test_fn!(test_walker_under_attack_stands_and_falls),
        test_utils::test_fn!(test_raiders_destroy_a_house),
        test_utils::test_fn!(test_raid_turns_back_after_its_losses),
        test_utils::test_fn!(test_raid_end_message),
        test_utils::test_fn!(test_random_raid_comes_with_a_warning),
        // Phase 3: towers and the watchtower.
        test_utils::test_fn!(test_tower_goes_on_or_beside_a_wall),
        test_utils::test_fn!(test_undoing_a_tower_on_a_wall),
        test_utils::test_fn!(test_tower_takes_its_walls_look),
        test_utils::test_fn!(test_tower_shoots_the_nearest_raider_in_range),
        test_utils::test_fn!(test_tower_reaches_further_from_high_ground),
        test_utils::test_fn!(test_raiders_climb_by_the_ramp),
        test_utils::test_fn!(test_unstaffed_tower_doesnt_shoot),
        test_utils::test_fn!(test_arrow_misses_a_raider_that_moved),
        test_utils::test_fn!(test_arrow_leads_a_walking_raider),
        test_utils::test_fn!(test_arrows_survive_a_save),
        test_utils::test_fn!(test_towers_bring_raiders_down),
        test_utils::test_fn!(test_watchtower_lengthens_the_warning),
        test_utils::test_fn!(test_watchtower_tracks_the_approach),
        // Phase 4: garrisons, fortresses, militia and weapons.
        test_utils::test_fn!(test_weapons_workshop_makes_weapons),
        test_utils::test_fn!(test_storage_yards_take_weapons),
        test_utils::test_fn!(test_garrison_trains_with_weapons),
        test_utils::test_fn!(test_fortress_trains_spearmen_and_archers),
        test_utils::test_fn!(test_militia_sally_fight_and_come_home),
        test_utils::test_fn!(test_militia_stay_in_for_raiders_beyond_reach),
        test_utils::test_fn!(test_archers_shoot_from_range),
        test_utils::test_fn!(test_raiders_turn_on_militia_beside_them),
        test_utils::test_fn!(test_fallen_militiaman_is_trained_again),
        test_utils::test_fn!(test_militia_and_towers_repel_a_raid),
        test_utils::test_fn!(test_militia_survive_a_save),
        // Phase 5: ratings, goals, failure and the UI.
        test_utils::test_fn!(test_goals_count_raids_survived_and_repelled),
        test_utils::test_fn!(test_defence_drivers_count_only_with_raids),
        test_utils::test_fn!(test_attacks_drivers_read_the_log),
        test_utils::test_fn!(test_the_palace_lost_in_a_raid),
        test_utils::test_fn!(test_the_city_falls_where_the_mission_says),
        test_utils::test_fn!(test_the_defence_lens),
        test_utils::test_fn!(test_raider_and_gatehouse_panels),
        test_utils::test_fn!(test_the_shipped_defence_mission),
        // Phase 6: water defences and bridges.
        test_utils::test_fn!(test_bridge_spans_the_river),
        test_utils::test_fn!(test_bridge_refusals),
        test_utils::test_fn!(test_bridge_over_a_canal_keeps_its_water),
        test_utils::test_fn!(test_clearing_and_undoing_a_bridge),
        test_utils::test_fn!(test_bridge_that_cuts_off_the_docks_is_refused),
        test_utils::test_fn!(test_bridges_carry_walkers_over_water),
        test_utils::test_fn!(test_moat_is_a_canal_from_the_defence_grid),
        test_utils::test_fn!(test_raiders_wade_a_canal_but_not_a_moat),
        test_utils::test_fn!(test_river_stakes_stand_on_open_water),
        test_utils::test_fn!(test_raid_by_water_lands_raids_and_leaves),
        test_utils::test_fn!(test_stakes_hole_and_sink_a_boat),
        test_utils::test_fn!(test_a_line_of_stakes_lands_them_short),
    ]);
}

// ----------------------------------------------
// Helpers
// ----------------------------------------------

fn def(value: serde_json::Value) -> MissionDefenceDef {
    serde_json::from_value(value).expect("a valid defence block")
}

// Two raids out of order: one from the west edge with the rules' warning, a war party at a cell
// with three months' warning.
fn two_raids() -> MissionDefenceDef {
    def(json!({
        "raids": [
            { "id": "second", "month": 30, "from": [5, 60], "kind": "war_party", "size": 20, "warning_months": 3,
              "enemy": "enemy.kambara_raiders" },
            { "id": "first", "month": 18, "from": "west", "size": 8 },
        ]
    }))
}

fn rng() -> RandomGenerator {
    RandomGenerator::seed_from_u64(7)
}

// ----------------------------------------------
// Tests
// ----------------------------------------------

// A mission's `defence` block: a raid from a side or a cell, its kind (raiders by default), size,
// warning and enemy; unknown fields refused.
fn test_mission_raids_parse() {
    let defence = two_raids();
    assert_eq!(defence.raids.len(), 2);
    let second = &defence.raids[0];
    assert!(second.from == RaidFrom::Cell([5, 60]));
    assert!(second.kind == RaidKind::WarParty);
    assert_eq!(second.warning_months, Some(3));
    assert_eq!(second.enemy.as_deref(), Some("enemy.kambara_raiders"));
    let first = &defence.raids[1];
    assert!(first.from == RaidFrom::Side(MapSide::West));
    assert!(first.kind == RaidKind::Raiders, "raiders by default");
    assert_eq!(first.warning_months, None);
    assert!(defence.problems().is_empty(), "{:?}", defence.problems());

    let unknown = serde_json::from_value::<MissionDefenceDef>(json!({
        "raids": [{ "id": "a", "month": 1, "from": "north", "size": 1, "colour": "red" }]
    }));
    assert!(unknown.is_err(), "an unknown field is refused");
    let bad_side = serde_json::from_value::<MissionDefenceDef>(json!({
        "raids": [{ "id": "a", "month": 1, "from": "up", "size": 1 }]
    }));
    assert!(bad_side.is_err(), "a side that isn't north, east, south or west is refused");
}

fn test_mission_raid_problems() {
    let defence = def(json!({
        "raids": [
            { "id": "", "month": 3, "from": "east", "size": 2 },
            { "id": "Bad-Id", "month": 3, "from": "east", "size": 2 },
            { "id": "twice", "month": 3, "from": "east", "size": 2 },
            { "id": "twice", "month": 4, "from": "east", "size": 2 },
            { "id": "at_start", "month": 0, "from": "east", "size": 2 },
            { "id": "nobody", "month": 3, "from": "east", "size": 0 },
            { "id": "early_warning", "month": 2, "from": "east", "size": 2, "warning_months": 3 },
            { "id": "off_map", "month": 3, "from": [-1, 4], "size": 2 },
        ]
    }));
    let problems = defence.problems();
    let has = |text: &str| problems.iter().any(|problem| problem.contains(text));
    assert!(has("id '' must be"), "{problems:?}");
    assert!(has("id 'Bad-Id' must be"), "{problems:?}");
    assert!(has("two raids with the id 'twice'"), "{problems:?}");
    assert!(has("'at_start' arrives in month 0"), "{problems:?}");
    assert!(has("'nobody' sends no raiders"), "{problems:?}");
    assert!(has("'early_warning' is warned of 3 months ahead"), "{problems:?}");
    assert!(has("'off_map' comes from [-1, 4]"), "{problems:?}");
    assert_eq!(problems.len(), 7, "{problems:?}");
}

// A mission's raids are scheduled from its start, by arrival, each warned of its warning months
// ahead (the rules' when it doesn't say).
fn test_start_schedules_the_missions_raids() {
    let rules = DefenceRules::default();
    let mut defence = CityDefence::new();
    let now = 12 * 20; // Year 20, month 1.
    defence.start(Some(&two_raids()), false, now, &rules, &mut rng());

    let scheduled = defence.scheduled();
    assert_eq!(scheduled.len(), 2);
    assert_eq!(scheduled[0].id, "first", "by arrival");
    assert_eq!(scheduled[0].arrives, now + 18);
    assert_eq!(scheduled[0].warn_from, now + 18 - rules.warning_months);
    assert_eq!(scheduled[0].months_left(now), 18);
    assert_eq!(scheduled[1].id, "second");
    assert_eq!(scheduled[1].arrives, now + 30);
    assert_eq!(scheduled[1].warn_from, now + 27);
    assert!(scheduled[1].kind == RaidKind::WarParty && scheduled[1].size == 20);
    assert!(!defence.random_raids() && defence.next_random_raid().is_none());
    assert!(defence.has_raids());
    assert!(defence.under_way().is_empty() && defence.log().is_empty() && defence.walls().is_empty());

    // A game without a block has none, and starting again forgets the last game's.
    defence.start(None, false, now, &rules, &mut rng());
    assert!(defence.scheduled().is_empty() && !defence.has_raids());
}

// A custom game with its Raids switch on: the next raid between the rules' least and most years
// away, drawn from the simulation's RNG; off, none.
fn test_random_raids() {
    let rules = DefenceRules::default();
    let now = 100;
    for seed in 0..32 {
        let mut defence = CityDefence::new();
        defence.start(None, true, now, &rules, &mut RandomGenerator::seed_from_u64(seed));
        assert!(defence.random_raids() && defence.has_raids());
        let next = defence.next_random_raid().expect("a next random raid");
        let months = next - now;
        assert!(
            (rules.random_raid_min_years * 12..=rules.random_raid_max_years * 12).contains(&months),
            "{months} months away"
        );
    }
    let mut defence = CityDefence::new();
    defence.start(None, true, now, &rules, &mut rng());
    defence.set_random_raids(false, now, &rules, &mut rng());
    assert!(!defence.random_raids() && defence.next_random_raid().is_none());
    // The same seed gives the same raid: the simulation stays deterministic.
    let mut a = CityDefence::new();
    let mut b = CityDefence::new();
    a.start(None, true, now, &rules, &mut rng());
    b.start(None, true, now, &rules, &mut rng());
    assert_eq!(a.next_random_raid(), b.next_random_raid());
}

// A mission's raids and a game without random raids draw nothing from the RNG, so starting them
// changes nothing that follows.
fn test_games_without_random_raids_draw_nothing() {
    let rules = DefenceRules::default();
    let mut untouched = rng();
    let mut used = rng();
    CityDefence::new().start(Some(&two_raids()), false, 0, &rules, &mut used);
    CityDefence::new().start(None, false, 0, &rules, &mut used);
    assert_eq!(untouched.random::<u64>(), used.random::<u64>());
}

fn test_moving_a_raid() {
    let rules = DefenceRules::default();
    let mut defence = CityDefence::new();
    defence.start(Some(&two_raids()), false, 0, &rules, &mut rng());
    assert!(defence.set_raid_arrival("second", 5));
    let second = &defence.scheduled()[0];
    assert_eq!(second.id, "second", "the schedule stays by arrival");
    assert_eq!(second.arrives, 5);
    assert_eq!(second.warn_from, 2, "warned as far ahead as before");
    assert!(!defence.set_raid_arrival("none", 5));
}

fn test_random_raid_size() {
    let rules = DefenceRules::default();
    assert_eq!(random_raid_size(&rules, 0), rules.random_raid_min_size);
    assert_eq!(random_raid_size(&rules, rules.residents_per_raider * 10), 10);
    assert_eq!(random_raid_size(&rules, 1_000_000), rules.random_raid_max_size);
}

// The state as a save writes it, before any raid: what the migration scripts add to a save's `sim`
// (crates/tools/save-migration-scripts/v19_to_v20.py, EMPTY_DEFENCE; v20_to_v21.py, the towers and
// arrows).
fn test_saved_shape_matches_the_migration() {
    let saved = serde_json::to_value(CityDefence::new()).unwrap();
    assert_eq!(
        saved,
        json!({
            "random_raids": false,
            "next_random_raid": null,
            "scheduled": [],
            "under_way": [],
            "log": [],
            "walls": [],
            "towers": [],
            "arrows": [],
            "garrisons": [],
        })
    );
    let back: CityDefence = serde_json::from_value(saved).unwrap();
    assert!(!back.has_raids());
}

// Every unit spawns with its config's max_health (100 for all so far, as the migration gives
// saved units); set_health keeps within it.
fn test_units_spawn_with_full_health() {
    let mut env = TestEnvironment::new();
    test_utils::fill_terrain(&mut env, "grass");
    for (k, config) in [UnitConfigKey::Settler, UnitConfigKey::Runner, UnitConfigKey::Buffalo].into_iter().enumerate() {
        let id = test_utils::spawn_unit(&mut env, Cell::new(8 + k as i32, 8), config);
        let unit = test_utils::find_unit(&env, id);
        assert_eq!(unit.max_health(), DEFAULT_MAX_HEALTH);
        assert_eq!(unit.health(), unit.max_health(), "{config:?} spawns at full health");
        let unit = env.world.find_unit_mut(id).unwrap();
        unit.set_health(40);
        assert_eq!(unit.health(), 40);
        unit.set_health(u16::MAX);
        assert_eq!(unit.health(), DEFAULT_MAX_HEALTH, "no more than its max");
    }
    assert_eq!(GameConfigs::get().sim.defence.warning_months, DefenceRules::default().warning_months);
}

// The defence's buildings are services, past the 27 kinds before them (BuildingKind is a u64 now).
fn test_defence_building_kinds() {
    let defences = BuildingKind::defences();
    assert_eq!(defences.bits().count_ones(), 6);
    for kind in defences.iter() {
        assert!(BuildingKind::services().contains(kind), "{kind} is a service");
    }
    assert_eq!(BuildingKind::Fortress.bits(), 1 << 31);
    assert_eq!(BuildingKind::RiverStakes.bits(), 1 << 32, "past a u32's bits (Phase 6)");
    // Room left for more past the last kind (the monuments' took bit 33).
    let next = 1u64 << BuildingKind::count();
    assert!(!BuildingKind::all().intersects(BuildingKind::from_bits_retain(next)), "room left for more");
}

// A tile's handle holds a building's kind in a u64, any bit of it; a handle saved before (a u32's
// numbers, the invalid one u32::MAX) reads as it did.
fn test_object_handles_hold_wide_kinds() {
    let handle = TileGameObjectHandle::new_building(3, BuildingKind::Fortress.bits());
    assert!(handle.is_valid());
    assert!(BuildingKind::from_game_object_handle(handle) == BuildingKind::Fortress);
    let wide = TileGameObjectHandle::new_building(3, 1 << 40);
    assert!(wide.is_valid() && wide.kind() == 1 << 40, "a kind past 32 bits fits");

    let saved_house: TileGameObjectHandle =
        serde_json::from_value(json!({ "index": 5, "kind_or_generation": BuildingKind::House.bits() })).unwrap();
    assert!(saved_house.is_valid());
    assert!(BuildingKind::from_game_object_handle(saved_house) == BuildingKind::House);
    let saved_invalid: TileGameObjectHandle =
        serde_json::from_value(json!({ "index": 4294967295u64, "kind_or_generation": 4294967295u64 })).unwrap();
    assert!(!saved_invalid.is_valid(), "an old save's invalid handle stays invalid");
    assert!(!TileGameObjectHandle::invalid().is_valid());
    let unit = TileGameObjectHandle::new_unit(2, 9);
    assert!(unit.is_valid() && unit.generation() == 9);
}

// The shipped campaigns load and pass their checks, `defence` blocks included.
fn test_campaigns_still_validate() {
    use game::campaign::config::CampaignConfigs;
    if !CampaignConfigs::is_initialized() {
        CampaignConfigs::load();
    }
    let errors = CampaignConfigs::get().validate();
    assert!(errors.is_empty(), "{errors:?}");
}

// ----------------------------------------------
// Phase 1: walls and gatehouses
// ----------------------------------------------

// A grass map whose cells at(0, 0) to at(30, 30) are all in its playable area (the triangular margins
// of a map's grid hold no tiles).
fn grass_map() -> TestEnvironment {
    TestEnvironment::with_terrain(Size::new(64, 64), test_utils::find_terrain_def("grass"))
}

fn at(x: i32, y: i32) -> Cell {
    Cell::new(x + 16, y + 16)
}

// Draws a wall (or a road) from `from` to `to` as a player's drag does, failing the test if it's refused.
fn draw(env: &mut TestEnvironment, from: Cell, to: Cell, kind: RoadKind) {
    let segment = road::build_segment(&env.tile_map, from, to, kind);
    assert!(segment.is_valid, "{kind:?} from {from} to {to} should be valid");
    TilePlacement::place_road_segment(&env.new_sim_context(0.0), &segment, true).expect("the segment");
}

fn mask_at(env: &TestEnvironment, cell: Cell) -> usize {
    env.tile_map.try_tile_from_layer(cell, TileMapLayerKind::Objects).expect("a wall piece").variation_index()
}

// The road at `cell`: its tile's name and junction mask (its variation).
fn road_at(env: &TestEnvironment, cell: Cell) -> (&'static str, usize) {
    let tile = env.tile_map.try_tile_from_layer(cell, TileMapLayerKind::Terrain).expect("a terrain tile");
    assert!(tile.path_kind().is_road(), "a road at {cell}, not {}", tile.name());
    (tile.name(), tile.variation_index())
}

fn gate_variation(env: &TestEnvironment, cell: Cell) -> &'static str {
    let gate = env.tile_map.try_tile_from_layer(cell, TileMapLayerKind::Objects).expect("the gatehouse");
    assert!(wall::is_gatehouse(&env.tile_map, cell));
    gate.tile_def().variations[gate.variation_index()].name.as_str()
}

fn place_gatehouse(env: &mut TestEnvironment, cell: Cell, undo_redo: bool) -> PlaceOrClearResult {
    let gatehouse = test_utils::find_building_def("gatehouse");
    TilePlacement::place(&env.new_sim_context(0.0), cell, gatehouse, false, undo_redo, ConstructionMode::Finished)
}

fn path_exists(env: &mut TestEnvironment, kinds: NodeKind, from: Cell, to: Cell) -> bool {
    let context = env.new_sim_context(0.0);
    matches!(context.find_path(kinds, from, to), SearchResult::PathFound(_))
}

// A ring of palisade round the cells from (9, 9) to (15, 15), its corners at (8, 8) and (16, 16). With
// `gate`, the ring is left open at (12, 8) for a road running along x = 12 from (12, 4) to (12, 12).
fn walled_ring(gate: bool) -> TestEnvironment {
    let mut env = grass_map();
    if gate {
        draw(&mut env, at(12, 4), at(12, 12), RoadKind::Dirt);
        draw(&mut env, at(8, 8), at(11, 8), RoadKind::Palisade);
        draw(&mut env, at(13, 8), at(16, 8), RoadKind::Palisade);
    } else {
        draw(&mut env, at(8, 8), at(16, 8), RoadKind::Palisade);
    }
    draw(&mut env, at(16, 9), at(16, 16), RoadKind::Palisade);
    draw(&mut env, at(15, 16), at(8, 16), RoadKind::Palisade);
    draw(&mut env, at(8, 15), at(8, 9), RoadKind::Palisade);
    env
}

const N: usize = 0b1000;
const E: usize = 0b0100;
const S: usize = 0b0010;
const W: usize = 0b0001;

// A wall drawn like a road: a piece per cell, each one's variation its junction mask (north +x, east
// -y, south -x, west +y), and a record per piece at its tier's full strength.
fn test_wall_pieces_join() {
    let mut env = grass_map();
    draw(&mut env, at(10, 8), at(10, 12), RoadKind::Palisade);
    for y in 8..=12 {
        assert_eq!(wall::tier_at(&env.tile_map, at(10, y)), Some(WallTier::Palisade));
    }
    assert_eq!(mask_at(&env, at(10, 8)), W, "its first piece joins only the next");
    assert_eq!(mask_at(&env, at(10, 10)), E | W);
    assert_eq!(mask_at(&env, at(10, 12)), E);

    // A corner and a tee.
    draw(&mut env, at(11, 12), at(12, 12), RoadKind::Palisade);
    assert_eq!(mask_at(&env, at(10, 12)), E | N);
    draw(&mut env, at(9, 10), at(9, 10), RoadKind::Palisade);
    assert_eq!(mask_at(&env, at(10, 10)), E | W | S);

    let rules = &GameConfigs::get().sim.defence;
    let walls = env.sim.defence().walls();
    assert_eq!(walls.len(), 8);
    assert!(walls.iter().all(|wall| wall.tier == WallTier::Palisade && wall.condition == rules.palisade_strength));
    assert!(walls.windows(2).all(|pair| (pair[0].cell.y, pair[0].cell.x) < (pair[1].cell.y, pair[1].cell.x)), "row order");
}

// Walls go on open land, not over a road, water, a building or a ramp.
fn test_walls_go_on_open_land_only() {
    let mut env = grass_map();
    draw(&mut env, at(5, 10), at(15, 10), RoadKind::Dirt);
    assert!(!road::build_segment(&env.tile_map, at(10, 8), at(10, 12), RoadKind::Rampart).is_valid);
    test_utils::place_terrain_by_def(&mut env, at(20, 20), test_utils::find_water_def());
    assert!(!road::build_segment(&env.tile_map, at(20, 20), at(20, 20), RoadKind::Palisade).is_valid);
    test_utils::spawn_building(&mut env, at(25, 25), "small_well");
    assert!(!road::build_segment(&env.tile_map, at(25, 25), at(25, 25), RoadKind::CityWall).is_valid);
}

// A ring of wall shuts the cells inside it off from those outside, on foot or by road.
fn test_walls_block_searches() {
    let mut env = walled_ring(false);
    let (inside, outside) = (at(12, 12), at(4, 4));
    assert!(!path_exists(&mut env, NodeKind::EmptyLand | NodeKind::Road, inside, outside));
    assert!(path_exists(&mut env, NodeKind::EmptyLand, at(10, 10), at(14, 14)), "open inside");
    assert!(path_exists(&mut env, NodeKind::EmptyLand, at(4, 4), at(20, 20)), "open outside");
    let node = env.tile_map.graph().node_kind(Node::new(at(8, 12))).expect("a node");
    assert!(node.intersects(NodeKind::Wall) && !node.intersects(NodeKind::EmptyLand), "{node}");
}

// The search graph a load builds from the map (Graph::rebuild_from_tile_map) blocks them too.
fn test_walls_block_searches_after_a_load() {
    let env = walled_ring(false);
    let graph = Graph::from_tile_map(&env.tile_map);
    for cell in [at(8, 8), at(12, 8), at(16, 12)] {
        let node = graph.node_kind(Node::new(cell)).expect("a node");
        assert!(node.intersects(NodeKind::Wall) && !node.intersects(NodeKind::EmptyLand), "{cell}: {node}");
    }
    let beside = graph.node_kind(Node::new(at(9, 12))).expect("a node");
    assert!(!beside.intersects(NodeKind::BuildingAccess), "a wall gives no building access: {beside}");
}

// A gatehouse where the road crosses the wall: the city's walkers pass on the road, nothing else.
fn test_gatehouse_lets_the_city_through() {
    let mut env = walled_ring(true);
    let (inside, outside) = (at(12, 12), at(12, 4));
    assert!(path_exists(&mut env, NodeKind::Road, inside, outside), "the road runs through the gap");

    test_utils::place_tile_as_player(&mut env, at(12, 8), test_utils::find_building_def("gatehouse"));
    assert_eq!(gate_variation(&env, at(12, 8)), "palisade_ns", "its walls run north and south");
    assert_eq!(road_at(&env, at(12, 8)), ("dirt_road", E | W), "the road it stands on");
    assert_eq!(mask_at(&env, at(11, 8)) & N, N, "the wall south of it joins it");
    assert_eq!(mask_at(&env, at(13, 8)) & S, S, "the wall north of it joins it");

    let node = env.tile_map.graph().node_kind(Node::new(at(12, 8))).expect("a node");
    assert!(node.contains(NodeKind::Road | NodeKind::Gate), "{node}");
    assert!(path_exists(&mut env, NodeKind::Road, inside, outside), "the city's walkers pass the gatehouse");
    assert!(!path_exists(&mut env, NodeKind::EmptyLand, at(10, 12), at(4, 4)), "off the road, the wall holds");
}

// A gatehouse goes only in a wall: a wall piece on both sides of it along one axis. A piece at the
// end of a wall, or beside one, takes none.
fn test_gatehouse_needs_a_wall_either_side() {
    let mut env = grass_map();
    draw(&mut env, at(12, 4), at(12, 12), RoadKind::Dirt);
    draw(&mut env, at(8, 8), at(11, 8), RoadKind::Rampart);
    let refused = |env: &mut TestEnvironment, cell: Cell| matches!(place_gatehouse(env, cell, false), PlaceOrClearResult::Failed { message, .. } if message.contains("in a wall"));
    assert!(refused(&mut env, at(12, 8)), "a wall on one side only");
    assert!(refused(&mut env, at(12, 6)), "no wall at all");
    assert!(refused(&mut env, at(20, 20)), "open land");
    assert!(refused(&mut env, at(8, 8)), "the wall's end");
    assert!(refused(&mut env, at(10, 9)), "beside the wall");
    assert_eq!(wall::tier_at(&env.tile_map, at(8, 8)), Some(WallTier::Rampart), "the piece refused stays");
    assert_eq!(env.sim.defence().walls().len(), 4);

    draw(&mut env, at(13, 8), at(16, 8), RoadKind::CityWall);
    test_utils::place_tile_as_player(&mut env, at(12, 8), test_utils::find_building_def("gatehouse"));
    assert_eq!(gate_variation(&env, at(12, 8)), "rampart_ns", "the weaker tier's look");
}

// A gatehouse placed on a piece of a wall takes its place: the piece goes (its record with it), a road
// is laid under the gatehouse running through its passage both ways, and the roads drawn up to it on
// either side join it, so the city's walkers pass on the road and nothing else does.
fn test_gatehouse_on_a_wall_piece() {
    let mut env = walled_ring(false);
    let pieces = env.sim.defence().walls().len();
    let (inside, outside) = (at(12, 12), at(12, 4));
    assert!(matches!(place_gatehouse(&mut env, at(12, 8), false), PlaceOrClearResult::PlacedTile(_)));
    assert_eq!(gate_variation(&env, at(12, 8)), "palisade_ns");
    assert!(!wall::is_wall(&env.tile_map, at(12, 8)));
    assert_eq!(env.sim.defence().walls().len(), pieces, "the gate's record in the piece's place");
    assert_eq!(env.sim.defence().wall_at(at(12, 8)).map(|gate| gate.tier), Some(WallTier::Palisade));
    assert_eq!(road_at(&env, at(12, 8)), ("dirt_road", E | W), "a road through its passage, both ways");
    assert_eq!(mask_at(&env, at(11, 8)), N | S, "the pieces beside it join it");
    assert_eq!(mask_at(&env, at(13, 8)), N | S);

    draw(&mut env, at(12, 4), at(12, 7), RoadKind::Dirt);
    draw(&mut env, at(12, 9), at(12, 12), RoadKind::Dirt);
    assert_eq!(road_at(&env, at(12, 7)).1 & W, W, "the road outside joins it");
    assert_eq!(road_at(&env, at(12, 9)).1 & E, E, "and the road inside");
    let node = env.tile_map.graph().node_kind(Node::new(at(12, 8))).expect("a node");
    assert!(node.contains(NodeKind::Road | NodeKind::Gate), "{node}");
    assert!(path_exists(&mut env, NodeKind::Road, inside, outside), "the city's walkers pass the gatehouse");
    assert!(!path_exists(&mut env, NodeKind::EmptyLand, at(10, 12), at(4, 4)), "off the road, the wall holds");

    // A paved road meeting the wall gets a paved road under its gatehouse.
    let mut env = walled_ring(false);
    draw(&mut env, at(10, 4), at(10, 7), RoadKind::Paved);
    assert!(matches!(place_gatehouse(&mut env, at(10, 8), false), PlaceOrClearResult::PlacedTile(_)));
    assert_eq!(road_at(&env, at(10, 8)), ("paved_road", E | W));
}

// A gatehouse in a gap of open land between two pieces: a road is laid under it too.
fn test_gatehouse_in_a_gap_of_open_land() {
    let mut env = grass_map();
    draw(&mut env, at(10, 6), at(10, 7), RoadKind::Rampart);
    draw(&mut env, at(10, 9), at(10, 10), RoadKind::Rampart);
    assert!(matches!(place_gatehouse(&mut env, at(10, 8), false), PlaceOrClearResult::PlacedTile(_)));
    assert_eq!(gate_variation(&env, at(10, 8)), "rampart_ew", "its walls run east and west");
    assert_eq!(road_at(&env, at(10, 8)), ("dirt_road", N | S), "its passage runs north and south");
    assert_eq!(mask_at(&env, at(10, 7)), E | W);
}

// Roads, paved roads and dykes are never drawn over a wall: only a gatehouse opens one.
fn test_roads_dont_cross_walls() {
    let env = walled_ring(false);
    for kind in [RoadKind::Dirt, RoadKind::Paved, RoadKind::Dyke] {
        assert!(!road::build_segment(&env.tile_map, at(12, 4), at(12, 12), kind).is_valid, "{kind:?} across the wall");
        assert!(!road::build_segment(&env.tile_map, at(12, 8), at(12, 8), kind).is_valid, "{kind:?} on a piece");
    }
    assert!(!road::build_segment(&env.tile_map, at(12, 8), at(12, 8), RoadKind::Canal).is_valid, "a canal on a piece");
}

// A road drawn across the wall through its gatehouse: the road either side of it is laid, and the
// road under the gatehouse stays as it was.
fn test_road_drawn_through_a_gatehouse() {
    let mut env = walled_ring(false);
    assert!(matches!(place_gatehouse(&mut env, at(12, 8), false), PlaceOrClearResult::PlacedTile(_)));
    draw(&mut env, at(12, 4), at(12, 12), RoadKind::Paved);
    assert!(wall::is_gatehouse(&env.tile_map, at(12, 8)), "the gatehouse stays");
    assert_eq!(road_at(&env, at(12, 8)), ("dirt_road", E | W), "and the road under it");
    assert_eq!(road_at(&env, at(12, 7)), ("paved_road", E | W));
    assert_eq!(road_at(&env, at(12, 9)), ("paved_road", E | W));
    assert!(path_exists(&mut env, NodeKind::Road, at(12, 12), at(12, 4)));

    // Not along the wall, nor through a gatehouse from its side.
    assert!(!road::build_segment(&env.tile_map, at(10, 8), at(14, 8), RoadKind::Dirt).is_valid);
}

// Undoing a gatehouse placed on a wall puts the piece back and takes the road laid under it away;
// redo places them again.
fn test_undoing_a_gatehouse_on_a_wall() {
    let mut env = walled_ring(false);
    let pieces = env.sim.defence().walls().len();
    assert!(matches!(place_gatehouse(&mut env, at(12, 8), true), PlaceOrClearResult::PlacedTile(_)));
    undo_redo::undo(&env.new_sim_context(0.0));
    assert!(!wall::is_gatehouse(&env.tile_map, at(12, 8)));
    assert_eq!(wall::tier_at(&env.tile_map, at(12, 8)), Some(WallTier::Palisade), "the piece comes back");
    assert_eq!(mask_at(&env, at(12, 8)), N | S);
    assert_eq!(env.sim.defence().walls().len(), pieces);
    let ground = env.tile_map.try_tile_from_layer(at(12, 8), TileMapLayerKind::Terrain).expect("the ground");
    assert!(!ground.path_kind().is_road(), "the road under it goes: {}", ground.name());
    let node = env.tile_map.graph().node_kind(Node::new(at(12, 8))).expect("a node");
    assert!(node.intersects(NodeKind::Wall) && !node.intersects(NodeKind::Road), "{node}");

    undo_redo::redo(&env.new_sim_context(0.0));
    assert_eq!(gate_variation(&env, at(12, 8)), "palisade_ns");
    assert!(!wall::is_wall(&env.tile_map, at(12, 8)));
    assert_eq!(road_at(&env, at(12, 8)), ("dirt_road", E | W));
    assert_eq!(env.sim.defence().walls().len(), pieces);
}

// Clearing a gatehouse leaves a gap in the wall with the road through it; the pieces beside it close
// up.
fn test_clearing_a_gatehouse() {
    let mut env = walled_ring(false);
    assert!(matches!(place_gatehouse(&mut env, at(12, 8), false), PlaceOrClearResult::PlacedTile(_)));
    draw(&mut env, at(12, 4), at(12, 7), RoadKind::Dirt);
    let tile = env.tile_map.try_tile_from_layer(at(12, 8), TileMapLayerKind::Objects).expect("the gatehouse");
    let tile: *const game::tile::Tile = tile;
    // SAFETY: the tile lives in the map until clear despawns it; nothing else touches the map meanwhile.
    let result = TilePlacement::clear(&env.new_sim_context(0.0), unsafe { &*tile }, false, false);
    assert!(matches!(result, PlaceOrClearResult::ClearedTile(_)));
    assert!(!wall::is_gatehouse(&env.tile_map, at(12, 8)));
    assert_eq!(road_at(&env, at(12, 8)), ("dirt_road", E), "the road through the gap joins the road outside");
    assert_eq!(mask_at(&env, at(11, 8)), S);
    assert_eq!(mask_at(&env, at(13, 8)), N);
}

// A stronger tier drawn over a weaker one replaces it at full strength; a weaker one over a
// stronger one leaves it.
fn test_stronger_tier_replaces_a_weaker() {
    let mut env = grass_map();
    draw(&mut env, at(10, 8), at(10, 14), RoadKind::Palisade);
    defence::damage_wall(&env.new_sim_context(0.0), at(10, 11), 30.0);
    draw(&mut env, at(10, 10), at(10, 12), RoadKind::Rampart);
    let rules = &GameConfigs::get().sim.defence;
    for y in 8..=14 {
        let cell = at(10, y);
        let tier = if (10..=12).contains(&y) { WallTier::Rampart } else { WallTier::Palisade };
        assert_eq!(wall::tier_at(&env.tile_map, cell), Some(tier), "{cell}");
        let record = env.sim.defence().wall_at(cell).expect("a record");
        assert_eq!(record.tier, tier);
        assert_eq!(record.condition, tier.strength(rules), "{cell} at full strength");
    }
    assert_eq!(mask_at(&env, at(10, 10)), E | W, "tiers join each other");

    draw(&mut env, at(10, 9), at(10, 13), RoadKind::Palisade);
    assert_eq!(wall::tier_at(&env.tile_map, at(10, 11)), Some(WallTier::Rampart), "kept");
    assert_eq!(env.sim.defence().walls().len(), 7);
}

// Clearing a piece: the pieces beside it close up, and its record goes.
fn test_clearing_a_piece() {
    let mut env = grass_map();
    draw(&mut env, at(10, 8), at(10, 12), RoadKind::CityWall);
    let tile = env.tile_map.try_tile_from_layer(at(10, 10), TileMapLayerKind::Objects).expect("a piece");
    let tile: *const game::tile::Tile = tile;
    // SAFETY: the tile lives in the map until clear despawns it; nothing else touches the map meanwhile.
    let result = TilePlacement::clear(&env.new_sim_context(0.0), unsafe { &*tile }, false, false);
    assert!(matches!(result, PlaceOrClearResult::ClearedTile(_)));
    assert!(!wall::is_wall(&env.tile_map, at(10, 10)));
    assert_eq!(mask_at(&env, at(10, 9)), E);
    assert_eq!(mask_at(&env, at(10, 11)), W);
    assert_eq!(env.sim.defence().walls().len(), 4);
    assert!(env.sim.defence().wall_at(at(10, 10)).is_none());
    let node = env.tile_map.graph().node_kind(Node::new(at(10, 10))).expect("a node");
    assert!(node.intersects(NodeKind::EmptyLand) && !node.intersects(NodeKind::Wall), "{node}");
}

// Undo takes a drawn wall away, and its records with it; redo draws it again.
fn test_undoing_a_wall() {
    let mut env = grass_map();
    draw(&mut env, at(10, 8), at(10, 12), RoadKind::Rampart);
    assert_eq!(env.sim.defence().walls().len(), 5);
    undo_redo::undo(&env.new_sim_context(0.0));
    assert!((8..=12).all(|y| !wall::is_wall(&env.tile_map, at(10, y))));
    assert!(env.sim.defence().walls().is_empty());
    undo_redo::redo(&env.new_sim_context(0.0));
    assert!((8..=12).all(|y| wall::tier_at(&env.tile_map, at(10, y)) == Some(WallTier::Rampart)));
    assert_eq!(env.sim.defence().walls().len(), 5);
    assert_eq!(mask_at(&env, at(10, 10)), E | W);
}

// Undoing a stronger tier drawn over a weaker one puts the weaker pieces back (whole); redo replaces
// them again.
fn test_undoing_a_stronger_tier() {
    let mut env = grass_map();
    draw(&mut env, at(10, 8), at(10, 12), RoadKind::Palisade);
    draw(&mut env, at(10, 10), at(10, 14), RoadKind::CityWall);
    let tiers = |env: &TestEnvironment| (8..=14).map(|y| wall::tier_at(&env.tile_map, at(10, y))).collect::<Vec<_>>();
    let (p, c) = (Some(WallTier::Palisade), Some(WallTier::CityWall));
    assert_eq!(tiers(&env), [p, p, c, c, c, c, c]);

    undo_redo::undo(&env.new_sim_context(0.0));
    assert_eq!(tiers(&env), [p, p, p, p, p, None, None], "the palisade comes back under it");
    assert_eq!(mask_at(&env, at(10, 12)), E);
    assert_eq!(env.sim.defence().walls().len(), 5);
    assert!(env.sim.defence().walls().iter().all(|wall| wall.tier == WallTier::Palisade));

    undo_redo::redo(&env.new_sim_context(0.0));
    assert_eq!(tiers(&env), [p, p, c, c, c, c, c]);
    assert_eq!(env.sim.defence().walls().len(), 7);
}

// Below half its strength a piece shows its cracks; at 0 it breaches: a gap of bare dirt in its place
// (rubble would bar the raiders: no walker stands on another object's cell), the pieces beside it
// closed up, its record gone and a notice for the log.
fn test_damage_shows_cracks_and_breaches() {
    let mut env = grass_map();
    draw(&mut env, at(10, 8), at(10, 12), RoadKind::Palisade);
    let cell = at(10, 10);
    let cracked = |env: &TestEnvironment| {
        env.tile_map
            .try_tile_from_layer(cell, TileMapLayerKind::Objects)
            .is_some_and(|tile| tile.has_flags(TileFlags::WallDamaged))
    };

    assert_eq!(defence::damage_wall(&env.new_sim_context(0.0), cell, 40.0), Some(false));
    assert!(!cracked(&env), "60 of 100 is whole enough");
    assert_eq!(defence::damage_wall(&env.new_sim_context(0.0), cell, 20.0), Some(false));
    assert!(cracked(&env), "40 of 100 shows its cracks");
    assert_eq!(env.sim.defence().wall_at(cell).unwrap().condition, 40.0);
    assert_eq!(defence::damage_wall(&env.new_sim_context(0.0), at(20, 20), 10.0), None, "no wall there");

    assert_eq!(defence::damage_wall(&env.new_sim_context(0.0), cell, 50.0), Some(true));
    assert!(!wall::is_wall(&env.tile_map, cell));
    assert!(!rubble::is_rubble(&env.tile_map, cell), "no rubble in the gap");
    let terrain = env.tile_map.try_tile_from_layer(cell, TileMapLayerKind::Terrain).expect("the ground");
    assert_eq!(terrain.name(), "dirt", "bare dirt in the gap");
    assert!(env.sim.defence().wall_at(cell).is_none());
    assert_eq!(env.sim.defence().walls().len(), 4);
    assert_eq!(mask_at(&env, at(10, 9)), E);
    assert_eq!(mask_at(&env, at(10, 11)), W);
    let notices = env.sim.defence_mut().take_notices();
    assert_eq!(notices, vec![DefenceNotice::Breach { cell, tier: WallTier::Palisade }]);
    let (message, _) = defence::notice_message(&notices[0]);
    assert!(message.text.contains("palisade"), "{}", message.text);
}

// A breached piece opens the ring: its gap is open land, so anyone gets through until the player
// draws the wall again.
fn test_breached_cell_opens() {
    let mut env = walled_ring(false);
    let gap = at(12, 8);
    assert!(!path_exists(&mut env, NodeKind::EmptyLand, at(12, 12), at(4, 4)));
    assert!(defence::set_wall_condition(&env.new_sim_context(0.0), gap, 0.0));
    let node = env.tile_map.graph().node_kind(Node::new(gap)).expect("a node");
    assert!(!node.intersects(NodeKind::Wall) && node.intersects(NodeKind::EmptyLand), "{node}");
    assert!(path_exists(&mut env, NodeKind::EmptyLand, at(12, 12), at(4, 4)));
}

// A builders' guild walker beside a damaged piece mends it by the rules' share of its strength, once
// a month; a whole piece needs nothing.
fn test_builders_repair_walls() {
    let mut env = grass_map();
    draw(&mut env, at(10, 8), at(10, 12), RoadKind::Rampart);
    let rules = &GameConfigs::get().sim.defence;
    let cell = at(10, 10);
    let beside = at(11, 10);
    assert!(!defence::has_damaged_wall_beside(&env.new_sim_context(0.0), beside), "whole");

    defence::damage_wall(&env.new_sim_context(0.0), cell, 200.0); // 50 of 250.
    assert!(defence::has_damaged_wall_beside(&env.new_sim_context(0.0), beside));
    assert!(!defence::has_damaged_wall_beside(&env.new_sim_context(0.0), at(12, 10)), "two cells off");
    defence::builder_passed(&env.new_sim_context(0.0), beside);
    let mended = *env.sim.defence().wall_at(cell).unwrap();
    assert_eq!(mended.condition, 50.0 + rules.rampart_strength * rules.repair_share);
    assert!(mended.repaired.is_some());

    defence::builder_passed(&env.new_sim_context(0.0), beside);
    assert_eq!(env.sim.defence().wall_at(cell).unwrap().condition, 100.0, "once a month");

    // Next month, again, until the cracks go.
    let next = mended.repaired.unwrap() + 1;
    {
        let context = env.new_sim_context(0.0);
        assert!(context.defence_mut().repair_wall(cell, next, rules));
        assert!(context.defence_mut().repair_wall(cell, next + 1, rules));
        defence::refresh_wall_flags(&context);
    }
    let tile = env.tile_map.try_tile_from_layer(cell, TileMapLayerKind::Objects).unwrap();
    assert!(!tile.has_flags(TileFlags::WallDamaged), "200 of 250");
}

// A piece placed some other way (the editor, a preset) is matched at the month's start.
fn test_wall_records_follow_the_map() {
    let mut env = grass_map();
    let palisade = wall::tile_def(WallTier::Palisade).expect("the palisade's tile def");
    test_utils::place_terrain_by_def(&mut env, at(10, 10), palisade); // Through SimCmds, as a preset's.
    assert!(wall::is_wall(&env.tile_map, at(10, 10)));
    assert!(env.sim.defence().walls().is_empty());
    defence::on_new_month(&env.new_sim_context(0.0), CalendarDate { year: 1, month: 2, day: 1 });
    assert_eq!(env.sim.defence().walls().len(), 1);
}

fn test_walls_round_trip_a_save() {
    let mut env = grass_map();
    draw(&mut env, at(10, 8), at(10, 12), RoadKind::CityWall);
    defence::damage_wall(&env.new_sim_context(0.0), at(10, 9), 123.0);
    let json = serde_json::to_string(env.sim.defence()).unwrap();
    let back: CityDefence = serde_json::from_str(&json).unwrap();
    assert_eq!(serde_json::to_string(&back).unwrap(), json);
    let wall = back.wall_at(at(10, 9)).expect("the piece");
    assert_eq!((wall.tier, wall.condition), (WallTier::CityWall, 377.0));
    let _ = (BuildingKind::Gatehouse, TileKind::Wall);
}

// ----------------------------------------------
// Phase 2: raids and raiders
// ----------------------------------------------

const STEP: f32 = 0.5;

// A raid of `size` raiders brought onto the map now, coming in at `from`.
fn raid_now(env: &mut TestEnvironment, from: RaidFrom, size: u32, kind: RaidKind) {
    let now = env.sim.calendar().ordinal_month();
    let raid = ScheduledRaid {
        id: "test".into(),
        kind,
        from,
        by_water: false,
        size,
        enemy: None,
        arrives: now,
        warn_from: now,
        warnings_sent: 0,
    };
    defence::raids::arrive(&env.new_sim_context(0.0), &raid, now);
    assert_eq!(env.sim.defence().under_way().len(), 1, "the raid came in");
}

// Every unit off the map (a test must leave no unit task behind as its world drops).
fn clear_units(env: &mut TestEnvironment) {
    let mut ids: Vec<UnitId> = Vec::new();
    env.world.for_each_unit(|unit| {
        ids.push(unit.id());
        true
    });
    let context = env.new_sim_context(0.0);
    for id in ids {
        if let Some(unit) = context.find_unit_mut(id) {
            unit.clear_inventory();
            Spawner::new(&context).despawn_unit(unit);
        }
    }
}

fn raiders(env: &TestEnvironment) -> Vec<UnitId> {
    env.sim.defence().under_way().first().map(|raid| raid.raiders.clone()).unwrap_or_default()
}

fn raid_task(env: &TestEnvironment, raider: UnitId) -> Option<UnitTaskRaid> {
    env.world.find_unit(raider)?.current_task_as::<UnitTaskRaid>(env.sim.task_manager()).cloned()
}

fn steps(env: &mut TestEnvironment, count: usize) {
    test_utils::tick_n(env, count, STEP);
}

// Steps until the raids under way are over (their records in the log), at most `max` steps.
fn until_raid_over(env: &mut TestEnvironment, max: usize) {
    test_utils::tick_until(env, max, STEP, |env| env.sim.defence().under_way().is_empty());
}

// A house of `population` that keeps them.
fn house_with(env: &mut TestEnvironment, cell: Cell, name: &str, population: u32) -> BuildingKindAndId {
    let house = test_utils::spawn_building(env, cell, name);
    for option in ["freeze_upgrade_update", "freeze_population_update", "freeze_stock_update", "freeze_deprivation"] {
        let mut value = true;
        let ok = test_utils::find_building_mut(env, house)
            .debug_options()
            .set_debug_option_by_name(option, GameObjectDebugVarRef::Bool(&mut value));
        assert!(ok, "houses have a '{option}' debug option");
    }
    let context = env.new_sim_context(0.0);
    let cmds = context.cmds_mut();
    let added = context.find_building_mut(house.kind, house.id).unwrap().add_population(cmds, &context, population);
    cmds.execute(&context);
    assert_eq!(added, population, "the house should take {population}");
    house
}

fn population(env: &TestEnvironment, house: BuildingKindAndId) -> u32 {
    test_utils::find_building(env, house).population_count()
}

fn month(month: u32) -> CalendarDate {
    CalendarDate { year: 1, month, day: 1 }
}

// A raid warned of 2 months ahead: its first warning 2 months before it (a notice with its side,
// size and months; the minimap pings where it will come in), again a month before, and in its month
// it arrives (under way, its entry worked out; scheduled no more).
fn test_raid_warnings_and_arrival() {
    let mut env = grass_map();
    let now = month(1).ordinal_month();
    let mission =
        def(json!({ "raids": [{ "id": "pirates", "month": 3, "from": "north", "size": 3, "warning_months": 2 }] }));
    {
        let context = env.new_sim_context(0.0);
        context.defence_mut().start(Some(&mission), false, now, &GameConfigs::get().sim.defence, &mut rng());
    }
    let warnings = |env: &mut TestEnvironment| -> Vec<u32> {
        env.sim
            .defence_mut()
            .take_notices()
            .into_iter()
            .filter_map(|notice| match notice {
                DefenceNotice::RaidWarning { months_left, side, size, .. } => {
                    assert_eq!((side, size), (Some(MapSide::North), 3));
                    Some(months_left)
                }
                _ => None,
            })
            .collect()
    };

    defence::on_new_month(&env.new_sim_context(0.0), month(1));
    assert!(warnings(&mut env).is_empty(), "too soon");
    defence::on_new_month(&env.new_sim_context(0.0), month(2));
    assert_eq!(warnings(&mut env), [2]);
    defence::on_new_month(&env.new_sim_context(0.0), month(3));
    assert_eq!(warnings(&mut env), [1], "again a month before");
    assert!(env.sim.defence().under_way().is_empty());

    defence::on_new_month(&env.new_sim_context(0.0), month(4));
    let notices = env.sim.defence_mut().take_notices();
    assert!(matches!(notices.as_slice(), [DefenceNotice::RaidArrived { size: 3, .. }]), "{notices:?}");
    assert!(env.sim.defence().scheduled().is_empty());
    let raid = &env.sim.defence().under_way()[0];
    assert_eq!((raid.id.as_str(), raid.size, raid.spawned), ("pirates", 3, 0));
    assert!(env.tile_map.is_cell_within_playable_area(raid.entry));
    let (message, _) = defence::notice_message(&notices[0]);
    assert!(message.text.contains("north"), "{}", message.text);
}

// Each side's entry is open ground at its edge of the playable area, along the side's grid axis from
// the map's middle (north is +x, east -y); a cell's is open ground near it.
fn test_raid_entries() {
    let env = grass_map();
    let middle = Cell::new(32, 32);
    for (side, (dx, dy)) in
        [(MapSide::North, (1, 0)), (MapSide::East, (0, -1)), (MapSide::South, (-1, 0)), (MapSide::West, (0, 1))]
    {
        let entry = defence::raids::entry_cell(&env.tile_map, RaidFrom::Side(side)).expect("an entry");
        assert!(env.tile_map.is_cell_within_playable_area(entry), "{side:?}: {entry}");
        let along = (entry.x - middle.x) * dx + (entry.y - middle.y) * dy;
        assert!(along > 8, "{side:?}: {entry} is out towards its side");
        let beyond = Cell::new(entry.x + dx * 2, entry.y + dy * 2);
        assert!(!env.tile_map.is_cell_within_playable_area(beyond), "{side:?}: {entry} is at the edge");
    }
    let cell = defence::raids::entry_cell(&env.tile_map, RaidFrom::Cell([30, 30])).expect("an entry");
    assert_eq!(cell, Cell::new(30, 30));
}

// A raid's raiders come in one at a time, at its entry, each with its task.
fn test_raiders_come_in_one_at_a_time() {
    let mut env = grass_map();
    house_with(&mut env, at(26, 26), "house2", 4); // Something to raid, so they stay.
    raid_now(&mut env, RaidFrom::Cell([30, 30]), 3, RaidKind::Raiders);
    steps(&mut env, 1);
    assert_eq!(raiders(&env).len(), 1, "the first at once");
    steps(&mut env, 1);
    assert_eq!(raiders(&env).len(), 1);
    steps(&mut env, 1);
    assert_eq!(raiders(&env).len(), 2, "the next a second later");
    steps(&mut env, 2);
    assert_eq!(env.sim.defence().under_way()[0].spawned, 3);
    for raider in raiders(&env) {
        let unit = test_utils::find_unit(&env, raider);
        assert!(unit.is(UnitConfigKey::Raider));
        assert!(raid_task(&env, raider).is_some(), "with its raid task");
    }
    clear_units(&mut env);
}

// A raider goes for the store holding goods, takes a load of what it holds most of, and walks back to
// its entry and off the map; the raid ends, the goods in its losses.
fn test_raiders_loot_a_store_and_leave() {
    let mut env = grass_map();
    let yard = test_utils::spawn_building(&mut env, at(14, 14), "storage_yard");
    assert_eq!(test_utils::find_building_mut(&mut env, yard).receive_resources(ResourceKind::Rice, 30), 30);
    assert_eq!(test_utils::find_building_mut(&mut env, yard).receive_resources(ResourceKind::Wood, 5), 5);
    raid_now(&mut env, RaidFrom::Cell([at(4, 4).x, at(4, 4).y]), 1, RaidKind::Raiders);
    let entry = env.sim.defence().under_way()[0].entry;

    test_utils::tick_until(&mut env, 200, STEP, |env| {
        env.sim.defence().under_way().first().is_some_and(|raid| raid.losses.goods_taken[ResourceKind::Rice.index()] != 0)
    });
    let rules = &GameConfigs::get().sim.defence;
    let raider = raiders(&env)[0];
    let task = raid_task(&env, raider).unwrap();
    assert!(task.retreating, "home with its load");
    assert_eq!((task.load_kind, task.load), (Some(ResourceKind::Rice), rules.raider_load));
    assert_eq!(test_utils::find_building(&env, yard).available_resources(ResourceKind::Rice), 30 - rules.raider_load);

    until_raid_over(&mut env, 200);
    assert!(!test_utils::unit_exists(&env, raider), "it left the map");
    let record = env.sim.defence().log().last().expect("the raid's record");
    assert_eq!(record.losses.goods_taken[ResourceKind::Rice.index()], rules.raider_load);
    assert_eq!(record.fallen, 0);
    assert!(!record.repelled(), "it took goods");
    let _ = entry;
    clear_units(&mut env);
}

// With no store, a raider goes for the treasury through a tax office: gold off the balance, in the
// accounts as plunder.
fn test_raiders_take_gold_through_a_tax_office() {
    let mut env = grass_map();
    test_utils::spawn_building(&mut env, at(14, 14), "tax_office");
    env.sim.finance_mut().add_unrecorded(500);
    let before = env.sim.finance().balance();
    raid_now(&mut env, RaidFrom::Cell([at(4, 4).x, at(4, 4).y]), 1, RaidKind::Raiders);
    test_utils::tick_until(&mut env, 200, STEP, |env| {
        env.sim.defence().under_way().first().is_some_and(|raid| raid.losses.gold_taken != 0)
    });
    let gold = GameConfigs::get().sim.defence.raider_gold;
    assert_eq!(env.sim.finance().balance(), before - i64::from(gold));
    assert_eq!(env.sim.finance().this_year().total(game::sim::finance::LedgerCategory::Plunder), i64::from(gold));
    clear_units(&mut env);
}

// A ring with a gap: the raider goes in through the gap, every piece left whole.
fn test_raiders_go_round_a_wall() {
    let mut env = walled_ring(true); // Open at (12, 8), a road through it.
    let yard = test_utils::spawn_building(&mut env, at(13, 13), "storage_yard");
    test_utils::find_building_mut(&mut env, yard).receive_resources(ResourceKind::Rice, 20);
    raid_now(&mut env, RaidFrom::Cell([at(12, 2).x, at(12, 2).y]), 1, RaidKind::Raiders);
    test_utils::tick_until(&mut env, 200, STEP, |env| {
        env.sim.defence().under_way().first().is_some_and(|raid| raid.losses.goods_taken.iter().any(|count| *count != 0))
    });
    let strength = GameConfigs::get().sim.defence.palisade_strength;
    assert!(env.sim.defence().walls().iter().all(|wall| wall.condition == strength), "no piece struck");
    clear_units(&mut env);
}

// A closed ring: the raider breaks through its weakest stretch (the cheapest way: the battered piece,
// though farther round), and once it gives way walks through the gap to loot.
fn test_raiders_break_the_weakest_stretch() {
    let mut env = walled_ring(false);
    let yard = test_utils::spawn_building(&mut env, at(11, 11), "storage_yard");
    test_utils::find_building_mut(&mut env, yard).receive_resources(ResourceKind::Rice, 20);
    let weak = at(16, 13);
    assert!(defence::set_wall_condition(&env.new_sim_context(0.0), weak, 10.0));
    raid_now(&mut env, RaidFrom::Cell([at(12, 2).x, at(12, 2).y]), 1, RaidKind::Raiders);

    test_utils::tick_until(&mut env, 300, STEP, |env| env.sim.defence().wall_at(weak).is_none());
    let strength = GameConfigs::get().sim.defence.palisade_strength;
    assert!(env.sim.defence().walls().iter().all(|wall| wall.condition == strength), "only the weak piece was struck");
    test_utils::tick_until(&mut env, 300, STEP, |env| {
        env.sim.defence().under_way().first().is_some_and(|raid| raid.losses.goods_taken.iter().any(|count| *count != 0))
    });
    clear_units(&mut env);
}

// A gatehouse in the ring, shut as the raider comes near: it breaks the gate (a building lost), and
// the gate's road runs on through the gap.
fn test_breaking_a_closed_gate() {
    let mut env = walled_ring(false);
    assert!(matches!(place_gatehouse(&mut env, at(12, 8), false), PlaceOrClearResult::PlacedTile(_)));
    defence::walls_changed(&env.new_sim_context(0.0));
    for wall in env.sim.defence().walls().to_vec() {
        if wall.cell != at(12, 8) {
            defence::set_wall_condition(&env.new_sim_context(0.0), wall.cell, 100.0);
        }
    }
    defence::set_wall_condition(&env.new_sim_context(0.0), at(12, 8), 5.0);
    let yard = test_utils::spawn_building(&mut env, at(11, 11), "storage_yard");
    test_utils::find_building_mut(&mut env, yard).receive_resources(ResourceKind::Rice, 20);
    raid_now(&mut env, RaidFrom::Cell([at(12, 2).x, at(12, 2).y]), 1, RaidKind::Raiders);

    test_utils::tick_until(&mut env, 300, STEP, |env| !wall::is_gatehouse(&env.tile_map, at(12, 8)));
    assert_eq!(road_at(&env, at(12, 8)).0, "dirt_road", "its road through the gap");
    let raid = &env.sim.defence().under_way()[0];
    assert_eq!(raid.losses.buildings_destroyed, 1, "the gatehouse");
    let notices = env.sim.defence_mut().take_notices();
    assert!(notices.iter().any(|notice| matches!(notice, DefenceNotice::GateBroken { .. })), "{notices:?}");
    clear_units(&mut env);
}

// A gatehouse shuts while a raider is within the rules' cells of it (its node no road: no one walks
// through), and opens once the raid is over.
fn test_gate_shuts_while_raiders_are_near() {
    let mut env = walled_ring(true);
    assert!(matches!(place_gatehouse(&mut env, at(12, 8), false), PlaceOrClearResult::PlacedTile(_)));
    defence::walls_changed(&env.new_sim_context(0.0));
    let gate = at(12, 8);
    let node = |env: &TestEnvironment| env.tile_map.graph().node_kind(Node::new(gate)).unwrap();
    assert!(node(&env).intersects(NodeKind::Road), "open");

    raid_now(&mut env, RaidFrom::Cell([at(12, 5).x, at(12, 5).y]), 1, RaidKind::Raiders);
    steps(&mut env, 1);
    let tile = env.tile_map.try_tile_from_layer(gate, TileMapLayerKind::Objects).unwrap();
    assert!(tile.has_flags(TileFlags::GateClosed), "shut with a raider near");
    assert!(!node(&env).intersects(NodeKind::Road) && node(&env).intersects(NodeKind::Gate), "{}", node(&env));

    {
        let now = env.sim.calendar().ordinal_month();
        defence::raids::end_raids_now(&env.new_sim_context(0.0), None, now);
    }
    assert!(node(&env).intersects(NodeKind::Road), "open again");
    clear_units(&mut env);
}

// A walker within a raider's reach: the raider turns on him and he stands where he is, held, until
// he falls; he's a resident lost from the house that gives his building its workers, his building
// loses a worker, a body lies where he fell, and the raid counts the dead.
fn test_walker_under_attack_stands_and_falls() {
    cheats::get_mut().freeze_labour = false;
    let mut env = grass_map();
    let road_y = at(0, 10).y;
    let road: Vec<Cell> = (at(2, 0).x..=at(30, 0).x).map(|x| Cell::new(x, road_y)).collect();
    test_utils::place_road(&mut env, &road);
    let house = house_with(&mut env, Cell::new(at(4, 0).x, road_y - 1), "house0", 2);
    let guild = test_utils::spawn_building(&mut env, Cell::new(at(8, 0).x, road_y + 1), "builders_guild");
    labour::allocate(&env.new_sim_context(0.0));
    cheats::get_mut().freeze_labour = true;
    let employees = |env: &TestEnvironment| {
        test_utils::find_building(env, guild).workers().unwrap().as_employer().unwrap().employee_count()
    };
    let staff = employees(&env);
    assert!(staff >= 1, "the guild has its worker");

    // Its builder out on the road.
    test_utils::tick_until(&mut env, 400, STEP, |env| {
        test_utils::find_unit_by_config(env, UnitConfigKey::Peasant).is_some()
    });
    let builder = test_utils::find_unit_by_config(&env, UnitConfigKey::Peasant).unwrap();
    let at_cell = test_utils::find_unit(&env, builder).cell();
    raid_now(&mut env, RaidFrom::Cell([at_cell.x + 2, at_cell.y + 2]), 1, RaidKind::Raiders);

    test_utils::tick_until(&mut env, 40, STEP, |env| env.sim.defence().is_held(builder));
    let held_at = test_utils::find_unit(&env, builder).cell();
    test_utils::tick_until(&mut env, 60, STEP, |env| {
        !test_utils::unit_exists(env, builder) || test_utils::find_unit(env, builder).cell() != held_at
    });
    assert!(!test_utils::unit_exists(&env, builder), "he stood where he was until he fell");

    let raid = &env.sim.defence().under_way()[0];
    assert_eq!((raid.losses.walkers_killed, raid.losses.residents_lost), (1, 1));
    assert_eq!(population(&env, house), 1, "his house lost him");
    assert_eq!(employees(&env), staff - 1, "his guild lost a worker");
    let body = test_utils::find_unit_by_config(&env, UnitConfigKey::Fallen).expect("a body where he fell");
    assert_eq!(test_utils::find_unit(&env, body).cell(), held_at);
    assert!(
        test_utils::find_unit(&env, body).current_task_as::<UnitTaskFallen>(env.sim.task_manager()).is_some(),
        "lying for a while"
    );
    let deaths: u32 = env.sim.risks().disasters().iter().map(|month| month.deaths).sum();
    assert_eq!(deaths, 1, "a death among the disasters");
    let notices = env.sim.defence_mut().take_notices();
    assert!(notices.iter().any(|notice| matches!(notice, DefenceNotice::Killing { .. })), "{notices:?}");

    // The body goes after a while; the guild sends another builder.
    let fallen_steps = (GameConfigs::get().sim.defence.fallen_secs / STEP) as usize + 2;
    steps(&mut env, fallen_steps);
    assert!(!test_utils::unit_exists(&env, body));
    defence::raids::end_raids_now(&env.new_sim_context(0.0), None, 0);
    clear_units(&mut env);
}

// Raiders strike a house that holds nothing to loot until its collapse risk reaches the top: it's
// destroyed, its residents lost with it.
fn test_raiders_destroy_a_house() {
    let mut env = grass_map();
    let house = house_with(&mut env, at(14, 14), "house2", 6);
    test_utils::find_building_mut(&mut env, house).add_risk(RiskKind::Collapse, 90.0);
    raid_now(&mut env, RaidFrom::Cell([at(10, 10).x, at(10, 10).y]), 1, RaidKind::Raiders);
    test_utils::tick_until(&mut env, 200, STEP, |env| env.world.find_building(house.kind, house.id).is_none());
    let raid = &env.sim.defence().under_way()[0];
    assert_eq!((raid.losses.houses_destroyed, raid.losses.buildings_destroyed), (1, 1));
    assert_eq!(raid.losses.residents_lost, 6);
    let raider = raiders(&env)[0];
    let task = raid_task(&env, raider).unwrap();
    assert!(task.state != UnitTaskRaidState::AtTarget, "it moved on");
    defence::raids::end_raids_now(&env.new_sim_context(0.0), None, 0);
    assert!(!env.sim.defence().log()[0].repelled());
    clear_units(&mut env);
}

// Once half a raid has fallen, the rest turn back and leave; its record counts the fallen.
fn test_raid_turns_back_after_its_losses() {
    let mut env = grass_map();
    let yard = test_utils::spawn_building(&mut env, at(26, 26), "storage_yard");
    test_utils::find_building_mut(&mut env, yard).receive_resources(ResourceKind::Rice, 50);
    raid_now(&mut env, RaidFrom::Cell([at(4, 4).x, at(4, 4).y]), 2, RaidKind::Raiders);
    steps(&mut env, 4);
    let [first, second] = raiders(&env)[..] else { panic!("two raiders: {:?}", raiders(&env)) };
    defence::raids::fall(&env.new_sim_context(0.0), first, None);
    assert!(
        test_utils::find_unit(&env, first).current_task_as::<UnitTaskFallen>(env.sim.task_manager()).is_some(),
        "the raider lies where he fell"
    );
    steps(&mut env, 1);
    assert!(env.sim.defence().under_way()[0].retreating, "half of them fell: they turn back");
    assert!(raid_task(&env, second).unwrap().retreating);
    until_raid_over(&mut env, 200);
    let record = env.sim.defence().log().last().unwrap();
    assert_eq!((record.size, record.fallen), (2, 1));
    assert!(record.repelled(), "they took nothing");
    clear_units(&mut env);
}

// A raid's end: repelled says so, losses list what was lost.
fn test_raid_end_message() {
    use game::sim::defence::{RaidLosses, RaidRecord};
    let record = |losses: RaidLosses, fallen: u32| RaidRecord {
        id: "a".into(),
        kind: RaidKind::Raiders,
        size: 4,
        arrived: 0,
        ended: 0,
        fallen,
        losses,
        palace_lost: false,
        by_water: false,
        boats_sunk: 0,
    };
    let text = |record: RaidRecord| {
        defence::notice_message(&DefenceNotice::RaidEnded { record, enemy: None, entry: Cell::new(0, 0) }).0.text
    };
    assert_eq!(text(record(RaidLosses::default(), 2)), "The raiders are gone, and they took nothing. 2 of them fell.");
    let mut losses = RaidLosses { walkers_killed: 3, residents_lost: 3, gold_taken: 40, ..Default::default() };
    losses.goods_taken[ResourceKind::Rice.index()] = 8;
    assert_eq!(
        text(record(losses, 0)),
        "The raiders are gone. The city lost: 3 walkers killed, 3 residents lost, 8 goods carried off, 40 gold taken."
    );
}

// A custom game's random raid is drawn into the schedule as its earliest warning could come due (a
// watchtower's: from a side and sized by the population, from the simulation's RNG), warned of
// `warning_months` before it with no watchtower, and the next one drawn.
fn test_random_raid_comes_with_a_warning() {
    let mut env = grass_map();
    let rules = &GameConfigs::get().sim.defence;
    let start = month(1).ordinal_month();
    env.sim.set_random_raids(true, start, rules);
    let next = env.sim.defence().next_random_raid().unwrap();
    let date = |ordinal: u32| CalendarDate { year: ordinal / 12, month: ordinal % 12 + 1, day: 1 };
    assert_eq!(date(next).ordinal_month(), next);
    let earliest = next - rules.warning_months - rules.watch_months;

    defence::on_new_month(&env.new_sim_context(0.0), date(earliest - 1));
    assert!(env.sim.defence().scheduled().is_empty(), "not yet");
    defence::on_new_month(&env.new_sim_context(0.0), date(earliest));
    let raid = env.sim.defence().scheduled().first().expect("drawn into the schedule");
    assert_eq!(raid.arrives, next);
    assert!(raid.size >= rules.random_raid_min_size);
    assert!(env.sim.defence().next_random_raid().unwrap() > next, "the next one drawn");
    assert!(env.sim.defence_mut().take_notices().is_empty(), "no watchtower: no warning yet");
    for ordinal in earliest + 1..next - rules.warning_months {
        defence::on_new_month(&env.new_sim_context(0.0), date(ordinal));
    }
    assert!(env.sim.defence_mut().take_notices().is_empty());
    defence::on_new_month(&env.new_sim_context(0.0), date(next - rules.warning_months));
    let notices = env.sim.defence_mut().take_notices();
    assert!(matches!(notices.as_slice(), [DefenceNotice::RaidWarning { watched: false, .. }]), "{notices:?}");
}

// ----------------------------------------------
// Phase 3: towers and the watchtower
// ----------------------------------------------

fn place_tower(env: &mut TestEnvironment, cell: Cell, undo_redo: bool) -> PlaceOrClearResult {
    let tower = test_utils::find_building_def("tower");
    TilePlacement::place(&env.new_sim_context(0.0), cell, tower, false, undo_redo, ConstructionMode::Finished)
}

fn tower_at(env: &TestEnvironment, cell: Cell) -> BuildingKindAndId {
    let building = env.world.find_building_for_cell(cell, &env.tile_map).expect("a tower");
    assert!(building.is(BuildingKind::Tower));
    BuildingKindAndId { kind: building.kind(), id: building.id() }
}

// A raid under way of the raiders standing at `cells` (no task: they stand where they are), all of it
// on the map.
fn standing_raiders(env: &mut TestEnvironment, cells: &[Cell]) -> Vec<UnitId> {
    raid_now(env, RaidFrom::Cell([cells[0].x, cells[0].y]), cells.len() as u32, RaidKind::Raiders);
    let ids: Vec<UnitId> = cells.iter().map(|cell| test_utils::spawn_unit(env, *cell, UnitConfigKey::Raider)).collect();
    let raid = &mut env.sim.defence_mut().under_way_mut()[0];
    raid.raiders = ids.clone();
    raid.spawned = raid.size;
    ids
}

fn health(env: &TestEnvironment, unit: UnitId) -> u16 {
    test_utils::find_unit(env, unit).health()
}

// Ticks until the arrows in flight have all landed.
fn until_arrows_land(env: &mut TestEnvironment) {
    test_utils::tick_until(env, 20, STEP, |env| env.sim.defence().arrows().is_empty());
}

// A tower goes on a wall piece (which makes way for it, the pieces either side joining it, no road
// laid) or beside one (the piece there joining it), and nowhere else.
fn test_tower_goes_on_or_beside_a_wall() {
    let mut env = grass_map();
    assert!(matches!(place_tower(&mut env, at(20, 20), false), PlaceOrClearResult::Failed { .. }), "away from walls");

    draw(&mut env, at(10, 8), at(10, 12), RoadKind::Palisade);
    assert!(matches!(place_tower(&mut env, at(11, 10), false), PlaceOrClearResult::PlacedTile(_)), "beside one");
    assert!(wall::is_tower(&env.tile_map, at(11, 10)));
    assert_eq!(mask_at(&env, at(10, 10)) & N, N, "the piece beside it joins it");

    assert!(matches!(place_tower(&mut env, at(10, 9), false), PlaceOrClearResult::PlacedTile(_)), "on one");
    assert!(wall::is_tower(&env.tile_map, at(10, 9)));
    assert!(env.sim.defence().wall_at(at(10, 9)).is_none(), "the piece made way");
    assert_eq!(mask_at(&env, at(10, 8)) & W, W, "the pieces either side join it");
    assert_eq!(mask_at(&env, at(10, 10)) & E, E);
    let ground = env.tile_map.try_tile_from_layer(at(10, 9), TileMapLayerKind::Terrain).unwrap();
    assert!(!ground.path_kind().is_road(), "no road under a tower");

    let tower: *const game::tile::Tile = env.tile_map.try_tile_from_layer(at(11, 10), TileMapLayerKind::Objects).unwrap();
    // SAFETY: the tile lives in the map until clear despawns it; nothing else touches the map meanwhile.
    let cleared = TilePlacement::clear(&env.new_sim_context(0.0), unsafe { &*tower }, false, false);
    assert!(matches!(cleared, PlaceOrClearResult::ClearedTile(_)));
    assert_eq!(mask_at(&env, at(10, 10)) & N, 0, "cleared, the piece closes up");
}

// A tower takes the look of its walls' tier, the weakest beside it, on the wall or beside it, and
// follows a stronger tier drawn over them; it's refused on a lone piece.
fn test_tower_takes_its_walls_look() {
    let mut env = grass_map();
    let tier = |env: &TestEnvironment, cell: Cell| wall::tower_tier(&env.tile_map, cell);
    draw(&mut env, at(4, 4), at(4, 8), RoadKind::Palisade);
    draw(&mut env, at(10, 4), at(10, 8), RoadKind::Rampart);
    draw(&mut env, at(16, 4), at(16, 8), RoadKind::CityWall);
    for (x, wall_tier) in [(4, WallTier::Palisade), (10, WallTier::Rampart), (16, WallTier::CityWall)] {
        assert!(matches!(place_tower(&mut env, at(x + 1, 6), false), PlaceOrClearResult::PlacedTile(_)), "beside");
        assert_eq!(tier(&env, at(x + 1, 6)), Some(wall_tier), "beside its {wall_tier:?}");
        assert!(matches!(place_tower(&mut env, at(x, 4), false), PlaceOrClearResult::PlacedTile(_)), "on");
        assert_eq!(tier(&env, at(x, 4)), Some(wall_tier), "on its {wall_tier:?}");
    }
    // Not on a lone piece: it would stand on its own once the piece made way. The piece stays.
    draw(&mut env, at(22, 22), at(22, 22), RoadKind::Rampart);
    assert!(matches!(place_tower(&mut env, at(22, 22), false), PlaceOrClearResult::Failed { .. }));
    assert_eq!(wall::tier_at(&env.tile_map, at(22, 22)), Some(WallTier::Rampart));
    // A stronger tier drawn over the palisade beside it: the tower follows.
    draw(&mut env, at(4, 5), at(4, 8), RoadKind::CityWall);
    assert_eq!(tier(&env, at(5, 6)), Some(WallTier::CityWall));
    let tower = env.tile_map.try_tile_from_layer(at(5, 6), TileMapLayerKind::Objects).unwrap();
    assert_eq!(tower.variation_name(), "city_wall");
}

// Undoing a tower placed on a wall piece puts the piece back.
fn test_undoing_a_tower_on_a_wall() {
    let mut env = grass_map();
    draw(&mut env, at(10, 8), at(10, 12), RoadKind::Rampart);
    undo_redo::clear();
    assert!(matches!(place_tower(&mut env, at(10, 10), true), PlaceOrClearResult::PlacedTile(_)));
    assert!(env.sim.defence().wall_at(at(10, 10)).is_none());
    undo_redo::undo(&env.new_sim_context(0.0));
    assert!(!wall::is_tower(&env.tile_map, at(10, 10)));
    assert_eq!(wall::tier_at(&env.tile_map, at(10, 10)), Some(WallTier::Rampart), "the piece is back");
    assert!(env.sim.defence().wall_at(at(10, 10)).is_some(), "its record too");
}

// A tower looses an arrow at the nearest raider within its range, none at one beyond it; the arrow
// hits a raider standing where it was aimed, and the tower counts it.
fn test_tower_shoots_the_nearest_raider_in_range() {
    let mut env = grass_map();
    let rules = &GameConfigs::get().sim.defence;
    draw(&mut env, at(10, 8), at(10, 12), RoadKind::Palisade);
    let cell = at(11, 10);
    assert!(matches!(place_tower(&mut env, cell, false), PlaceOrClearResult::PlacedTile(_)));
    let range = rules.tower_range_cells as i32;
    let [far, near, beyond] = standing_raiders(&mut env, &[
        Cell::new(cell.x + 5, cell.y),
        Cell::new(cell.x, cell.y + 3),
        Cell::new(cell.x + range + 2, cell.y),
    ])[..] else {
        panic!("three raiders")
    };

    steps(&mut env, 1);
    let arrows = env.sim.defence().arrows();
    assert_eq!(arrows.len(), 1, "one arrow");
    assert_eq!(arrows[0].target, near, "at the nearest");
    assert_eq!((arrows[0].end[0], arrows[0].end[1]), (cell.x as f32, (cell.y + 3) as f32), "where it stands");

    until_arrows_land(&mut env);
    assert_eq!(health(&env, near), DEFAULT_MAX_HEALTH - rules.arrow_damage, "hit");
    assert_eq!((health(&env, far), health(&env, beyond)), (DEFAULT_MAX_HEALTH, DEFAULT_MAX_HEALTH));
    let tower = env.sim.defence().tower_at(cell).expect("its tally");
    assert_eq!((tower.loosed, tower.hits, tower.kills), (1, 1, 0));

    // It shoots again once reloaded, and never at the one beyond its range.
    test_utils::tick_until(&mut env, 40, STEP, |env| env.sim.defence().tower_at(cell).unwrap().loosed >= 6);
    assert_eq!(health(&env, beyond), DEFAULT_MAX_HEALTH);
    clear_units(&mut env);
}

// From a level of high ground a tower reaches a cell further: a raider just beyond its range below it
// is shot, one as far on its own level isn't.
fn test_tower_reaches_further_from_high_ground() {
    let mut env = grass_map();
    let rules = &GameConfigs::get().sim.defence;
    let range = rules.tower_range_cells as i32;
    // A plateau one level up from (6, 6) to (12, 14), a wall along it and a tower beside the wall.
    for x in 6..=12 {
        for y in 6..=14 {
            env.tile_map.set_elevation(at(x, y), 1, game::tile::elevation::Shape::Flat);
        }
    }
    draw(&mut env, at(10, 8), at(10, 12), RoadKind::Palisade);
    let cell = at(11, 10);
    assert!(matches!(place_tower(&mut env, cell, false), PlaceOrClearResult::PlacedTile(_)));
    assert_eq!(defence::towers::range_to(&env.tile_map, cell, Cell::new(cell.x + 8, cell.y), rules), (range + 1) as f32);
    assert_eq!(defence::towers::range_to(&env.tile_map, cell, at(12, 12), rules), range as f32, "on its own level");

    let [below] = standing_raiders(&mut env, &[Cell::new(cell.x + range + 1, cell.y)])[..] else { panic!() };
    steps(&mut env, 1);
    assert_eq!(env.sim.defence().arrows().len(), 1, "shot from the high ground");
    assert_eq!(env.sim.defence().arrows()[0].target, below);
    assert!(env.sim.defence().arrows()[0].start_px > env.sim.defence().arrows()[0].end_px, "loosed from above");
    clear_units(&mut env);
}

// A store on a plateau ringed by cliffs: the raider walks round to its one ramp and up it, never up a
// cliff (docs/plans/terrain-height.md, Stage 6's defence hook), and loots it.
fn test_raiders_climb_by_the_ramp() {
    use game::tile::elevation::{Dir, Half, Shape};
    let mut env = grass_map();
    for x in 2..=28 {
        for y in 14..=28 {
            env.tile_map.set_elevation(at(x, y), 1, Shape::Flat);
        }
    }
    // Its ramp at its west end, climbing from y 12 onto the plateau at y 14.
    env.tile_map.set_elevation(at(4, 12), 0, Shape::Ramp(Dir::W, Half::Low));
    env.tile_map.set_elevation(at(4, 13), 0, Shape::Ramp(Dir::W, Half::High));
    assert!(env.tile_map.elevation().problems().is_empty());
    let yard = test_utils::spawn_building(&mut env, at(18, 22), "storage_yard");
    test_utils::find_building_mut(&mut env, yard).receive_resources(ResourceKind::Rice, 20);

    raid_now(&mut env, RaidFrom::Cell([at(18, 2).x, at(18, 2).y]), 1, RaidKind::Raiders);
    let mut cells: Vec<Cell> = Vec::new();
    test_utils::tick_until(&mut env, 600, STEP, |env| {
        if let Some(raider) = raiders(env).first()
            && let Some(unit) = env.world.find_unit(*raider)
            && cells.last() != Some(&unit.cell())
        {
            cells.push(unit.cell());
        }
        env.sim.defence().under_way().first().is_some_and(|raid| raid.losses.goods_taken[ResourceKind::Rice.index()] != 0)
    });
    assert!(
        env.sim.defence().under_way()[0].losses.goods_taken[ResourceKind::Rice.index()] != 0,
        "it reached the store: {cells:?}"
    );
    assert!(cells.contains(&at(4, 13)), "by the ramp: {cells:?}");
    let graph = env.tile_map.graph();
    for step in cells.windows(2) {
        let (from, to) = (game::pathfind::Node::new(step[0]), game::pathfind::Node::new(step[1]));
        assert!(graph.steps(from, to), "{} to {} crosses a cliff", step[0], step[1]);
    }
    clear_units(&mut env);
}

// A tower with too few workers doesn't shoot.
fn test_unstaffed_tower_doesnt_shoot() {
    let mut env = grass_map();
    draw(&mut env, at(10, 8), at(10, 12), RoadKind::Palisade);
    let cell = at(11, 10);
    assert!(matches!(place_tower(&mut env, cell, false), PlaceOrClearResult::PlacedTile(_)));
    cheats::get_mut().ignore_worker_requirements = false;
    let tower = tower_at(&env, cell);
    assert!(!test_utils::find_building(&env, tower).is_operational(), "no workers");
    standing_raiders(&mut env, &[Cell::new(cell.x + 3, cell.y)]);
    steps(&mut env, 6);
    cheats::get_mut().ignore_worker_requirements = true;
    assert!(env.sim.defence().arrows().is_empty());
    assert!(env.sim.defence().tower_at(cell).is_none_or(|tower| tower.loosed == 0));
    clear_units(&mut env);
}

// An arrow misses a raider that moved off where it was aimed before it landed (decision Q17).
fn test_arrow_misses_a_raider_that_moved() {
    let mut env = grass_map();
    draw(&mut env, at(10, 8), at(10, 12), RoadKind::Palisade);
    let cell = at(11, 10);
    assert!(matches!(place_tower(&mut env, cell, false), PlaceOrClearResult::PlacedTile(_)));
    let [raider] = standing_raiders(&mut env, &[Cell::new(cell.x + 6, cell.y)])[..] else { panic!() };
    steps(&mut env, 1);
    assert_eq!(env.sim.defence().arrows().len(), 1);
    {
        let context = env.new_sim_context(0.0);
        let unit = context.find_unit_mut(raider).unwrap();
        assert!(unit.teleport(context.tile_map_mut(), Cell::new(cell.x + 6, cell.y + 3)), "it moves off");
    }
    until_arrows_land(&mut env);
    assert_eq!(health(&env, raider), DEFAULT_MAX_HEALTH, "missed");
    assert_eq!(env.sim.defence().tower_at(cell).unwrap().hits, 0);
    clear_units(&mut env);
}

// A tower leads a raider walking along its path: the arrow lands where it gets to, and hits.
fn test_arrow_leads_a_walking_raider() {
    let mut env = grass_map();
    let rules = &GameConfigs::get().sim.defence;
    draw(&mut env, at(10, 8), at(10, 12), RoadKind::Palisade);
    let cell = at(11, 10);
    assert!(matches!(place_tower(&mut env, cell, false), PlaceOrClearResult::PlacedTile(_)));
    let start = Cell::new(cell.x + 4, cell.y - 4);
    let [raider] = standing_raiders(&mut env, &[start])[..] else { panic!() };
    {
        let context = env.new_sim_context(0.0);
        let SearchResult::PathFound(path) =
            context.find_path(game::unit::task::RAIDER_NODE_KINDS, start, Cell::new(start.x, start.y + 12))
        else {
            panic!("a way to walk")
        };
        context.find_unit_mut(raider).unwrap().follow_path(Some(path));
    }
    test_utils::tick(&mut env, 0.1); // It sets off, and the tower shoots.
    let arrow = env.sim.defence().arrows().first().expect("an arrow").clone();
    assert!(arrow.end[1] > start.y as f32 + 0.5, "aimed ahead of it: {:?}", arrow.end);
    until_arrows_land(&mut env);
    assert_eq!(health(&env, raider), DEFAULT_MAX_HEALTH - rules.arrow_damage, "hit on the move");
    clear_units(&mut env);
}

// The arrows in flight and the towers' tallies are saved, and come back as they were.
fn test_arrows_survive_a_save() {
    let mut env = grass_map();
    draw(&mut env, at(10, 8), at(10, 12), RoadKind::Palisade);
    let cell = at(11, 10);
    assert!(matches!(place_tower(&mut env, cell, false), PlaceOrClearResult::PlacedTile(_)));
    standing_raiders(&mut env, &[Cell::new(cell.x + 7, cell.y)]);
    steps(&mut env, 1);
    test_utils::tick(&mut env, 0.1);
    assert_eq!(env.sim.defence().arrows().len(), 1, "one in flight");

    let saved = serde_json::to_string(env.sim.defence()).unwrap();
    let loaded: CityDefence = serde_json::from_str(&saved).unwrap();
    assert_eq!(loaded.arrows(), env.sim.defence().arrows());
    assert_eq!(loaded.towers(), env.sim.defence().towers());
    let arrow = &loaded.arrows()[0];
    assert!(arrow.secs > 0.0 && arrow.secs < arrow.flight_secs, "in mid flight: {arrow:?}");
    clear_units(&mut env);
}

// Raiders striking a wall stand under the towers' arrows: they fall, and once half have fallen the
// rest turn back; the record counts the fallen and the towers their kills.
fn test_towers_bring_raiders_down() {
    let mut env = walled_ring(false);
    let yard = test_utils::spawn_building(&mut env, at(12, 12), "storage_yard");
    test_utils::find_building_mut(&mut env, yard).receive_resources(ResourceKind::Rice, 50);
    for cell in [at(9, 9), at(15, 9), at(9, 15)] {
        assert!(matches!(place_tower(&mut env, cell, false), PlaceOrClearResult::PlacedTile(_)), "{cell}");
    }
    raid_now(&mut env, RaidFrom::Cell([at(12, 1).x, at(12, 1).y]), 2, RaidKind::Raiders);
    until_raid_over(&mut env, 800);
    let record = env.sim.defence().log().last().expect("the raid's record");
    assert!(record.fallen >= 1, "{record:?}");
    let kills: u32 = env.sim.defence().towers().iter().map(|tower| tower.kills).sum();
    assert_eq!(kills, record.fallen);
    clear_units(&mut env);
}

// A working watchtower on a raid's side of the map warns of it `watch_months` earlier (the warning
// says so); one watching another side doesn't.
fn test_watchtower_lengthens_the_warning() {
    let rules = &GameConfigs::get().sim.defence;
    let first_warning = |watchtower: Option<Cell>| -> (u32, bool) {
        let mut env = grass_map();
        if let Some(cell) = watchtower {
            test_utils::spawn_building(&mut env, cell, "watchtower");
        }
        let start = month(1).ordinal_month();
        let mission =
            def(json!({ "raids": [{ "id": "pirates", "month": 6, "from": "north", "size": 3, "warning_months": 2 }] }));
        env.new_sim_context(0.0).defence_mut().start(Some(&mission), false, start, rules, &mut rng());
        for m in 1..=6 {
            defence::on_new_month(&env.new_sim_context(0.0), month(m));
            for notice in env.sim.defence_mut().take_notices() {
                if let DefenceNotice::RaidWarning { months_left, watched, .. } = notice {
                    return (months_left, watched);
                }
            }
        }
        panic!("no warning")
    };
    assert_eq!(first_warning(None), (2, false));
    let north = at(30, 16); // (46, 32): +x of the middle.
    let south = at(0, 16);
    assert_eq!(defence::towers::side_of(&grass_map().tile_map, north), MapSide::North);
    assert_eq!(defence::towers::side_of(&grass_map().tile_map, south), MapSide::South);
    assert_eq!(first_warning(Some(north)), (2 + rules.watch_months, true), "seen early");
    assert_eq!(first_warning(Some(south)), (2, false), "it watches the south");
}

// While a watchtower works, the minimap's tracks show each raider on the map and its way ahead; with
// none, none.
fn test_watchtower_tracks_the_approach() {
    let mut env = grass_map();
    let yard = test_utils::spawn_building(&mut env, at(14, 14), "storage_yard");
    test_utils::find_building_mut(&mut env, yard).receive_resources(ResourceKind::Rice, 30);
    raid_now(&mut env, RaidFrom::Cell([at(4, 4).x, at(4, 4).y]), 1, RaidKind::Raiders);
    steps(&mut env, 3);
    assert_eq!(raiders(&env).len(), 1);
    assert!(env.sim.defence().tracks().is_empty(), "no watchtower");

    test_utils::spawn_building(&mut env, at(20, 20), "watchtower");
    test_utils::tick(&mut env, 0.1);
    let tracks = env.sim.defence().tracks();
    assert_eq!(tracks.len(), 1, "the raider");
    assert!(tracks[0].way.len() >= 2, "and its way ahead: {:?}", tracks[0]);
    clear_units(&mut env);
    until_raid_over(&mut env, 10);
    test_utils::tick(&mut env, 0.1);
    assert!(env.sim.defence().tracks().is_empty(), "the raid is over");
}

// ----------------------------------------------
// Phase 4: garrisons, fortresses, militia and weapons
// ----------------------------------------------

// A garrison (or fortress, by `name`) at `cell` with a road beside it, and its trained militia;
// returns it and its base cell. It sends no runner for weapons (tests stock it by hand).
fn garrison_at(env: &mut TestEnvironment, cell: Cell, name: &str, spearmen: u32, archers: u32) -> (BuildingKindAndId, Cell) {
    let garrison = test_utils::spawn_building(env, cell, name);
    let mut freeze = true;
    assert!(
        test_utils::find_building_mut(env, garrison)
            .debug_options()
            .set_debug_option_by_name("freeze_stock_update", GameObjectDebugVarRef::Bool(&mut freeze))
    );
    let range = test_utils::find_building(env, garrison).cell_range();
    let road_x = range.end.x + 1;
    let road: Vec<Cell> = (range.start.y - 2..=range.end.y + 2).map(|y| Cell::new(road_x, y)).collect();
    test_utils::place_road(env, &road);
    steps(env, 1); // Its road link.
    let base = test_utils::find_building(env, garrison).base_cell();
    let state = env.sim.defence_mut().garrison_mut(base);
    state.spearmen = spearmen;
    state.archers = archers;
    (garrison, base)
}

fn militia_out(env: &TestEnvironment, garrison: Cell) -> Vec<UnitId> {
    env.sim
        .defence()
        .garrison_at(garrison)
        .map(|state| state.out.iter().map(|militia| militia.unit).collect())
        .unwrap_or_default()
}

fn defend_task(env: &TestEnvironment, unit: UnitId) -> Option<UnitTaskDefend> {
    env.world.find_unit(unit)?.current_task_as::<UnitTaskDefend>(env.sim.task_manager()).cloned()
}

fn weapons(env: &TestEnvironment, building: BuildingKindAndId) -> u32 {
    test_utils::find_building(env, building).available_resources(ResourceKind::Weapons)
}

// The weapons workshop makes a weapon from a metal and a wood, a batch every production cycle.
fn test_weapons_workshop_makes_weapons() {
    let mut env = grass_map();
    let workshop = test_utils::spawn_building(&mut env, at(10, 10), "weapons_workshop");
    let building = test_utils::find_building_mut(&mut env, workshop);
    assert_eq!(building.receive_resources(ResourceKind::Metal, 2), 2);
    assert_eq!(building.receive_resources(ResourceKind::Wood, 1), 1);
    test_utils::tick_until(&mut env, 200, STEP, |env| {
        test_utils::find_building(env, workshop)
            .stock()
            .iter()
            .any(|item| item.kind == ResourceKind::Weapons && item.count != 0)
    });
    let stock = test_utils::find_building(&env, workshop).stock();
    let count = |kind| stock.iter().find(|item| item.kind == kind).map_or(0, |item| item.count);
    assert_eq!((count(ResourceKind::Weapons), count(ResourceKind::Metal), count(ResourceKind::Wood)), (1, 1, 0));
    // Without wood it makes no more.
    let cycles = (60.0 / STEP) as usize;
    steps(&mut env, cycles);
    let stock = test_utils::find_building(&env, workshop).stock();
    assert_eq!(stock.iter().find(|item| item.kind == ResourceKind::Weapons).map_or(0, |item| item.count), 1);
    clear_units(&mut env);
}

// Weapons are a raw material, stored in the storage yards.
fn test_storage_yards_take_weapons() {
    assert!(ResourceKind::raw_materials().intersects(ResourceKind::Weapons));
    assert_eq!(ResourceKind::Weapons.name(), "Weapons");
    let mut env = grass_map();
    let yard = test_utils::spawn_building(&mut env, at(10, 10), "storage_yard");
    assert_eq!(test_utils::find_building_mut(&mut env, yard).receive_resources(ResourceKind::Weapons, 5), 5);
    let granary = test_utils::spawn_building(&mut env, at(20, 20), "granary");
    assert_eq!(test_utils::find_building_mut(&mut env, granary).receive_resources(ResourceKind::Weapons, 5), 0);
}

// A garrison trains a spearman every `militia_train_secs` while it has a weapon for him, each taking
// one from its stock, up to its number; without weapons it waits.
fn test_garrison_trains_with_weapons() {
    let rules = &GameConfigs::get().sim.defence;
    let mut env = grass_map();
    let (garrison, base) = garrison_at(&mut env, at(10, 10), "garrison", 0, 0);
    let train_steps = (rules.militia_train_secs / STEP) as usize;
    steps(&mut env, train_steps + 2);
    assert_eq!(env.sim.defence().garrison_at(base).unwrap().spearmen, 0, "no weapons, no militia");

    assert_eq!(test_utils::find_building_mut(&mut env, garrison).receive_resources(ResourceKind::Weapons, 2), 2);
    steps(&mut env, 1);
    assert_eq!(env.sim.defence().garrison_at(base).unwrap().spearmen, 1, "the time was full: one at once");
    assert_eq!(weapons(&env, garrison), 1);
    steps(&mut env, train_steps);
    assert_eq!(env.sim.defence().garrison_at(base).unwrap().spearmen, 2);
    assert_eq!(weapons(&env, garrison), 0);

    // Up to its number, no more.
    let cap = rules.garrison_spearmen;
    let building = test_utils::find_building_mut(&mut env, garrison);
    building.receive_resources(ResourceKind::Weapons, 4);
    steps(&mut env, train_steps * 6);
    let state = env.sim.defence().garrison_at(base).unwrap();
    assert_eq!((state.spearmen, state.archers), (cap, 0), "a garrison trains no archers");
    assert_eq!(weapons(&env, garrison), 4 - (cap - 2), "a weapon each");
}

// A fortress trains spearmen and archers in turn, spearmen first, each up to its number.
fn test_fortress_trains_spearmen_and_archers() {
    let rules = &GameConfigs::get().sim.defence;
    let mut env = grass_map();
    let (fortress, base) = garrison_at(&mut env, at(10, 10), "fortress", 0, 0);
    test_utils::find_building_mut(&mut env, fortress).receive_resources(ResourceKind::Weapons, 8);
    let train_steps = (rules.militia_train_secs / STEP) as usize;
    steps(&mut env, 1);
    assert_eq!(env.sim.defence().garrison_at(base).map(|state| (state.spearmen, state.archers)), Some((0, 0)));
    steps(&mut env, train_steps);
    assert_eq!(env.sim.defence().garrison_at(base).map(|state| (state.spearmen, state.archers)), Some((1, 0)));
    steps(&mut env, train_steps);
    assert_eq!(env.sim.defence().garrison_at(base).map(|state| (state.spearmen, state.archers)), Some((1, 1)));
    steps(&mut env, train_steps * 2);
    assert_eq!(env.sim.defence().garrison_at(base).map(|state| (state.spearmen, state.archers)), Some((2, 2)));
    // Its stock holds 8: they're all trained in the end, the rest spearmen once the archers are full.
    test_utils::find_building_mut(&mut env, fortress).receive_resources(ResourceKind::Weapons, 8);
    steps(&mut env, train_steps * 12);
    let state = env.sim.defence().garrison_at(base).unwrap();
    assert_eq!((state.spearmen, state.archers), (rules.fortress_spearmen, rules.fortress_archers));
}

// A raider standing within a garrison's reach: its spearmen come out at its road link, close in,
// strike it until it falls, and go back in once none is left (still counted, the out list empty).
fn test_militia_sally_fight_and_come_home() {
    let mut env = grass_map();
    let (_, base) = garrison_at(&mut env, at(10, 10), "garrison", 2, 0);
    let [raider] = standing_raiders(&mut env, &[at(17, 12)])[..] else { panic!("a raider") };
    steps(&mut env, 1);
    let out = militia_out(&env, base);
    assert_eq!(out.len(), 2, "both came out");
    for unit in &out {
        assert!(test_utils::find_unit(&env, *unit).is(UnitConfigKey::Militia));
    }

    test_utils::tick_until(&mut env, 120, STEP, |env| !test_utils::unit_exists(env, raider) || health(env, raider) == 0);
    let state = env.sim.defence().garrison_at(base).unwrap();
    assert!(state.kills == 1 && state.hits >= 4, "{state:?}");
    let fallen = |env: &TestEnvironment| {
        let defence = env.sim.defence();
        defence.under_way().iter().map(|raid| raid.fallen).sum::<u32>()
            + defence.log().iter().map(|raid| raid.fallen).sum::<u32>()
    };
    assert_eq!(fallen(&env), 1, "the raid counts it");

    test_utils::tick_until(&mut env, 200, STEP, |env| militia_out(env, base).is_empty());
    let state = env.sim.defence().garrison_at(base).unwrap();
    assert_eq!((state.spearmen, state.fallen), (2, 0), "they went back in");
    assert!(state.rest_secs > 0.0, "and rest a moment");
    for unit in out {
        assert!(!test_utils::unit_exists(&env, unit));
    }
    clear_units(&mut env);
}

// A raider beyond the garrison's reach (its effect radius round its footprint) brings no one out.
fn test_militia_stay_in_for_raiders_beyond_reach() {
    let mut env = grass_map();
    let (garrison, base) = garrison_at(&mut env, at(4, 4), "garrison", 2, 0);
    let reach = game::building::config::BuildingConfigs::get().find_service_config(BuildingKind::Garrison).effect_radius;
    let range = test_utils::find_building(&env, garrison).cell_range();
    standing_raiders(&mut env, &[Cell::new(range.end.x + reach + 2, range.end.y)]);
    steps(&mut env, 4);
    assert!(militia_out(&env, base).is_empty());
    clear_units(&mut env);
}

// A fortress's archers stand off within their bow's range and shoot: the arrow is theirs, hits a
// raider standing, and the fortress counts it; they never close in next to it.
fn test_archers_shoot_from_range() {
    let rules = &GameConfigs::get().sim.defence;
    let mut env = grass_map();
    let (_, base) = garrison_at(&mut env, at(4, 10), "fortress", 0, 1);
    let [raider] = standing_raiders(&mut env, &[at(20, 11)])[..] else { panic!("a raider") };
    steps(&mut env, 1);
    let [archer] = militia_out(&env, base)[..] else { panic!("the archer came out") };
    assert!(test_utils::find_unit(&env, archer).is(UnitConfigKey::Archer));

    test_utils::tick_until(&mut env, 100, STEP, |env| !env.sim.defence().arrows().is_empty());
    let arrow = &env.sim.defence().arrows()[0];
    assert_eq!(arrow.from, ArrowFrom::Archer { garrison: base, unit: archer });
    assert_eq!(arrow.target, raider);
    let (here, there) = (test_utils::find_unit(&env, archer).cell(), at(20, 11));
    let distance = (((here.x - there.x).pow(2) + (here.y - there.y).pow(2)) as f32).sqrt();
    assert!(distance > 1.5 && distance <= rules.archer_range_cells, "within his bow's range, not next to it: {distance}");
    assert_eq!(defend_task(&env, archer).unwrap().state, UnitTaskDefendState::Shooting);

    until_arrows_land(&mut env);
    assert_eq!(health(&env, raider), DEFAULT_MAX_HEALTH - rules.archer_damage);
    let state = env.sim.defence().garrison_at(base).unwrap();
    assert_eq!((state.loosed, state.hits), (1, 1));
    clear_units(&mut env);
}

// A raider striking a house turns on a spearman come up beside it, and strikes him.
fn test_raiders_turn_on_militia_beside_them() {
    let mut env = grass_map();
    house_with(&mut env, at(14, 10), "house2", 3);
    raid_now(&mut env, RaidFrom::Cell([at(14, 2).x, at(14, 2).y]), 1, RaidKind::Raiders);
    test_utils::tick_until(&mut env, 200, STEP, |env| {
        raiders(env)
            .first()
            .and_then(|raider| raid_task(env, *raider))
            .is_some_and(|task| task.state == UnitTaskRaidState::AtTarget)
    });
    let raider = raiders(&env)[0];
    let at_cell = test_utils::find_unit(&env, raider).cell();
    // A spearman beside it (out of a garrison far off, by hand).
    let (_, base) = garrison_at(&mut env, at(28, 28), "garrison", 0, 0);
    let spearman = test_utils::spawn_unit(&mut env, Cell::new(at_cell.x, at_cell.y - 1), UnitConfigKey::Militia);
    env.sim
        .defence_mut()
        .garrison_mut(base)
        .out
        .push(game::sim::defence::MilitiaOut { unit: spearman, kind: MilitiaKind::Spearman });
    steps(&mut env, 1);
    let task = raid_task(&env, raider).expect("its task");
    assert_eq!((task.state, task.victim), (UnitTaskRaidState::Fighting, Some(spearman)));
    steps(&mut env, 4);
    assert!(health(&env, spearman) < 120, "struck by the raider");
    defence::raids::end_raids_now(&env.new_sim_context(0.0), None, 0);
    clear_units(&mut env);
}

// A militiaman who falls is a resident lost from the house giving his garrison its workers, and his
// garrison a worker; he lies in his own fall a while; it has one fewer and trains another with its
// next weapon.
fn test_fallen_militiaman_is_trained_again() {
    let rules = &GameConfigs::get().sim.defence;
    cheats::get_mut().freeze_labour = false;
    let mut env = grass_map();
    let (garrison, base) = garrison_at(&mut env, at(10, 10), "garrison", 1, 0);
    let range = test_utils::find_building(&env, garrison).cell_range();
    let house = house_with(&mut env, Cell::new(range.end.x + 2, range.start.y), "house2", 3);
    labour::allocate(&env.new_sim_context(0.0));
    cheats::get_mut().freeze_labour = true;
    let employees = |env: &TestEnvironment| {
        test_utils::find_building(env, garrison).workers().unwrap().as_employer().unwrap().employee_count()
    };
    let staff = employees(&env);
    assert!(staff >= 1, "the garrison has workers");

    let [_raider] = standing_raiders(&mut env, &[Cell::new(range.end.x + 6, range.end.y)])[..] else { panic!() };
    steps(&mut env, 1);
    let [spearman] = militia_out(&env, base)[..] else { panic!("he came out") };
    defence::raids::fall(&env.new_sim_context(0.0), spearman, Some(0));

    let state = env.sim.defence().garrison_at(base).unwrap();
    assert_eq!((state.spearmen, state.fallen, state.out.len()), (0, 1, 0));
    assert_eq!(population(&env, house), 2, "his house lost him");
    assert_eq!(employees(&env), staff - 1, "his garrison a worker");
    let raid = &env.sim.defence().under_way()[0];
    assert_eq!((raid.losses.militia_killed, raid.losses.walkers_killed, raid.losses.residents_lost), (1, 0, 1));
    assert!(
        test_utils::find_unit(&env, spearman).current_task_as::<UnitTaskFallen>(env.sim.task_manager()).is_some(),
        "he lies where he fell"
    );
    defence::raids::end_raids_now(&env.new_sim_context(0.0), None, 0);
    clear_units(&mut env);

    test_utils::find_building_mut(&mut env, garrison).receive_resources(ResourceKind::Weapons, 1);
    steps(&mut env, (rules.militia_train_secs / STEP) as usize + 2);
    assert_eq!(env.sim.defence().garrison_at(base).unwrap().spearmen, 1, "trained again");
}

// A raid on a store guarded by a garrison's spearmen, a fortress's archers and a tower: the raiders
// fall to them, and their kills are the raid's fallen.
fn test_militia_and_towers_repel_a_raid() {
    let mut env = grass_map();
    let yard = test_utils::spawn_building(&mut env, at(4, 4), "storage_yard");
    test_utils::find_building_mut(&mut env, yard).receive_resources(ResourceKind::Rice, 60);
    let (_, garrison) = garrison_at(&mut env, at(10, 4), "garrison", 4, 0);
    let (_, fortress) = garrison_at(&mut env, at(4, 12), "fortress", 0, 4);
    draw(&mut env, at(12, 12), at(12, 14), RoadKind::Palisade);
    assert!(matches!(place_tower(&mut env, at(13, 13), false), PlaceOrClearResult::PlacedTile(_)));
    raid_now(&mut env, RaidFrom::Cell([at(20, 10).x, at(20, 10).y]), 4, RaidKind::Raiders);
    until_raid_over(&mut env, 1200);
    let record = env.sim.defence().log().last().expect("the raid's record").clone();
    assert!(record.fallen >= 2, "{record:?}");
    let defence = env.sim.defence();
    let kills = defence.garrison_at(garrison).unwrap().kills
        + defence.garrison_at(fortress).unwrap().kills
        + defence.towers().iter().map(|tower| tower.kills).sum::<u32>();
    assert_eq!(kills, record.fallen);
    test_utils::tick_until(&mut env, 400, STEP, |env| {
        militia_out(env, garrison).is_empty() && militia_out(env, fortress).is_empty()
    });
    assert!(militia_out(&env, garrison).is_empty() && militia_out(&env, fortress).is_empty(), "all back in");
    clear_units(&mut env);
}

// The garrisons' militia, those out with them, and the archers' arrows come back from a save as
// they were.
fn test_militia_survive_a_save() {
    let mut env = grass_map();
    let (_, base) = garrison_at(&mut env, at(4, 10), "fortress", 2, 2);
    standing_raiders(&mut env, &[at(18, 11)]);
    test_utils::tick_until(&mut env, 100, STEP, |env| !env.sim.defence().arrows().is_empty());
    let saved = serde_json::to_string(env.sim.defence()).unwrap();
    let loaded: CityDefence = serde_json::from_str(&saved).unwrap();
    assert_eq!(loaded.garrisons(), env.sim.defence().garrisons());
    assert_eq!(loaded.arrows(), env.sim.defence().arrows());
    assert_eq!(loaded.garrison_at(base).unwrap().out.len(), 4);
    clear_units(&mut env);
}

// ----------------------------------------------
// Phase 5: ratings, goals, failure and the UI
// ----------------------------------------------

fn record(
    id: &str,
    losses: game::sim::defence::RaidLosses,
    palace_lost: bool,
    ended: u32,
) -> game::sim::defence::RaidRecord {
    game::sim::defence::RaidRecord {
        id: id.into(),
        kind: RaidKind::Raiders,
        size: 3,
        arrived: ended,
        ended,
        fallen: 0,
        losses,
        palace_lost,
        by_water: false,
        boats_sunk: 0,
    }
}

fn looted() -> game::sim::defence::RaidLosses {
    game::sim::defence::RaidLosses { gold_taken: 20, ..Default::default() }
}

fn rating_driver(env: &TestEnvironment, kind: game::ratings::RatingKind, id: &str) -> Option<i32> {
    env.sim.ratings().get(kind).drivers.iter().find(|driver| driver.id == id).map(|driver| driver.value)
}

fn recompute_ratings(env: &mut TestEnvironment) {
    env.world.refresh_stats(env.sim.stats_sources());
    game::ratings::recompute(&env.new_sim_context(0.0));
}

// A mission's raid to come, so the game knows raids (CityDefence::faces_raids).
fn schedule_a_raid(env: &mut TestEnvironment) {
    let now = env.sim.calendar().ordinal_month();
    let mission = def(json!({ "raids": [{ "id": "later", "month": 12, "from": "north", "size": 3 }] }));
    let context = env.new_sim_context(0.0);
    context.defence_mut().start(Some(&mission), false, now, &GameConfigs::get().sim.defence, &mut rng());
}

// SurviveAttacks counts the raids that ended without the palace lost, RaidsRepelled those that
// destroyed and took nothing, through the world stats.
fn test_goals_count_raids_survived_and_repelled() {
    use game::{campaign::config::MissionGoal, sim::defence::RaidLosses};
    let mut env = grass_map();
    let razed = RaidLosses { buildings_destroyed: 1, ..Default::default() };
    {
        let log = env.sim.defence_mut().log_mut();
        log.push(record("repelled", RaidLosses::default(), false, 0));
        log.push(record("looted", looted(), false, 0));
        log.push(record("sacked", razed, true, 0));
    }
    let log = env.sim.defence().log();
    assert!(log[0].repelled() && !log[0].looted());
    assert!(!log[1].repelled() && log[1].looted());
    assert!(!log[2].repelled() && !log[2].looted() && log[2].palace_lost);
    assert!(env.sim.defence().palace_lost());

    env.world.refresh_stats(env.sim.stats_sources());
    let stats = env.world.stats();
    assert_eq!((stats.defence.raids, stats.defence.survived, stats.defence.repelled), (3, 2, 1));
    let survive = |min| MissionGoal::SurviveAttacks { min };
    let repel = |min| MissionGoal::RaidsRepelled { min };
    assert_eq!((survive(2).target(), survive(2).achieved(stats)), (2, 2));
    assert!(survive(2).is_met(stats) && !survive(3).is_met(stats));
    assert!(repel(1).is_met(stats) && !repel(2).is_met(stats));
    assert_eq!(repel(1).achieved(stats), 1);
    assert!(survive(1).problem().is_none());
}

// Security's `defence` reads the residents a working garrison with militia trained reaches (a tower
// in range counts too), and both defence drivers count only in a game that knows raids.
fn test_defence_drivers_count_only_with_raids() {
    use game::ratings::RatingKind;
    let mut env = grass_map();
    let (_, base) = garrison_at(&mut env, at(10, 10), "garrison", 2, 0);
    house_with(&mut env, at(14, 8), "house2", 6); // In its reach.
    house_with(&mut env, at(29, 29), "house2", 6); // Beyond it.

    recompute_ratings(&mut env);
    assert_eq!(rating_driver(&env, RatingKind::Security, "defence"), None, "no raids: not offered");
    assert_eq!(rating_driver(&env, RatingKind::Security, "attacks"), None);
    assert_eq!(rating_driver(&env, RatingKind::Legitimacy, "attacks"), None);

    schedule_a_raid(&mut env);
    recompute_ratings(&mut env);
    let cap = 12.0_f32;
    assert_eq!(
        rating_driver(&env, RatingKind::Security, "defence"),
        Some((cap * 6.0 / 12.0).round() as i32),
        "half reached"
    );
    assert_eq!(rating_driver(&env, RatingKind::Security, "attacks"), Some(0), "no raid over yet");
    assert_eq!(rating_driver(&env, RatingKind::Legitimacy, "attacks"), Some(0));

    // A garrison without militia defends no one.
    env.sim.defence_mut().garrison_mut(base).spearmen = 0;
    recompute_ratings(&mut env);
    assert_eq!(rating_driver(&env, RatingKind::Security, "defence"), Some(0));
}

// Security's `attacks`: a raid repelled lifts it, one that carried something off lowers it; the
// Mandate's: a raid that looted or took the palace lowers it; each fading over the months.
fn test_attacks_drivers_read_the_log() {
    use game::{ratings::RatingKind, sim::defence::RaidLosses};
    let mut env = grass_map();
    house_with(&mut env, at(14, 8), "house2", 6);
    schedule_a_raid(&mut env);
    let now = env.sim.calendar().ordinal_month();
    let fade = GameConfigs::get().sim.ratings.fade_months;

    env.sim.defence_mut().log_mut().push(record("repelled", RaidLosses::default(), false, now));
    recompute_ratings(&mut env);
    assert_eq!(rating_driver(&env, RatingKind::Security, "attacks"), Some(4));
    assert_eq!(rating_driver(&env, RatingKind::Legitimacy, "attacks"), Some(0));

    env.sim.defence_mut().log_mut().push(record("looted", looted(), false, now));
    recompute_ratings(&mut env);
    assert_eq!(rating_driver(&env, RatingKind::Security, "attacks"), Some(4 - 5));
    assert_eq!(rating_driver(&env, RatingKind::Legitimacy, "attacks"), Some(-6));

    env.sim.defence_mut().log_mut().push(record("sacked", RaidLosses::default(), true, now));
    recompute_ratings(&mut env);
    assert_eq!(rating_driver(&env, RatingKind::Legitimacy, "attacks"), Some(-25), "held to its floor");

    // Half forgotten after half the fading months, gone after all of them.
    let log = env.sim.defence_mut().log_mut();
    log.retain(|raid| raid.id == "looted");
    log[0].ended = now - fade / 2;
    recompute_ratings(&mut env);
    assert_eq!(rating_driver(&env, RatingKind::Legitimacy, "attacks"), Some(-3));
    env.sim.defence_mut().log_mut()[0].ended = now - fade;
    recompute_ratings(&mut env);
    assert_eq!(rating_driver(&env, RatingKind::Security, "attacks"), Some(0));
    assert_eq!(rating_driver(&env, RatingKind::Legitimacy, "attacks"), Some(0));
}

// The palace (or citadel) brought down while raiders are in the city, whatever brought it down,
// counts as lost for each raid under way and in its record; brought down with no raid, it doesn't.
fn test_the_palace_lost_in_a_raid() {
    use game::building::destruction::{self, Destruction};
    let mut env = grass_map();
    let palace = test_utils::spawn_building(&mut env, at(14, 14), "governor_palace");
    assert!(destruction::destroy_building(&env.new_sim_context(0.0), palace, Destruction::Collapsed));
    assert!(!env.sim.defence().palace_lost(), "no raid under way");

    let palace = test_utils::spawn_building(&mut env, at(20, 20), "governor_palace");
    raid_now(&mut env, RaidFrom::Cell([at(4, 4).x, at(4, 4).y]), 1, RaidKind::WarParty);
    test_utils::find_building_mut(&mut env, palace).risks_mut().start_burning(1.0);
    assert!(destruction::destroy_building(&env.new_sim_context(0.0), palace, Destruction::BurntDown));
    assert!(env.sim.defence().under_way()[0].palace_lost, "burnt down while raiders were in the city");
    defence::raids::end_raids_now(&env.new_sim_context(0.0), None, 0);
    let record = env.sim.defence().log().last().unwrap();
    assert!(record.palace_lost && !record.repelled());
    env.world.refresh_stats(env.sim.stats_sources());
    assert_eq!(env.world.stats().defence.survived, 0);
    clear_units(&mut env);
}

// With its failure block's `city_falls`, the palace lost in a raid loses the game at once (and the
// month's check, should it be missed); without it, or once the goals are met, it doesn't.
fn test_the_city_falls_where_the_mission_says() {
    use game::{
        building::destruction::{self, Destruction},
        campaign::{self, CampaignPrompt},
        custom_game::{self, ActiveCustomGame, ChosenMap, CustomGameSettings, Difficulty, MapConfigs},
        ratings::{FailureReason, FailureSwitches, failure},
        realm::Realm,
    };
    if !MapConfigs::is_initialized() {
        MapConfigs::load();
    }
    campaign::initialize();
    campaign::reset();
    let settings = CustomGameSettings {
        realm: Realm::DaiLong,
        map_id: "blank".into(),
        map: ChosenMap::Blank { width: 64, height: 64, terrain: game::tile::sets::PresetTiles::Grass },
        calendar: custom_game::starting_dates(Realm::DaiLong).into_iter().next().unwrap(),
        starting_gold: 2500,
        difficulty: Difficulty::Normal,
        fires_and_collapses: false,
        fast_construction: false,
        seasons_and_floods: false,
        raids: true,
        goal_set: None,
        failure: true,
    };
    custom_game::set_active(Some(ActiveCustomGame::from_settings(&settings)));

    let fall = |env: &mut TestEnvironment, switches: FailureSwitches| -> Option<FailureReason> {
        env.sim.ratings_mut().start(switches);
        let palace = test_utils::spawn_building(env, at(14, 14), "governor_palace");
        raid_now(env, RaidFrom::Cell([at(4, 4).x, at(4, 4).y]), 1, RaidKind::WarParty);
        assert!(destruction::destroy_building(&env.new_sim_context(0.0), palace, Destruction::Collapsed));
        defence::raids::end_raids_now(&env.new_sim_context(0.0), None, 0);
        clear_units(env);
        env.sim.ratings().failure()
    };

    // A custom game's Failure switch doesn't let the city fall (decision Q10).
    let mut env = grass_map();
    assert_eq!(fall(&mut env, FailureSwitches::ON), None);
    assert_eq!(campaign::take_pending_prompt(), None);

    let falls = FailureSwitches { city_falls: true, ..FailureSwitches::ON };
    let mut env = grass_map();
    assert_eq!(fall(&mut env, falls), Some(FailureReason::CityFallen), "lost at once");
    assert_eq!(campaign::take_pending_prompt(), Some(CampaignPrompt::MissionFailed));

    // The month's check finds a fallen city the moment missed (a save made just then).
    let mut env = grass_map();
    env.sim.ratings_mut().start(falls);
    env.sim.ratings_mut().set_value(game::ratings::RatingKind::Legitimacy, 50);
    env.sim.defence_mut().log_mut().push(record("sacked", Default::default(), true, 0));
    let terms = failure::MissionTerms { completed: false, time_limit_months: None, goals_met: false };
    assert_eq!(failure::check_failure(&env.new_sim_context(0.0), Some(&terms)), Some(FailureReason::CityFallen));
    let mut env = grass_map();
    env.sim.ratings_mut().start(falls);
    env.sim.ratings_mut().set_value(game::ratings::RatingKind::Legitimacy, 50);
    env.sim.defence_mut().log_mut().push(record("sacked", Default::default(), true, 0));
    let done = failure::MissionTerms { completed: true, ..terms };
    assert_eq!(failure::check_failure(&env.new_sim_context(0.0), Some(&done)), None, "finished: it can't be lost");

    custom_game::set_active(None);
    campaign::reset();
}

// The Defence lens: offered in a game with raids or walls; the towers' and garrisons' reach, the
// defences at work, the houses they reach or not, the walls by their condition and the watched
// side's edge.
fn test_the_defence_lens() {
    use game::tile::minimap::{
        MinimapLens,
        lens::{self, LensContext, LensData, LensOffer},
        style::MinimapStyle,
    };
    let mut env = grass_map();
    let offer = |env: &TestEnvironment| LensOffer::new(env.sim.floods(), env.sim.defence());
    assert!(!MinimapLens::offered(offer(&env)).contains(&MinimapLens::Defence), "no raids, no walls");
    draw(&mut env, at(4, 2), at(4, 6), RoadKind::Palisade);
    assert!(MinimapLens::offered(offer(&env)).contains(&MinimapLens::Defence), "a wall");

    let (garrison, _) = garrison_at(&mut env, at(10, 10), "garrison", 2, 0);
    let idle = test_utils::spawn_building(&mut env, at(20, 4), "garrison"); // No militia.
    let near = house_with(&mut env, at(14, 8), "house2", 6);
    let far = house_with(&mut env, at(29, 29), "house2", 6);
    let watchtower = test_utils::spawn_building(&mut env, at(29, 14), "watchtower");
    let rules = &GameConfigs::get().sim.defence;
    let cracked = at(4, 3);
    assert!(env.sim.defence_mut().set_wall_condition(cracked, 1.0, rules));

    let style = MinimapStyle::default();
    let mut data = LensData::default();
    let context = env.new_sim_context(0.0);
    let map_size = context.tile_map().size_in_cells();
    let lens_context =
        LensContext { sim: &context, features: context.tile_map().minimap().features(), map_size, style: &style };
    lens::provider(MinimapLens::Defence).expect("a provider").compute(&lens_context, &mut data);

    let colors = &style.lenses;
    let color_of = |handle: BuildingKindAndId| {
        let base = context.find_building(handle.kind, handle.id).unwrap().base_cell();
        *data.building_colors.get(&(base.y, base.x)).expect("a colour")
    };
    assert_eq!(color_of(garrison), colors.defence_post.color(), "at work");
    assert_eq!(color_of(idle), colors.defence_idle.color(), "no militia");
    assert_eq!(color_of(near), colors.defence_covered.color());
    assert_eq!(color_of(far), colors.defence_exposed.color());
    assert!(context.find_building(watchtower.kind, watchtower.id).unwrap().is_operational(), "staffed");
    assert_eq!(color_of(watchtower), colors.defence_post.color());

    // The garrison's reach in the heat field, nothing far from it.
    let index = |cell: Cell| (cell.y * map_size.width + cell.x) as usize;
    assert!(data.values[index(at(12, 12))] > 0 && data.values[index(at(29, 29))] == 0);

    // The walls by condition: the cracked piece near breaking, the others sound.
    let mark = |cell: Cell| data.cell_colors.iter().find(|(at, _)| *at == cell).map(|(_, color)| *color);
    assert_eq!(mark(at(4, 5)), Some(colors.wall_sound.color()));
    assert!(mark(cracked).is_some_and(|color| color != colors.wall_sound.color()));
    // The watchtower nearest the north side (+x) watches its edge: marks along the playable area's
    // edge there, none on the south's.
    let watched: Vec<Cell> =
        data.cell_colors.iter().filter(|(_, color)| *color == colors.watched_side.color()).map(|(cell, _)| *cell).collect();
    assert!(!watched.is_empty(), "the watched edge");
    let middle = map_size.width / 2;
    assert!(watched.iter().all(|cell| cell.x > middle), "{watched:?}");
    assert!(data.legend.iter().any(|(_, label)| label == "Raiders"));
}

// A raider's panel says what it's doing and how hurt it is, its tone bad; a gatehouse's says
// whether it's shut and its condition.
fn test_raider_and_gatehouse_panels() {
    use game::inspect::{InspectTarget, Section, Tone, inspect_target};
    let mut env = grass_map();
    let yard = test_utils::spawn_building(&mut env, at(14, 14), "storage_yard");
    test_utils::find_building_mut(&mut env, yard).receive_resources(ResourceKind::Rice, 20);
    raid_now(&mut env, RaidFrom::Cell([at(4, 4).x, at(4, 4).y]), 1, RaidKind::Raiders);
    steps(&mut env, 2);
    let raider = raiders(&env)[0];
    env.world.find_unit_mut(raider).expect("the raider").set_health(40);
    let cell = test_utils::find_unit(&env, raider).cell();
    let report =
        inspect_target(&env.new_sim_context(0.0), &InspectTarget::Unit { id: raider, cell }, game::realm::Realm::DaiLong)
            .expect("a report");
    assert!(report.subtitle.starts_with("Raider"), "{}", report.subtitle);
    let status = report.status.expect("a status");
    assert!(status.tone == Tone::Bad, "{}", status.word);
    assert!(["Raiding", "Breaking through", "Fighting", "Making off"].contains(&status.word.as_str()), "{}", status.word);
    let rows: Vec<(String, String)> = report
        .sections
        .iter()
        .flat_map(|section| match section {
            Section::Values { rows, .. } => rows.iter().map(|row| (row.label.clone(), row.value.clone())).collect(),
            _ => Vec::new(),
        })
        .collect();
    assert!(rows.contains(&("Health".to_string(), "40 of 100".to_string())), "{rows:?}");

    // Making off with its load (kept in its task): the panel says what it carries.
    test_utils::tick_until(&mut env, 200, STEP, |env| raid_task(env, raider).is_some_and(|task| task.retreating));
    let cell = test_utils::find_unit(&env, raider).cell();
    let report =
        inspect_target(&env.new_sim_context(0.0), &InspectTarget::Unit { id: raider, cell }, game::realm::Realm::DaiLong)
            .expect("a report");
    assert_eq!(report.status.map(|status| status.word).as_deref(), Some("Making off"));
    let load = GameConfigs::get().sim.defence.raider_load;
    let carrying: Vec<String> = report
        .sections
        .iter()
        .flat_map(|section| match section {
            Section::Values { rows, .. } => {
                rows.iter().filter(|row| row.label == "Carrying").map(|row| row.value.clone()).collect()
            }
            _ => Vec::new(),
        })
        .collect();
    assert_eq!(carrying, [format!("{load} rice")]);
    clear_units(&mut env);

    // A gatehouse in a palisade: open, its condition.
    let mut env = grass_map();
    draw(&mut env, at(10, 6), at(10, 12), RoadKind::Palisade);
    assert!(matches!(place_gatehouse(&mut env, at(10, 9), false), PlaceOrClearResult::PlacedTile(_)));
    let gate = env
        .world
        .find_building_for_cell(at(10, 9), &env.tile_map)
        .map(|building| BuildingKindAndId { kind: building.kind(), id: building.id() });
    let gate = gate.expect("a gatehouse");
    let report = inspect_target(
        &env.new_sim_context(0.0),
        &InspectTarget::Building { building: gate.kind, handle: gate, cell: at(10, 9) },
        game::realm::Realm::DaiLong,
    )
    .expect("a report");
    let gate_rows: Vec<String> = report
        .sections
        .iter()
        .flat_map(|section| match section {
            Section::Values { title, rows, .. } if title == "The gate" => {
                rows.iter().map(|row| format!("{}: {}", row.label, row.value)).collect()
            }
            _ => Vec::new(),
        })
        .collect();
    assert_eq!(gate_rows.first().map(String::as_str), Some("Gate: Open"), "{gate_rows:?}");
    assert!(gate_rows.iter().any(|row| row.starts_with("Condition:")), "{gate_rows:?}");
}

// The hidden test campaign's defence mission: its raid, its goals and its city that can fall.
fn test_the_shipped_defence_mission() {
    use game::campaign::config::{CampaignConfigs, MissionGoal};
    if !CampaignConfigs::is_initialized() {
        CampaignConfigs::load();
    }
    let configs = CampaignConfigs::get();
    let index = configs.find_by_id("test_defence").expect("the test_defence campaign");
    let campaign = configs.campaign(index).unwrap();
    assert!(campaign.hidden);
    let mission = &campaign.missions[0];
    let defence = mission.defence.as_ref().expect("its raids");
    assert_eq!(defence.raids.len(), 1);
    assert!(defence.problems().is_empty(), "{:?}", defence.problems());
    assert!(mission.failure.as_ref().unwrap().switches().city_falls);
    assert_eq!(mission.requirements.goals, [MissionGoal::SurviveAttacks { min: 1 }, MissionGoal::RaidsRepelled { min: 1 }]);
}

// ----------------------------------------------
// Phase 6: water defences and bridges
// ----------------------------------------------

// The first y the river's column at `x` holds in the playable area: its cell there is on the map's
// edge, where ships come in.
fn edge_y(env: &TestEnvironment, x: i32) -> i32 {
    (0..env.tile_map.size_in_cells().height)
        .find(|&y| env.tile_map.is_cell_within_playable_area(Cell::new(x, y)))
        .expect("a playable cell")
}

// A river three cells wide along y, at x at(10) to at(12), from the map's edge at its low y up to
// at(.., to_y) (None: on to the far edge), its shores drawn.
fn river(env: &mut TestEnvironment, to_y: impl Into<Option<i32>>) -> Vec<Cell> {
    let water = test_utils::find_water_def();
    let from = (10..=12).map(|x| edge_y(env, at(x, 0).x)).max().unwrap();
    let to = match to_y.into() {
        Some(to_y) => at(0, to_y).y,
        None => (from..env.tile_map.size_in_cells().height)
            .take_while(|&y| (10..=12).all(|x| env.tile_map.is_cell_within_playable_area(Cell::new(at(x, 0).x, y))))
            .last()
            .unwrap(),
    };
    let mut cells = Vec::new();
    for y in from..=to {
        for x in 10..=12 {
            let cell = Cell::new(at(x, 0).x, y);
            test_utils::place_terrain_by_def(env, cell, water);
            cells.push(cell);
        }
    }
    for &cell in &cells {
        game::tile::water::update_transitions(&mut env.tile_map, cell);
    }
    cells
}

fn terrain_at(env: &TestEnvironment, cell: Cell) -> (&'static str, &'static str) {
    let tile = env.tile_map.try_tile_from_layer(cell, TileMapLayerKind::Terrain).expect("a terrain tile");
    (tile.name(), tile.variation_name())
}

fn bridge_refusal(env: &mut TestEnvironment, from: Cell, to: Cell) -> Option<BridgeRefusal> {
    let segment = road::build_segment(&env.tile_map, from, to, RoadKind::Bridge);
    match TilePlacement::place_road_segment(&env.new_sim_context(0.0), &segment, true) {
        Ok(()) => None,
        Err(RoadSegmentError::Bridge(refusal)) => Some(refusal),
        Err(other) => panic!("a bridge from {from} to {to}: {other}"),
    }
}

fn clear_at(env: &mut TestEnvironment, cell: Cell, layer: TileMapLayerKind, undo_redo: bool) -> PlaceOrClearResult {
    let tile = env.tile_map.try_tile_from_layer(cell, layer).expect("a tile to clear");
    let tile: *const game::tile::Tile = tile;
    // SAFETY: the tile lives in the map until clear despawns it; nothing else touches the map meanwhile.
    TilePlacement::clear(&env.new_sim_context(0.0), unsafe { &*tile }, false, undo_redo)
}

// A bridge drawn across the river from bank to bank: a piece on each water cell, its ends and middle by
// its axis (along x, the drag's), a road over the water that the roads on both banks join, and the
// water under it still the river's (its shores, the flood's water), though no ship passes it.
fn test_bridge_spans_the_river() {
    let mut env = grass_map();
    river(&mut env, 30);
    let beside_before = terrain_at(&env, at(11, 19));

    draw(&mut env, at(4, 20), at(9, 20), RoadKind::Dirt);
    draw(&mut env, at(13, 20), at(18, 20), RoadKind::Dirt);
    let segment = road::build_segment(&env.tile_map, at(9, 20), at(13, 20), RoadKind::Bridge);
    assert_eq!(segment.path, vec![at(10, 20), at(11, 20), at(12, 20)], "the land at the drag's ends left off");
    assert_eq!(segment.axis, Some(bridge::Axis::NorthSouth));
    assert_eq!(segment.cost(), 90);
    TilePlacement::place_road_segment(&env.new_sim_context(0.0), &segment, true).expect("the bridge");

    assert_eq!(terrain_at(&env, at(10, 20)), ("bridge", "ns_south"));
    assert_eq!(terrain_at(&env, at(11, 20)), ("bridge", "ns_middle"));
    assert_eq!(terrain_at(&env, at(12, 20)), ("bridge", "ns_north"));
    assert_eq!(bridge::span_at(&env.tile_map, at(11, 20)), vec![at(10, 20), at(11, 20), at(12, 20)]);
    for x in 10..=12 {
        let node = env.tile_map.graph().node_kind(Node::new(at(x, 20))).expect("a node");
        assert!(node.is_road() && !node.is_water(), "{node}");
        assert!(game::tile::water::is_open_water(&env.tile_map, at(x, 20)), "the river under it");
        assert!(!game::tile::water::is_land(&env.tile_map, at(x, 20)), "water for the shores");
    }
    assert_eq!(terrain_at(&env, at(11, 19)), beside_before, "the water beside it draws no shore against it");
    assert_eq!(road_at(&env, at(9, 20)).1, N | S, "the road on the south bank joins it");
    assert_eq!(road_at(&env, at(13, 20)).1, N | S, "and on the north bank");
    assert!(path_exists(&mut env, NodeKind::Road, at(4, 20), at(18, 20)), "a road across");

    // The flood starts from the river's shores and never covers the bridge.
    let flood = game::sim::floods::reach_fill(&env.tile_map, &[at(11, 25)], 3, 0, |_| false);
    assert!(flood.contains(&at(9, 25)) && flood.contains(&at(13, 25)), "both banks");
    assert!(!flood.iter().any(|cell| bridge::is_bridge(&env.tile_map, *cell)), "{flood:?}");

    // A ship's water stops at it.
    let context = env.new_sim_context(0.0);
    let cut = game::trade::ships::find_water_path(&context, at(11, 15), |cell| cell == at(11, 25));
    assert!(cut.is_none(), "no ship passes under a wooden bridge");
}

// A bridge goes only across water, from land to land in a straight line, up to four cells: a drag over
// land, across land, over the river's widest, onto raised ground or over another bridge is refused,
// with its reason.
fn test_bridge_refusals() {
    let mut env = grass_map();
    river(&mut env, 30);
    // Wider at y 26: water at x 8 to 14.
    for y in 26..=27 {
        for x in [8, 9, 13, 14] {
            test_utils::place_terrain_by_def(&mut env, at(x, y), test_utils::find_water_def());
        }
    }
    // A pond at x 15 and 16 beside the river's bank at x 13 and 14, land between them at y 22.
    test_utils::place_terrain_by_def(&mut env, at(14, 22), test_utils::find_water_def());

    assert_eq!(bridge_refusal(&mut env, at(2, 20), at(6, 20)), Some(BridgeRefusal::NoWater));
    assert_eq!(bridge_refusal(&mut env, at(7, 26), at(15, 26)), Some(BridgeRefusal::TooWide));
    assert_eq!(bridge_refusal(&mut env, at(9, 22), at(15, 22)), Some(BridgeRefusal::NotAcross), "land at x 13");
    assert_eq!(bridge_refusal(&mut env, at(11, 18), at(11, 18)), Some(BridgeRefusal::NoLanding), "water beyond its ends");

    // Raised ground at its north end.
    env.tile_map.set_elevation(at(13, 18), 1, game::tile::elevation::Shape::Flat);
    assert_eq!(bridge_refusal(&mut env, at(9, 18), at(13, 18)), Some(BridgeRefusal::NoLanding));

    // One across, then another over it.
    assert_eq!(bridge_refusal(&mut env, at(9, 16), at(13, 16)), None);
    assert_eq!(bridge_refusal(&mut env, at(9, 16), at(13, 16)), Some(BridgeRefusal::Occupied));
    assert!(BridgeRefusal::CutsOffDocks.to_string().contains("Ships can't pass under a wooden bridge"));
}

// A bridge over a canal is the canal's: the canal carries its water on under it to the fields beyond,
// and clearing the bridge leaves the canal.
fn test_bridge_over_a_canal_keeps_its_water() {
    let mut env = grass_map();
    river(&mut env, 30);
    draw(&mut env, at(13, 25), at(18, 25), RoadKind::Canal);
    let wet = |env: &TestEnvironment, cell: Cell| game::farms::Irrigation::read(&env.world, &env.tile_map).is_wet(cell);
    assert!(wet(&env, at(18, 25)), "the canal's far end, from the river");

    draw(&mut env, at(15, 24), at(15, 26), RoadKind::Bridge);
    assert_eq!(terrain_at(&env, at(15, 25)), ("canal_bridge", "ew_single"), "across the canal, along y");
    assert!(game::tile::water::is_canal(&env.tile_map, at(15, 25)));
    assert!(!game::tile::water::is_open_water(&env.tile_map, at(15, 25)));
    assert!(game::farms::irrigation::canal_cells(&env.tile_map).contains(&at(15, 25)));
    assert!(wet(&env, at(15, 25)) && wet(&env, at(18, 25)), "the water goes on under it");

    assert!(matches!(clear_at(&mut env, at(15, 25), TileMapLayerKind::Terrain, false), PlaceOrClearResult::ClearedTile(_)));
    assert_eq!(terrain_at(&env, at(15, 25)).0, "canal", "the canal comes back");
    assert!(wet(&env, at(18, 25)));
}

// Clearing a piece puts its water back and the rest of the span closes over the gap; undo puts it back
// in its span; undoing the bridge leaves the river as it was.
fn test_clearing_and_undoing_a_bridge() {
    let mut env = grass_map();
    river(&mut env, 30);
    let before: Vec<_> = (10..=12).map(|x| terrain_at(&env, at(x, 20))).collect();
    draw(&mut env, at(9, 20), at(13, 20), RoadKind::Bridge);

    assert!(matches!(clear_at(&mut env, at(11, 20), TileMapLayerKind::Terrain, true), PlaceOrClearResult::ClearedTile(_)));
    assert_eq!(terrain_at(&env, at(11, 20)), before[1], "the river's water again");
    assert_eq!(terrain_at(&env, at(10, 20)), ("bridge", "ns_single"));
    assert_eq!(terrain_at(&env, at(12, 20)), ("bridge", "ns_single"));

    undo_redo::undo(&env.new_sim_context(0.0));
    assert_eq!(terrain_at(&env, at(10, 20)), ("bridge", "ns_south"));
    assert_eq!(terrain_at(&env, at(11, 20)), ("bridge", "ns_middle"));
    assert_eq!(terrain_at(&env, at(12, 20)), ("bridge", "ns_north"));

    undo_redo::undo(&env.new_sim_context(0.0));
    let after: Vec<_> = (10..=12).map(|x| terrain_at(&env, at(x, 20))).collect();
    assert_eq!(after, before);
    undo_redo::redo(&env.new_sim_context(0.0));
    assert_eq!(terrain_at(&env, at(11, 20)), ("bridge", "ns_middle"));
}

// Ships can't pass under a wooden bridge (Q13): one between the dock and the map's edge, where the ships
// come in, is refused with its reason; one beyond the dock, up the river's dead end, isn't.
fn test_bridge_that_cuts_off_the_docks_is_refused() {
    let mut env = grass_map();
    river(&mut env, 26);
    assert_eq!(bridge_refusal(&mut env, at(9, 6), at(13, 6)), None, "no dock to cut off yet");
    clear_at(&mut env, at(10, 6), TileMapLayerKind::Terrain, false);
    clear_at(&mut env, at(11, 6), TileMapLayerKind::Terrain, false);
    clear_at(&mut env, at(12, 6), TileMapLayerKind::Terrain, false);

    test_utils::spawn_building(&mut env, at(11, 15), "dock");
    assert_eq!(bridge_refusal(&mut env, at(9, 6), at(13, 6)), Some(BridgeRefusal::CutsOffDocks));
    assert!(!bridge::is_bridge(&env.tile_map, at(11, 6)), "nothing laid");
    assert_eq!(bridge_refusal(&mut env, at(9, 22), at(13, 22)), None, "beyond the dock");
}

// Walkers, caravans and raiders cross the river by a bridge: the land and roads on either bank join.
fn test_bridges_carry_walkers_over_water() {
    let mut env = grass_map();
    river(&mut env, None);
    let land = NodeKind::EmptyLand | NodeKind::Road;
    assert!(!path_exists(&mut env, land, at(5, 20), at(17, 20)), "the river between");
    draw(&mut env, at(9, 20), at(13, 20), RoadKind::Bridge);
    assert!(path_exists(&mut env, land, at(5, 20), at(17, 20)), "over the bridge");
    assert!(path_exists(&mut env, NodeKind::Road, at(10, 20), at(12, 20)), "a road walker on it");
}

// The moat (from the Defence grid) is a canal: water dug into open land, carrying the river's water,
// its shores the water's, cleared to grass.
fn test_moat_is_a_canal_from_the_defence_grid() {
    let mut env = grass_map();
    river(&mut env, 30);
    let moat = road::tile_def(RoadKind::Moat);
    assert!(moat.sector == game::tile::sets::TileSector::Defence);
    draw(&mut env, at(13, 18), at(18, 18), RoadKind::Moat);
    assert_eq!(terrain_at(&env, at(15, 18)).0, "moat");
    assert!(game::tile::water::is_moat(&env.tile_map, at(15, 18)));
    assert!(game::tile::water::is_canal(&env.tile_map, at(15, 18)));
    assert_eq!(terrain_at(&env, at(15, 18)).1, "0101", "a channel along x");
    assert!(game::farms::Irrigation::read(&env.world, &env.tile_map).is_wet(at(18, 18)), "the river's water in it");
    let node = env.tile_map.graph().node_kind(Node::new(at(15, 18))).expect("a node");
    assert!(node.is_water(), "nothing walks it");

    // A canal isn't drawn over it, nor a moat over a canal.
    draw(&mut env, at(13, 24), at(15, 24), RoadKind::Canal);
    assert!(!road::build_segment(&env.tile_map, at(15, 24), at(15, 24), RoadKind::Moat).is_valid);
    assert!(!road::build_segment(&env.tile_map, at(15, 18), at(15, 18), RoadKind::Canal).is_valid);

    assert!(matches!(clear_at(&mut env, at(18, 18), TileMapLayerKind::Terrain, false), PlaceOrClearResult::ClearedTile(_)));
    assert_eq!(terrain_at(&env, at(18, 18)).0, "grass");
}

// A ring of canal or moat round the cells from (9, 9) to (15, 15), a storage yard of rice inside.
fn ditched_store(kind: RoadKind) -> TestEnvironment {
    let mut env = grass_map();
    draw(&mut env, at(8, 8), at(16, 8), kind);
    draw(&mut env, at(16, 9), at(16, 16), kind);
    draw(&mut env, at(15, 16), at(8, 16), kind);
    draw(&mut env, at(8, 15), at(8, 9), kind);
    let yard = test_utils::spawn_building(&mut env, at(12, 12), "storage_yard");
    test_utils::find_building_mut(&mut env, yard).receive_resources(ResourceKind::Rice, 20);
    env
}

// Raiders wade a canal, slowly, to the store beyond it (decision Q21); a moat, too deep to wade, keeps
// them out, and they leave with nothing.
fn test_raiders_wade_a_canal_but_not_a_moat() {
    let mut env = ditched_store(RoadKind::Canal);
    raid_now(&mut env, RaidFrom::Cell([at(12, 2).x, at(12, 2).y]), 1, RaidKind::Raiders);
    let mut waded = false;
    test_utils::tick_until(&mut env, 400, STEP, |env| {
        for raider in raiders(env) {
            if let Some(unit) = env.world.find_unit(raider) {
                waded |= game::tile::water::is_canal(&env.tile_map, unit.cell());
            }
        }
        env.sim.defence().under_way().first().is_some_and(|raid| raid.losses.goods_taken[ResourceKind::Rice.index()] != 0)
    });
    assert!(waded, "it stood in the canal on its way");
    assert!(env.sim.defence().under_way()[0].losses.goods_taken[ResourceKind::Rice.index()] != 0, "it took the rice");
    clear_units(&mut env);

    let mut env = ditched_store(RoadKind::Moat);
    raid_now(&mut env, RaidFrom::Cell([at(12, 2).x, at(12, 2).y]), 1, RaidKind::Raiders);
    until_raid_over(&mut env, 400);
    let record = env.sim.defence().log().last().expect("the raid's record");
    assert!(record.losses.goods_taken.iter().all(|count| *count == 0), "the moat kept them out");
    clear_units(&mut env);
}

fn place_building(env: &mut TestEnvironment, cell: Cell, name: &str) -> PlaceOrClearResult {
    let def = test_utils::find_building_def(name);
    TilePlacement::place(&env.new_sim_context(0.0), cell, def, false, false, ConstructionMode::Finished)
}

// River stakes stand anywhere on open water (not on land or a canal): no ship's water any more, and
// refused where they'd cut the dock off from the sea.
fn test_river_stakes_stand_on_open_water() {
    let mut env = grass_map();
    river(&mut env, 26);
    draw(&mut env, at(13, 22), at(16, 22), RoadKind::Canal);
    assert!(place_building(&mut env, at(5, 10), "river_stakes").failed(), "not on land");
    assert!(place_building(&mut env, at(15, 22), "river_stakes").failed(), "not on a canal");
    assert!(place_building(&mut env, at(11, 18), "river_stakes").is_ok(), "mid-river");
    let node = env.tile_map.graph().node_kind(Node::new(at(11, 18))).expect("a node");
    assert!(!node.is_water(), "no ship sails over them: {node}");
    let stakes = test_utils::find_building_id(&env, BuildingKind::RiverStakes);
    assert!(test_utils::find_building(&env, stakes).is(BuildingKind::defences()));

    // A dock up the river: a line of stakes across between it and the sea is refused.
    test_utils::spawn_building(&mut env, at(11, 14), "dock");
    assert!(place_building(&mut env, at(10, 8), "river_stakes").is_ok());
    assert!(place_building(&mut env, at(11, 8), "river_stakes").is_ok());
    let result = place_building(&mut env, at(12, 8), "river_stakes");
    let PlaceOrClearResult::Failed { message, .. } = result else { panic!("the gap's stakes should be refused") };
    assert!(message.contains("cut the dock off"), "{message}");
}

fn raid_by_water(env: &mut TestEnvironment, size: u32) {
    let now = env.sim.calendar().ordinal_month();
    let raid = ScheduledRaid {
        id: "test".into(),
        kind: RaidKind::Raiders,
        from: RaidFrom::Side(MapSide::East),
        by_water: true,
        size,
        enemy: None,
        arrives: now,
        warn_from: now,
        warnings_sent: 0,
    };
    defence::raids::arrive(&env.new_sim_context(0.0), &raid, now);
    let under_way = &env.sim.defence().under_way()[0];
    assert!(under_way.by_water, "by water: the map's edge has open water on the east");
    assert!(game::tile::water::is_open_water(&env.tile_map, under_way.entry), "its entry is the river at the edge");
}

fn boats(env: &TestEnvironment) -> Vec<game::sim::defence::RaidBoat> {
    env.sim.defence().under_way().first().map(|raid| raid.boats.clone()).unwrap_or_default()
}

fn boat_task(env: &TestEnvironment, unit: UnitId) -> Option<UnitTaskRaidBoat> {
    env.world.find_unit(unit)?.current_task_as::<UnitTaskRaidBoat>(env.sim.task_manager()).cloned()
}

// A store of rice by the river, its land beside the water at x 13.
fn riverside_store(env: &mut TestEnvironment) -> BuildingKindAndId {
    let yard = test_utils::spawn_building(env, at(14, 20), "storage_yard");
    assert_eq!(test_utils::find_building_mut(env, yard).receive_resources(ResourceKind::Rice, 30), 30);
    yard
}

// A raid by water: its boats come in on the river at the map's edge, sail up to the shore nearest the
// store, put their raiders ashore one at a time; they loot it and go back aboard, and the boats sail
// away. The raid's record says it came by water.
fn test_raid_by_water_lands_raids_and_leaves() {
    let mut env = grass_map();
    river(&mut env, 30);
    riverside_store(&mut env);
    raid_by_water(&mut env, 5);
    steps(&mut env, 6);
    let launched = boats(&env);
    assert_eq!(launched.len(), 2, "four aboard the first, one the second");
    assert_eq!(launched.iter().map(|boat| boat.aboard).sum::<u32>(), 5);
    let first = launched[0].unit;
    assert!(test_utils::find_unit(&env, first).is(UnitConfigKey::RaiderBoat));

    // It lands by the store.
    test_utils::tick_until(&mut env, 400, STEP, |env| boat_task(env, first).is_some_and(|task| task.is_landed()));
    let task = boat_task(&env, first).unwrap();
    let shore = task.shore.expect("its shore");
    // Its raiders ashore beside it leave it be (it's no walker of the city's).
    test_utils::tick_until(&mut env, 40, STEP, |env| boats(env).first().is_some_and(|boat| boat.aboard == 0));
    assert!(test_utils::unit_exists(&env, first), "the boat waits for them");
    assert_eq!(test_utils::find_unit(&env, first).health(), DEFAULT_MAX_HEALTH);
    assert!(shore.x == at(13, 0).x || shore.x == at(9, 0).x, "on a bank: {shore}");
    assert!((shore.y - at(0, 20).y).abs() <= 2, "beside the store: {shore}");

    test_utils::tick_until(&mut env, 400, STEP, |env| {
        env.sim.defence().under_way().first().is_some_and(|raid| raid.losses.goods_taken[ResourceKind::Rice.index()] != 0)
    });
    until_raid_over(&mut env, 2000);
    let record = env.sim.defence().log().last().expect("the raid's record");
    assert!(record.by_water);
    assert_eq!(record.size, 5);
    assert!(record.losses.goods_taken[ResourceKind::Rice.index()] != 0);
    assert!(test_utils::find_unit_by_config(&env, UnitConfigKey::RaiderBoat).is_none(), "the boats sailed away");
    clear_units(&mut env);
}

// A boat that takes the gap in a line of stakes is holed passing beside them; one holed through sinks
// with its raiders, who drowned.
fn test_stakes_hole_and_sink_a_boat() {
    let mut env = grass_map();
    river(&mut env, 30);
    riverside_store(&mut env);
    for x in [10, 12] {
        assert!(place_building(&mut env, at(x, 12), "river_stakes").is_ok());
    }
    raid_by_water(&mut env, 4);
    test_utils::tick_until(&mut env, 40, STEP, |env| !boats(env).is_empty());
    let boat = boats(&env)[0].unit;
    test_utils::tick_until(&mut env, 400, STEP, |env| {
        env.world.find_unit(boat).is_none_or(|unit| unit.cell().y > at(0, 13).y)
    });
    let health = env.world.find_unit(boat).map(|unit| unit.health()).expect("it came through the gap");
    assert!(health < DEFAULT_MAX_HEALTH, "holed beside the stakes: {health}");
    clear_units(&mut env);

    // One already holed sinks in the gap with its four raiders.
    let mut env = grass_map();
    river(&mut env, 30);
    riverside_store(&mut env);
    for x in [10, 12] {
        assert!(place_building(&mut env, at(x, 12), "river_stakes").is_ok());
    }
    raid_by_water(&mut env, 4);
    test_utils::tick_until(&mut env, 40, STEP, |env| !boats(env).is_empty());
    let boat = boats(&env)[0].unit;
    env.world.find_unit_mut(boat).unwrap().set_health(10);
    until_raid_over(&mut env, 400);
    let record = env.sim.defence().log().last().expect("the raid's record");
    assert_eq!(record.boats_sunk, 1);
    assert_eq!(record.fallen, 4, "its raiders drowned");
    assert!(record.repelled(), "nothing taken");
    let notices = env.sim.defence_mut().take_notices();
    assert!(notices.iter().any(|notice| matches!(notice, DefenceNotice::BoatSunk { drowned: 4, .. })));
    clear_units(&mut env);
}

// With the river staked right across, the boats land their raiders short of the stakes, and they
// walk the rest of the way.
fn test_a_line_of_stakes_lands_them_short() {
    let mut env = grass_map();
    river(&mut env, 30);
    riverside_store(&mut env);
    for x in 10..=12 {
        assert!(place_building(&mut env, at(x, 12), "river_stakes").is_ok());
    }
    raid_by_water(&mut env, 4);
    test_utils::tick_until(&mut env, 40, STEP, |env| !boats(env).is_empty());
    let boat = boats(&env)[0].unit;
    test_utils::tick_until(&mut env, 400, STEP, |env| boat_task(env, boat).is_some_and(|task| task.is_landed()));
    let task = boat_task(&env, boat).unwrap();
    assert!(task.landing.unwrap().y < at(0, 12).y, "short of the stakes: {:?}", task.landing);
    assert_eq!(test_utils::find_unit(&env, boat).health(), DEFAULT_MAX_HEALTH, "never beside them");
    test_utils::tick_until(&mut env, 600, STEP, |env| {
        env.sim.defence().under_way().first().is_some_and(|raid| raid.losses.goods_taken[ResourceKind::Rice.index()] != 0)
    });
    assert!(env.sim.defence().under_way()[0].losses.goods_taken[ResourceKind::Rice.index()] != 0, "they walked to it");
    clear_units(&mut env);
}
