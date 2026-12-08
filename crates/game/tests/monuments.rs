use std::collections::BTreeMap;

use common::{Size, coords::Cell};
use game::{
    building::{BuildingKind, BuildingKindAndId, config::BuildingConfigs, construction::ConstructionMode},
    campaign::config::{CampaignConfigs, MissionGoal, MissionMonumentDef, MonumentSiteDef},
    cheats,
    faith::FaithConfigs,
    inspect::{self, InspectReport, InspectTarget, Section, ValueRow},
    menu::{PlaceOrClearResult, TilePlacement},
    monuments::{
        self,
        MonumentConfigs,
        RealmMonumentsDef,
        config::{MonumentBonusesDef, MonumentDef, MonumentFavourDef, MonumentStageDef, SpecialtyDef},
    },
    realm::Realm,
    sim::{
        CityMonuments,
        monuments::{MonumentNotice, MonumentNoticeKind, MonumentState},
        ratings::RatingKind,
        resources::ResourceKind,
    },
    tile::{TileKind, TileMapLayerKind},
    undo_redo,
    unit::{config::UnitConfigKey, task::UnitTaskDeliverToBuilding},
    world::stats::WorldStats,
};

mod test_utils;
use test_utils::TestEnvironment;

// ----------------------------------------------
// Integration tests for monuments and guilds
// (docs/plans/monuments.md).
// ----------------------------------------------

fn main() {
    test_utils::run_tests("Monuments", &[
        // Phase 0: data, state and saves.
        test_utils::test_fn!(test_every_realm_loads_without_errors),
        test_utils::test_fn!(test_validation_finds_errors),
        test_utils::test_fn!(test_campaign_problems_are_found),
        test_utils::test_fn!(test_the_shipped_monument_mission),
        test_utils::test_fn!(test_stone_is_a_raw_material),
        test_utils::test_fn!(test_placing_and_stages),
        test_utils::test_fn!(test_the_goal_counts_stages_finished),
        test_utils::test_fn!(test_the_state_saves_and_loads),
        // Phase 1: the monument on the map.
        test_utils::test_fn!(test_the_tile_is_a_monument_building),
        test_utils::test_fn!(test_placed_once_on_its_site),
        test_utils::test_fn!(test_the_tile_shows_the_stages_finished),
        test_utils::test_fn!(test_cleared_or_undone_it_is_forgotten),
        // Phase 2: deliveries.
        test_utils::test_fn!(test_stores_deliver_the_stages_materials),
        test_utils::test_fn!(test_a_load_comes_back_when_the_monument_goes),
        test_utils::test_fn!(test_a_quarry_stands_near_rocks),
        test_utils::test_fn!(test_a_quarrys_stone_reaches_the_site),
        // Phase 3: guilds and specialists.
        test_utils::test_fn!(test_the_guilds_and_their_specialists),
        test_utils::test_fn!(test_both_guilds_build_a_stage),
        test_utils::test_fn!(test_a_stage_waits_for_its_materials),
        test_utils::test_fn!(test_a_specialist_killed_in_a_raid),
        test_utils::test_fn!(test_instant_construction_skips_the_work),
        // Phase 4: finishing, ratings, goals and the UI.
        test_utils::test_fn!(test_finishing_tells_and_gives_favour),
        test_utils::test_fn!(test_the_monuments_driver),
        test_utils::test_fn!(test_a_month_without_progress_is_told_once),
        test_utils::test_fn!(test_what_holds_it_up),
        test_utils::test_fn!(test_the_stele_and_the_world_map),
        // Phase 5: the Imperial Citadel.
        test_utils::test_fn!(test_the_imperial_citadel),
        test_utils::test_fn!(test_the_citadel_is_placed_and_built),
        // The instant_monuments cheat.
        test_utils::test_fn!(test_the_instant_monuments_cheat),
    ]);
}

fn campaigns() -> &'static CampaignConfigs {
    if !CampaignConfigs::is_initialized() {
        CampaignConfigs::load();
    }
    CampaignConfigs::get()
}

fn temple() -> &'static MonumentDef {
    MonumentConfigs::get().monument("temple_of_learning").expect("the Temple of Learning")
}

// ----------------------------------------------
// Data
// ----------------------------------------------

// Every realm's file loads and checks out, its keys in the strings; Đại Long's has Campaign I's
// monuments and their specialties.
fn test_every_realm_loads_without_errors() {
    let configs = MonumentConfigs::get();
    assert_eq!(configs.validate(Some(campaigns()), Some(FaithConfigs::get())), Vec::<String>::new());
    assert_eq!(configs.missing_text_keys(), Vec::<String>::new());

    let dailong = configs.for_realm(Realm::DaiLong).unwrap();
    let specialties: Vec<&str> = dailong.specialties.iter().map(|specialty| specialty.id.as_str()).collect();
    assert_eq!(specialties, ["carpenters", "masons"]);
    assert_eq!(temple().stages.len(), 4);
    assert_eq!(temple().fee(), 400, "its tile's gold cost");
    assert_eq!(configs.realm_of("temple_of_learning"), Some(Realm::DaiLong));
    assert_eq!(monuments::stage_count("temple_of_learning"), 4);
    assert_eq!(monuments::stage_count("no_such_monument"), 0);

    // Names in the strings.
    assert_eq!(monuments::monument_name("temple_of_learning"), "Temple of Learning");
    assert_eq!(monuments::stage_name("temple_of_learning", "stele_garden"), "The stele garden");
    assert_eq!(monuments::specialty_name(Realm::DaiLong, "masons"), "Masons");

    // Every stage's materials are goods it can be built from; stone is among them.
    let stone = temple().stages.iter().any(|stage| stage.materials().iter().any(|(kind, _)| *kind == ResourceKind::Stone));
    assert!(stone, "the Temple of Learning is built of stone too");
}

fn stage(id: &str, materials: &[(&str, u32)], work: &[(&str, u32)]) -> MonumentStageDef {
    MonumentStageDef {
        id: id.to_string(),
        materials: materials.iter().map(|(name, count)| (name.to_string(), *count)).collect(),
        work: work.iter().map(|(name, days)| (name.to_string(), *days)).collect(),
    }
}

// A monument on the Temple of Learning's tile, which has a variation for each of four stages.
fn minimal_def() -> RealmMonumentsDef {
    RealmMonumentsDef {
        specialties: vec![specialty("masons", "masons_guild", "mason")],
        monuments: vec![MonumentDef {
            id: "pagoda".to_string(),
            tile: "temple_of_learning".to_string(),
            stages: ["base", "walls", "roof", "spire"]
                .iter()
                .map(|id| stage(id, &[("Stone", 10)], &[("masons", 20)]))
                .collect(),
            bonuses: MonumentBonusesDef { culture: 5.0, ..Default::default() },
        }],
    }
}

fn specialty(id: &str, guild: &str, unit: &str) -> SpecialtyDef {
    SpecialtyDef { id: id.to_string(), guild: guild.to_string(), unit: unit.to_string() }
}

fn test_validation_finds_errors() {
    assert_eq!(minimal_def().validate(None), Vec::<String>::new());

    let mut bad = minimal_def();
    bad.specialties.push(specialty("masons", "masons_guild", "mason"));
    bad.specialties.push(specialty("Bad-Id", "temple", "no_one"));
    let monument = &mut bad.monuments[0];
    monument.stages.push(stage("base", &[], &[])); // Twice, and needs nothing.
    monument.stages.push(stage("top", &[("Wood", 1), ("Bricks", 1), ("RoofTiles", 1), ("Metal", 1), ("Gold", 1)], &[
        ("sculptors", 5),
        ("masons", 0),
    ]));
    monument.bonuses.per_stage.culture = -1.0;
    monument.bonuses.favour = Some(MonumentFavourDef { patron: "no_one".to_string(), amount: 0.0 });
    bad.monuments.push(MonumentDef { id: "empty".to_string(), ..Default::default() });
    bad.monuments.push(MonumentDef { tile: "farmstead".to_string(), ..minimal_def().monuments[0].clone() });
    bad.monuments.last_mut().unwrap().id = "farm_temple".to_string();

    let faith = FaithConfigs::get().for_realm(Realm::DaiLong);
    let errors = bad.validate(faith);
    for expected in [
        "specialty 'masons' is given twice.",
        "specialty id 'Bad-Id' must be [a-z0-9_] and not empty.",
        "specialty 'masons': guild 'masons_guild' sends another specialty too.",
        "specialty 'Bad-Id': its guild 'temple' isn't a Guild building's tile.",
        "specialty 'Bad-Id': no unit 'no_one'.",
        "monument 'pagoda': stage 'base' is given twice.",
        "monument 'pagoda', stage 'base' needs neither materials nor work.",
        "monument 'pagoda', stage 'top' needs 5 goods: at most 4.",
        "monument 'pagoda', stage 'top': 'Gold' isn't a good it can be built from.",
        "monument 'pagoda', stage 'top': no specialty 'sculptors'.",
        "monument 'pagoda', stage 'top': 0 days of masons' work; leave it out instead.",
        "monument 'pagoda': its tile's variations are [stage_0, stage_1, stage_2, stage_3, stage_4], not \
         [stage_0, stage_1, stage_2, stage_3, stage_4, stage_5, stage_6], a variation per stage.",
        "monument 'empty': no tile ''.",
        "monument 'farm_temple': its tile 'farmstead' isn't a Monument building's.",
        "monument 'farm_temple': its tile's variations are [], not [stage_0, stage_1, stage_2, stage_3, stage_4], \
         a variation per stage.",
        "monument 'pagoda': its bonuses must be 0 or more.",
        "monument 'pagoda': its favour must be more than 0.",
        "monument 'pagoda': its favour goes to no patron 'no_one'.",
        "monument 'empty' has no stages.",
    ] {
        assert!(errors.iter().any(|error| error == expected), "missing \"{expected}\" in {errors:#?}");
    }
    assert_eq!(errors.len(), 19, "{errors:#?}");

    // An id in two realms' files.
    let mut configs = MonumentConfigs::default();
    configs.realms.insert(Realm::DaiLong, minimal_def());
    configs.realms.insert(Realm::Kambara, minimal_def());
    assert_eq!(configs.validate(None, None), ["monument 'pagoda' is in both dailong's and kambara's files."]);
}

// A mission's monuments block and its monument goals are checked against the realm's file.
fn test_campaign_problems_are_found() {
    let json = r#"{"campaigns": [{
        "id": "test", "name": "Test", "realm": "dailong",
        "missions": [{
            "name": "One", "map": { "Map": { "map": "debug/farm_granary" } },
            "monuments": [
                { "id": "temple_of_learning", "site": { "from": [10, 10], "to": [5, 20] } },
                { "id": "temple_of_learning" },
                { "id": "baray" }
            ],
            "requirements": { "goals": [
                { "MonumentComplete": { "id": "temple_of_learning", "stage": 5 } },
                { "MonumentComplete": { "id": "imperial_citadel" } }
            ] }
        }]
    }]}"#;
    let campaigns: CampaignConfigs = serde_json::from_str(json).unwrap();
    let errors = MonumentConfigs::get().campaign_problems(&campaigns);
    assert_eq!(errors, [
        "campaign 'test', mission 1: monument 'temple_of_learning''s site [10, 10] to [5, 20] isn't a rectangle on the map.",
        "campaign 'test', mission 1: offers monument 'temple_of_learning' twice.",
        "campaign 'test', mission 1: dailong has no monument 'baray'.",
        "campaign 'test', mission 1: a goal of monument 'temple_of_learning''s stage 5: it has stages 1 to 4.",
        "campaign 'test', mission 1: a goal names monument 'imperial_citadel', which the mission doesn't offer.",
    ]);

    // A goal's stage 0 is the goal's own problem.
    let goal = MissionGoal::MonumentComplete { id: "temple_of_learning".to_string(), stage: Some(0) };
    assert!(goal.problem().is_some());
}

// The hidden test campaign's monument mission: the Temple of Learning on its site, and the goal of
// finishing it.
fn test_the_shipped_monument_mission() {
    let configs = campaigns();
    let index = configs.find_by_id("test_monument").expect("the test_monument campaign");
    let campaign = configs.campaign(index).unwrap();
    assert!(campaign.hidden);
    let mission = &campaign.missions[0];
    let offered: Vec<&str> = mission.monuments.iter().map(|offer| offer.id.as_str()).collect();
    assert_eq!(offered, ["temple_of_learning", "imperial_citadel"]);
    assert!(mission.monuments[1].site.is_none(), "the Imperial Citadel on any open ground");
    let site = mission.monuments[0].site.expect("its site");
    assert!(site.is_valid());
    assert_eq!(site, MonumentSiteDef { from: [34, 24], to: [41, 31] }, "open ground beside the sample map's town");
    assert!(site.contains(Cell::new(36, 26)) && !site.contains(Cell::new(33, 26)));
    assert_eq!(mission.requirements.goals, [MissionGoal::MonumentComplete {
        id: "temple_of_learning".to_string(),
        stage: None
    }]);
    assert_eq!(MonumentConfigs::get().campaign_problems(configs), Vec::<String>::new());
}

// Stone is a raw material the storage yards take.
fn test_stone_is_a_raw_material() {
    assert_eq!(ResourceKind::from_name("Stone"), Some(ResourceKind::Stone));
    assert!(ResourceKind::raw_materials().contains(ResourceKind::Stone));
    assert_eq!(ResourceKind::Stone.display_name(), "Stone");
    let yard = BuildingConfigs::get().find_storage_config(BuildingKind::StorageYard);
    assert!(yard.resources_accepted.combined().iter().any(|kind| kind == ResourceKind::Stone));
}

// ----------------------------------------------
// State
// ----------------------------------------------

fn offer(id: &str) -> MissionMonumentDef {
    MissionMonumentDef { id: id.to_string(), site: Some(MonumentSiteDef { from: [10, 10], to: [30, 30] }) }
}

// A monument offered can be placed once; its stages are finished in order.
fn test_placing_and_stages() {
    let mut state = CityMonuments::new();
    assert!(!state.can_place("temple_of_learning"), "nothing's offered in a new game");

    state.start(&[offer("temple_of_learning")]);
    assert!(state.can_place("temple_of_learning"));
    assert!(!state.can_place("imperial_citadel"), "not offered");
    assert_eq!(state.site("temple_of_learning"), Some(MonumentSiteDef { from: [10, 10], to: [30, 30] }));

    let monument = state.place(temple(), Cell::new(12, 14), 7);
    assert_eq!((monument.cell, monument.placed, monument.stages.len()), (Cell::new(12, 14), 7, 4));
    assert_eq!(monument.stage_under_way(), Some(0));
    assert!(!monument.is_finished());
    assert!(!state.can_place("temple_of_learning"), "placed once a game");
    assert_eq!(state.at(Cell::new(12, 14)).map(|monument| monument.id.as_str()), Some("temple_of_learning"));

    // A stage's materials and work against its def.
    let gate = &temple().stages[0];
    let monument = state.get_mut("temple_of_learning").unwrap();
    assert!(!monument.stages[0].has_materials(gate));
    for (kind, count) in gate.materials() {
        monument.stages[0].delivered[kind.index()] = count;
    }
    assert!(monument.stages[0].has_materials(gate));
    assert!(!monument.stages[0].has_work(gate));
    for (specialty, days) in &gate.work {
        monument.stages[0].work.insert(specialty.clone(), *days as f32);
    }
    assert!(monument.stages[0].has_work(gate));

    // Stages finished in order: the first ones with a month.
    monument.set_stages_finished(2, 9);
    assert_eq!((monument.stages_finished(), monument.stage_under_way()), (2, Some(2)));
    monument.stages[3].finished = Some(10); // A later stage alone doesn't count.
    assert_eq!(monument.stages_finished(), 2);
    monument.stages[3].finished = None;
    monument.set_stages_finished(4, 11);
    assert!(monument.is_finished());
    assert_eq!(monument.stages[0].finished, Some(9), "a stage finished before keeps its month");
    assert_eq!(monument.finished_month(), Some(11));
    monument.set_stages_finished(1, 12);
    assert_eq!((monument.stages_finished(), monument.finished_month()), (1, None));

    // Gone from the map, it can be placed again.
    assert!(state.remove("temple_of_learning").is_some());
    assert!(state.can_place("temple_of_learning"));

    // A new game's offer replaces the old; monuments on its map keep their progress.
    state.place(temple(), Cell::new(12, 14), 13).set_stages_finished(1, 13);
    state.start(&[]);
    assert!(state.offered().is_empty());
    assert_eq!(state.stages_finished("temple_of_learning"), 1);
}

// MonumentComplete reads the world stats: every stage, or the stage it names.
fn test_the_goal_counts_stages_finished() {
    let every = MissionGoal::MonumentComplete { id: "temple_of_learning".to_string(), stage: None };
    let two = MissionGoal::MonumentComplete { id: "temple_of_learning".to_string(), stage: Some(2) };
    assert_eq!((every.target(), two.target()), (4, 2));

    let mut state = CityMonuments::new();
    state.start(&[offer("temple_of_learning")]);
    let tally = |state: &CityMonuments| {
        let mut stats = WorldStats::default();
        state.tally(&mut stats);
        stats
    };
    let stats = tally(&state);
    assert_eq!(every.achieved(&stats), 0, "not placed");
    assert!(!every.is_met(&stats) && !two.is_met(&stats));

    state.place(temple(), Cell::new(12, 14), 0).set_stages_finished(2, 3);
    let stats = tally(&state);
    assert_eq!(stats.monuments.stages_finished("temple_of_learning"), 2);
    assert!(two.is_met(&stats));
    assert!(!every.is_met(&stats));

    state.get_mut("temple_of_learning").unwrap().set_stages_finished(4, 5);
    assert!(every.is_met(&tally(&state)));
}

// ----------------------------------------------
// Saves
// ----------------------------------------------

// The state goes through a save as it was, its goods by name; a load fits each monument's stages
// to its def.
fn test_the_state_saves_and_loads() {
    let mut state = CityMonuments::new();
    state.start(&[offer("temple_of_learning"), MissionMonumentDef { id: "imperial_citadel".to_string(), site: None }]);
    let monument = state.place(temple(), Cell::new(12, 14), 7);
    monument.stages[0].delivered[ResourceKind::Stone.index()] = 12;
    monument.stages[0].delivered[ResourceKind::Wood.index()] = 40;
    monument.stages[0].work.insert("masons".to_string(), 12.5);
    monument.set_stages_finished(1, 8);

    let json = serde_json::to_string(&state).unwrap();
    assert!(json.contains(r#""delivered":{"Wood":40,"Stone":12}"#), "{json}");
    let mut loaded: CityMonuments = serde_json::from_str(&json).unwrap();
    assert_eq!(serde_json::to_string(&loaded).unwrap(), json);
    assert_eq!(loaded.get("temple_of_learning"), state.get("temple_of_learning"));
    assert_eq!(loaded.offered().len(), 2);

    // A save whose monument had fewer stages than its def has now gets the new ones, empty.
    loaded.get_mut("temple_of_learning").unwrap().stages.truncate(2);
    loaded.sync_on_load(MonumentConfigs::get());
    let synced = loaded.get("temple_of_learning").unwrap();
    assert_eq!(synced.stages.len(), 4);
    assert_eq!(synced.stages[0], state.get("temple_of_learning").unwrap().stages[0]);
    assert_eq!(synced.stages[3].work, BTreeMap::new());
}

// ----------------------------------------------
// Phase 1: the monument on the map
// ----------------------------------------------

// The temple's tile: an 8x8 Monument building with a variation per stage, found from its tile.
fn test_the_tile_is_a_monument_building() {
    let tile_def = test_utils::find_building_def("temple_of_learning");
    assert_eq!(tile_def.size_in_cells(), Size::new(8, 8));
    let names: Vec<&str> = tile_def.variations.iter().map(|variation| variation.name.as_str()).collect();
    assert_eq!(names, ["stage_0", "stage_1", "stage_2", "stage_3", "stage_4"]);
    let config = BuildingConfigs::get().find_service_config_for_tile(tile_def).expect("its service config");
    assert!(config.kind == BuildingKind::Monument && config.max_workers == 0);
    assert_eq!(monuments::monument_for_tile(tile_def).map(|def| def.id.as_str()), Some("temple_of_learning"));
    assert!(monuments::monument_for_tile(test_utils::find_building_def("temple")).is_none());
}

fn temple_env() -> TestEnvironment {
    let mut env = TestEnvironment::with_terrain(Size::new(40, 40), test_utils::find_terrain_def("grass"));
    env.sim.monuments_mut().start(&[offer("temple_of_learning")]); // Its site: [10, 10] to [30, 30].
    env
}

fn place_temple(env: &mut TestEnvironment, cell: Cell, undo_redo: bool) -> PlaceOrClearResult {
    let tile_def = test_utils::find_building_def("temple_of_learning");
    TilePlacement::place(&env.new_sim_context(0.0), cell, tile_def, true, undo_redo, ConstructionMode::Site)
}

fn failure(result: PlaceOrClearResult) -> String {
    match result {
        PlaceOrClearResult::Failed { message, .. } => message,
        _ => panic!("placed where it should have been refused"),
    }
}

fn variation_at(env: &TestEnvironment, cell: Cell) -> &'static str {
    let tile = env.tile_map.try_tile_from_layer(cell, TileMapLayerKind::Objects).expect("the monument");
    tile.tile_def().variations[tile.variation_index()].name.as_str()
}

// A monument goes only where the game offers it, inside its site, once; placed, it's recorded and
// finished at once (not a construction site), showing its ground laid out.
fn test_placed_once_on_its_site() {
    let mut env = TestEnvironment::with_terrain(Size::new(40, 40), test_utils::find_terrain_def("grass"));
    assert_eq!(failure(place_temple(&mut env, Cell::new(12, 12), false)), "Temple of Learning isn't offered in this game.");

    let mut env = temple_env();
    assert_eq!(
        failure(place_temple(&mut env, Cell::new(26, 12), false)),
        "Temple of Learning must stand on its site, from [10, 10] to [30, 30].",
        "its footprint runs past the site"
    );
    assert!(place_temple(&mut env, Cell::new(12, 14), false).is_ok());
    let monument = env.sim.monuments().get("temple_of_learning").expect("recorded").clone();
    assert_eq!((monument.cell, monument.stages_finished()), (Cell::new(12, 14), 0));
    assert_eq!(variation_at(&env, Cell::new(12, 14)), "stage_0");
    let building = test_utils::find_building_id(&env, BuildingKind::Monument);
    assert!(!test_utils::find_building(&env, building).is_under_construction(), "built in stages, not a site");
    assert_eq!(
        failure(place_temple(&mut env, Cell::new(20, 22), false)),
        "Temple of Learning stands already: a monument is built once."
    );
}

// Its tile's variation follows the stages finished.
fn test_the_tile_shows_the_stages_finished() {
    let mut env = temple_env();
    assert!(place_temple(&mut env, Cell::new(12, 14), false).is_ok());
    for finished in [1, 3, 4, 0] {
        env.sim.monuments_mut().get_mut("temple_of_learning").unwrap().set_stages_finished(finished, 2);
        monuments::show_stages(&env.new_sim_context(0.0));
        assert_eq!(variation_at(&env, Cell::new(12, 14)), format!("stage_{finished}"));
    }
}

// Cleared (demolished) or its placement undone, it's forgotten, and can be placed again; redone,
// it's placed afresh.
fn test_cleared_or_undone_it_is_forgotten() {
    let mut env = temple_env();
    assert!(place_temple(&mut env, Cell::new(12, 14), true).is_ok());
    env.sim.monuments_mut().get_mut("temple_of_learning").unwrap().set_stages_finished(2, 3);
    undo_redo::undo(&env.new_sim_context(0.0));
    assert!(env.sim.monuments().get("temple_of_learning").is_none());
    assert!(env.tile_map.try_tile_from_layer(Cell::new(12, 14), TileMapLayerKind::Objects).is_none());
    undo_redo::redo(&env.new_sim_context(0.0));
    assert_eq!(env.sim.monuments().stages_finished("temple_of_learning"), 0, "placed afresh");
    assert_eq!(variation_at(&env, Cell::new(12, 14)), "stage_0");

    // Cleared from any of its cells.
    {
        let context = env.new_sim_context(0.0);
        let tile = context.find_tile(Cell::new(15, 17), TileKind::Building | TileKind::Blocker).expect("a cell of it");
        let base = context.find_tile(tile.base_cell(), TileKind::Building).unwrap();
        assert!(TilePlacement::clear(&context, base, false, false).is_ok());
    }
    assert!(env.sim.monuments().get("temple_of_learning").is_none());
    assert!(env.sim.monuments().can_place("temple_of_learning"));
}

// ----------------------------------------------
// Phase 2: deliveries
// ----------------------------------------------

const ROAD_Y: i32 = 13; // A road along the temple's north side, its yards beside it.
const TICK: f32 = 0.1;

// The temple at [12, 14] on its site, a road along y = 13 from x = 1 to 30, and a storage yard at
// each end of it, south of the road; the harness staffs the stores.
fn temple_city() -> (TestEnvironment, BuildingKindAndId, BuildingKindAndId) {
    // Its stages wait for their work: the harness's instant_construction would finish each once
    // its materials are on site (test_instant_construction_skips_the_work turns it back on).
    cheats::get_mut().instant_construction = false;
    let mut env = temple_env();
    let road: Vec<Cell> = (1..=30).map(|x| Cell::new(x, ROAD_Y)).collect();
    test_utils::place_road(&mut env, &road);
    assert!(place_temple(&mut env, Cell::new(12, 14), false).is_ok());
    let west = test_utils::spawn_building(&mut env, Cell::new(2, ROAD_Y + 1), "storage_yard");
    let east = test_utils::spawn_building(&mut env, Cell::new(24, ROAD_Y + 1), "storage_yard");
    (env, west, east)
}

fn stock(env: &mut TestEnvironment, store: BuildingKindAndId, kind: ResourceKind, count: u32) {
    let received = test_utils::find_building_mut(env, store).receive_resources(kind, count);
    assert_eq!(received, count, "the store takes {count} {kind}");
}

fn held(env: &TestEnvironment, store: BuildingKindAndId, kind: ResourceKind) -> u32 {
    test_utils::find_building(env, store).available_resources(kind)
}

fn delivered(env: &TestEnvironment, stage: usize, kind: ResourceKind) -> u32 {
    env.sim.monuments().get("temple_of_learning").unwrap().stages[stage].delivered(kind)
}

// Sets a stage's materials delivered but `short` of each (by good name).
fn deliver_all_but(env: &mut TestEnvironment, stage: usize, short: &[(ResourceKind, u32)]) {
    let def = temple().stages[stage].clone();
    let monument = env.sim.monuments_mut().get_mut("temple_of_learning").unwrap();
    for (kind, count) in def.materials() {
        let less = short.iter().find(|(short_kind, _)| *short_kind == kind).map_or(0, |(_, less)| *less);
        monument.stages[stage].delivered[kind.index()] = count - less;
    }
}

fn no_runners(env: &TestEnvironment) -> bool {
    test_utils::find_unit_by_config(env, UnitConfigKey::Runner).is_none()
}

// The stores' runners carry what the gate (the stage under way) and the courtyards (the next) still
// need, from whichever store holds it, a load a trip, and no more: what's left stays in store.
fn test_stores_deliver_the_stages_materials() {
    let (mut env, west, east) = temple_city();
    // Still to come: the gate's 16 wood, 8 bricks and 8 roof tiles, the courtyards' 16 stone and
    // 8 bricks; the hall's (the stage after) none yet.
    deliver_all_but(&mut env, 0, &[(ResourceKind::Wood, 16), (ResourceKind::Bricks, 8), (ResourceKind::RoofTiles, 8)]);
    deliver_all_but(&mut env, 1, &[(ResourceKind::Stone, 16), (ResourceKind::Bricks, 8)]);
    stock(&mut env, west, ResourceKind::Wood, 24); // 8 more than the gate needs.
    stock(&mut env, west, ResourceKind::Stone, 16);
    stock(&mut env, east, ResourceKind::Bricks, 16);
    stock(&mut env, east, ResourceKind::RoofTiles, 8);
    stock(&mut env, east, ResourceKind::Stone, 8); // The hall's stone, not wanted yet.

    test_utils::tick_until(&mut env, 6000, TICK, |env| {
        let monument = env.sim.monuments().get("temple_of_learning").unwrap();
        monument.stages[0].has_materials(&temple().stages[0]) && monument.stages[1].has_materials(&temple().stages[1])
    });
    test_utils::tick_until(&mut env, 2000, TICK, no_runners);

    assert_eq!(delivered(&env, 0, ResourceKind::Wood), 40);
    assert_eq!(delivered(&env, 0, ResourceKind::Bricks), 30);
    assert_eq!(delivered(&env, 1, ResourceKind::Bricks), 40, "the next stage's bricks delivered early");
    assert_eq!(delivered(&env, 1, ResourceKind::Stone), 40);
    assert_eq!(delivered(&env, 2, ResourceKind::Stone), 0, "nothing for the stage after");
    assert_eq!(held(&env, west, ResourceKind::Wood), 8, "the wood the stages don't need stays");
    assert_eq!(held(&env, east, ResourceKind::Stone), 8);
    assert_eq!(held(&env, east, ResourceKind::Bricks) + held(&env, west, ResourceKind::Bricks), 0);

    // Nothing more to carry: no one goes out.
    test_utils::tick_n(&mut env, 300, TICK);
    assert!(no_runners(&env));
}

// A runner on its way when the temple is demolished brings its load back to its store.
fn test_a_load_comes_back_when_the_monument_goes() {
    let (mut env, west, _east) = temple_city();
    stock(&mut env, west, ResourceKind::Wood, 8);
    test_utils::tick_until(&mut env, 2000, TICK, |env| {
        let manager = env.sim.task_manager();
        let mut out = false;
        env.world.for_each_unit(|unit| {
            out |= unit.current_task_as::<UnitTaskDeliverToBuilding>(manager).is_some();
            true
        });
        out
    });
    assert_eq!(held(&env, west, ResourceKind::Wood), 0, "handed to its runner");

    {
        let context = env.new_sim_context(0.0);
        let base = context.find_tile(Cell::new(12, 14), TileKind::Building).unwrap();
        assert!(TilePlacement::clear(&context, base, false, false).is_ok());
    }
    test_utils::tick_until(&mut env, 3000, TICK, no_runners);
    assert_eq!(held(&env, west, ResourceKind::Wood), 8, "brought back");
}

fn rubble_def() -> &'static game::tile::sets::TileDef {
    use game::tile::sets::TileSets;
    TileSets::get().find_tile_def_by_name(TileMapLayerKind::Objects, "rocks", "rubble").expect("the rubble tile")
}

fn place_quarry(env: &mut TestEnvironment, cell: Cell) -> PlaceOrClearResult {
    let tile_def = test_utils::find_building_def("quarry");
    TilePlacement::place(&env.new_sim_context(0.0), cell, tile_def, false, false, ConstructionMode::Finished)
}

// A quarry goes only within two cells of rocks or rubble (decision Q9).
fn test_a_quarry_stands_near_rocks() {
    let mut env = TestEnvironment::with_terrain(Size::new(32, 32), test_utils::find_terrain_def("grass"));
    let message = failure(place_quarry(&mut env, Cell::new(5, 5)));
    assert!(message.ends_with("'quarry' must be placed within 2 cells of rocks."), "{message}");
    test_utils::place_tile_as_player(&mut env, Cell::new(9, 5), rubble_def()); // Three cells from its footprint.
    assert!(place_quarry(&mut env, Cell::new(5, 5)).failed());
    test_utils::place_tile_as_player(&mut env, Cell::new(8, 6), rubble_def()); // Two from it.
    assert!(place_quarry(&mut env, Cell::new(5, 5)).is_ok());
}

// A staffed quarry's stone goes to a storage yard, whose runner then carries it to the temple.
fn test_a_quarrys_stone_reaches_the_site() {
    let (mut env, west, _east) = temple_city();
    // The courtyards' stone is all that's still to come; the gate's materials are on site.
    deliver_all_but(&mut env, 0, &[]);
    deliver_all_but(&mut env, 1, &[(ResourceKind::Stone, 2)]);
    for x in 6..=8 {
        test_utils::place_tile_as_player(&mut env, Cell::new(x, ROAD_Y - 3), rubble_def());
    }
    assert!(place_quarry(&mut env, Cell::new(6, ROAD_Y - 2)).is_ok());
    test_utils::tick_until(&mut env, 8000, TICK, |env| delivered(env, 1, ResourceKind::Stone) == 40);
    // The quarry goes on cutting stone for the stores; its runners finish their errands.
    let quarry = test_utils::find_building_id(&env, BuildingKind::Mine);
    game::labour::set_paused(&env.new_sim_context(0.0), quarry, true);
    test_utils::tick_until(&mut env, 3000, TICK, no_runners);
    let _ = west;
}

// ----------------------------------------------
// Phase 3: guilds and specialists
// ----------------------------------------------

// The guilds are Guild buildings with a config each, in the Infrastructure sector, and Đại Long's
// specialties name them and their walkers.
fn test_the_guilds_and_their_specialists() {
    for (guild, specialty, unit) in
        [("carpenters_guild", "carpenters", UnitConfigKey::Carpenter), ("masons_guild", "masons", UnitConfigKey::Mason)]
    {
        let tile_def = test_utils::find_building_def(guild);
        assert_eq!(tile_def.size_in_cells(), Size::new(2, 2));
        let config = BuildingConfigs::get().find_service_config_for_tile(tile_def).expect("its service config");
        assert!(config.kind == BuildingKind::Guild && (config.min_workers, config.max_workers) == (4, 8), "{guild}");
        let def = MonumentConfigs::get().specialty_of_guild(guild).expect("its specialty");
        assert_eq!((def.id.as_str(), def.unit_key()), (specialty, Some(unit)));
    }
    assert!(MonumentConfigs::get().specialty_of_guild("temple").is_none());
}

// The temple city with a carpenters' guild west of the temple and a masons' guild east of it, each
// staffed in full by a house of its own far off (so each may send four). The masons' house last.
fn temple_guilds() -> (TestEnvironment, BuildingKindAndId, BuildingKindAndId, BuildingKindAndId) {
    let (mut env, _west, _east) = temple_city();
    let carpenters = test_utils::spawn_building(&mut env, Cell::new(7, ROAD_Y + 1), "carpenters_guild");
    let masons = test_utils::spawn_building(&mut env, Cell::new(21, ROAD_Y + 1), "masons_guild");
    let mut house = carpenters;
    for (guild, x) in [(carpenters, 28), (masons, 33)] {
        house = house_with(&mut env, Cell::new(x, 34), 8);
        assert_eq!(test_utils::find_building_mut(&mut env, guild).add_workers(8, house), 8, "8 workers for the guild");
    }
    (env, carpenters, masons, house)
}

fn house_with(env: &mut TestEnvironment, cell: Cell, population: u32) -> BuildingKindAndId {
    use game::{debug::game_object_debug::GameObjectDebugVarRef, sim::SimCmdQueue};
    let house = test_utils::spawn_building(env, cell, "house2");
    for name in ["freeze_upgrade_update", "freeze_population_update", "freeze_stock_update", "freeze_deprivation"] {
        let mut value = true;
        let ok = test_utils::find_building_mut(env, house)
            .debug_options()
            .set_debug_option_by_name(name, GameObjectDebugVarRef::Bool(&mut value));
        assert!(ok, "houses have a '{name}' debug option");
    }
    let context = env.new_sim_context(0.0);
    let cmds = context.cmds_mut();
    let added = context.find_building_mut(house.kind, house.id).unwrap().add_population(cmds, &context, population);
    cmds.execute(&context);
    assert_eq!(added, population, "the house should take {population}");
    house
}

fn specialists(env: &TestEnvironment) -> Vec<monuments::SpecialistOut> {
    monuments::specialists_out(&env.world, env.sim.task_manager())
}

fn out_of(env: &TestEnvironment, specialty: &str) -> usize {
    specialists(env).iter().filter(|specialist| specialist.specialty == specialty).count()
}

fn work_done(env: &TestEnvironment, stage: usize, specialty: &str) -> f32 {
    env.sim.monuments().get("temple_of_learning").unwrap().stages[stage].work_done(specialty)
}

fn set_work(env: &mut TestEnvironment, stage: usize, specialty: &str, days: f32) {
    let monument = env.sim.monuments_mut().get_mut("temple_of_learning").unwrap();
    monument.stages[stage].work.insert(specialty.to_string(), days);
}

// The gate's materials on site, both guilds send their specialists, four each at most, to spots
// round the temple; they work until the gate's carpentry and masonry are done (no more than it
// needs), the gate is finished and the temple shows it, and with nothing for them in the courtyards
// (their materials aren't there) they walk home.
fn test_both_guilds_build_a_stage() {
    let (mut env, carpenters, masons, _house) = temple_guilds();
    // Their workers count in Infrastructure (Q5).
    for guild in [carpenters, masons] {
        let context = env.new_sim_context(0.0);
        let building = context.find_building(guild.kind, guild.id).unwrap();
        assert_eq!(game::labour::sector_of(&context, building), game::sim::labour::LabourSector::Infrastructure);
    }
    deliver_all_but(&mut env, 0, &[]);
    set_work(&mut env, 0, "carpenters", 110.0); // Of 120.
    set_work(&mut env, 0, "masons", 54.0); // Of 60.

    let mut most = 0;
    test_utils::tick_until(&mut env, 3000, TICK, |env| {
        let out = specialists(env);
        most = most.max(out.iter().filter(|specialist| specialist.guild == masons).count());
        assert!(out.iter().filter(|specialist| specialist.guild == carpenters).count() <= 4);
        out.iter().any(|specialist| specialist.working && specialist.specialty == "carpenters")
            && out.iter().any(|specialist| specialist.working && specialist.specialty == "masons")
    });
    // Each at his own spot on the site's edge, beside the temple's footprint (12..19, 14..21).
    let out = specialists(&env);
    let mut spots: Vec<Cell> = out.iter().map(|specialist| specialist.spot).collect();
    spots.sort_by_key(|cell| (cell.x, cell.y));
    spots.dedup();
    assert_eq!(spots.len(), out.len(), "no two share a spot");
    for spot in spots {
        assert!((11..=20).contains(&spot.x) && (13..=22).contains(&spot.y), "{spot} beside the temple");
        assert!(!((12..=19).contains(&spot.x) && (14..=21).contains(&spot.y)), "{spot} off its footprint");
    }
    assert_eq!(variation_at(&env, Cell::new(12, 14)), "stage_0");
    check_panels(&mut env, masons);

    test_utils::tick_until(&mut env, 6000, TICK, |env| env.sim.monuments().stages_finished("temple_of_learning") == 1);
    assert!(most <= 4, "a guild has four out at most");
    assert_eq!((work_done(&env, 0, "carpenters"), work_done(&env, 0, "masons")), (120.0, 60.0), "no more than it needs");
    assert_eq!(variation_at(&env, Cell::new(12, 14)), "stage_1", "the temple shows the gate built");
    assert_eq!(work_done(&env, 1, "masons"), 0.0, "the courtyards wait for their materials");

    test_utils::tick_until(&mut env, 3000, TICK, |env| specialists(env).is_empty());
    test_utils::tick_n(&mut env, 100, TICK);
    assert!(specialists(&env).is_empty(), "no one goes out with nothing to build");
}

// Without its stage's materials no specialist goes out; once they're on site the guilds send theirs,
// one at a time, and a guild short of workers sends fewer.
fn test_a_stage_waits_for_its_materials() {
    let (mut env, carpenters, _masons, _house) = temple_guilds();
    deliver_all_but(&mut env, 0, &[(ResourceKind::Wood, 1)]);
    test_utils::tick_n(&mut env, 200, TICK);
    assert!(specialists(&env).is_empty(), "the gate is short of a wood");
    let monument = env.sim.monuments().get("temple_of_learning").unwrap().cell;
    assert!(!monuments::has_work_for(&env.new_sim_context(0.0), monument, "carpenters"));

    // The carpenters' guild loses half its workers: it may send two.
    let workers = test_utils::find_building(&env, carpenters).workers_count();
    assert_eq!(workers, 8);
    {
        let building = test_utils::find_building(&env, carpenters);
        assert_eq!(monuments::specialists_allowed(building), 4);
    }
    remove_workers(&mut env, carpenters, 4);
    assert_eq!(monuments::specialists_allowed(test_utils::find_building(&env, carpenters)), 2);

    deliver_all_but(&mut env, 0, &[]);
    assert!(monuments::has_work_for(&env.new_sim_context(0.0), monument, "carpenters"));
    tick(&mut env); // The first goes out alone: the next waits until he has left the door.
    assert_eq!((out_of(&env, "carpenters"), out_of(&env, "masons")), (1, 1));
    test_utils::tick_until(&mut env, 2000, TICK, |env| out_of(env, "masons") == 4 && out_of(env, "carpenters") == 2);
    test_utils::tick_n(&mut env, 100, TICK);
    assert_eq!(out_of(&env, "carpenters"), 2, "no more than its staffing allows");
    send_everyone_home(&mut env);
}

// The temple finished by hand: its specialists find no work and walk home, and a fallen body goes
// in time (the harness checks no task is left).
fn send_everyone_home(env: &mut TestEnvironment) {
    env.sim.monuments_mut().get_mut("temple_of_learning").unwrap().set_stages_finished(4, 0);
    test_utils::tick_until(env, 4000, TICK, |env| {
        specialists(env).is_empty() && test_utils::find_unit_by_config(env, UnitConfigKey::Fallen).is_none()
    });
}

fn tick(env: &mut TestEnvironment) {
    test_utils::tick(env, TICK);
}

fn remove_workers(env: &mut TestEnvironment, building: BuildingKindAndId, count: u32) {
    let mut households = Vec::new();
    {
        let world = &mut env.world;
        let employer = world.find_building(building.kind, building.id).unwrap();
        let workers = employer.workers().and_then(|workers| workers.as_employer()).unwrap().clone();
        workers.for_each_employee_household(world, |household, _| {
            households.push(household.kind_and_id());
            true
        });
    }
    let removed = test_utils::find_building_mut(env, building).remove_workers(count, households[0]);
    assert_eq!(removed, count);
}

// A specialist the raiders strike down is a resident lost from the house that gives his guild its
// workers, and his guild a worker (decision Q16, through his task's guild); his guild sends another.
fn test_a_specialist_killed_in_a_raid() {
    let (mut env, _carpenters, masons, house) = temple_guilds();
    deliver_all_but(&mut env, 0, &[]);
    test_utils::tick_until(&mut env, 200, TICK, |env| out_of(env, "masons") != 0);
    let mason = specialists(&env).into_iter().find(|specialist| specialist.guild == masons).unwrap().unit;
    let population = test_utils::find_building(&env, house).population_count();

    game::defence::raids::fall(&env.new_sim_context(0.0), mason, None);
    assert!(env.world.find_unit(mason).is_none(), "he's gone, a body in his place");
    assert!(test_utils::find_unit_by_config(&env, UnitConfigKey::Fallen).is_some());
    assert_eq!(test_utils::find_building(&env, masons).workers_count(), 7, "his guild lost him");
    assert_eq!(test_utils::find_building(&env, house).population_count(), population - 1, "a resident lost");
    assert!(specialists(&env).iter().all(|specialist| specialist.unit != mason));

    test_utils::tick_until(&mut env, 400, TICK, |env| out_of(env, "masons") == 4);
    send_everyone_home(&mut env);
}

fn values_section<'a>(report: &'a InspectReport, title: &str) -> &'a [ValueRow] {
    report
        .sections
        .iter()
        .find_map(|section| match section {
            Section::Values { title: found, rows, .. } if found == title => Some(rows.as_slice()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no '{title}' section in the panel"))
}

// The panels while both trades work: the temple's work by trade and who's at work, the masons'
// guild's specialists, and a mason's errand.
fn check_panels(env: &mut TestEnvironment, masons: BuildingKindAndId) {
    let temple = test_utils::find_building_id(env, BuildingKind::Monument);
    let guild_cell = test_utils::find_building(env, masons).base_cell();
    let mason = specialists(env).into_iter().find(|specialist| specialist.working && specialist.guild == masons).unwrap();
    let at_work = |specialty: &str| {
        specialists(env).iter().filter(|specialist| specialist.working && specialist.specialty == specialty).count()
    };
    let (carpenters_at_work, masons_at_work) = (at_work("carpenters"), at_work("masons"));
    let context = env.new_sim_context(0.0);

    let target = InspectTarget::Building { building: BuildingKind::Monument, handle: temple, cell: Cell::new(12, 14) };
    let report = inspect::inspect_target(&context, &target, Realm::DaiLong).expect("the temple's panel");
    assert_eq!(report.status.as_ref().unwrap().word, "Building");
    let rows = values_section(&report, "Work · The gate");
    let carpenters = context.monuments().get("temple_of_learning").unwrap().stages[0].work_done("carpenters").floor();
    assert_eq!(rows[0].label, "Carpenters");
    assert_eq!(rows[0].value, format!("{carpenters} of 120 days · {carpenters_at_work} at work"));
    assert_eq!((rows[1].label.as_str(), rows[1].value.ends_with(&format!("{masons_at_work} at work"))), ("Masons", true));

    let target = InspectTarget::Building { building: BuildingKind::Guild, handle: masons, cell: guild_cell };
    let report = inspect::inspect_target(&context, &target, Realm::DaiLong).expect("the guild's panel");
    assert_eq!(report.name, "Masons' guild");
    assert_eq!(report.status.as_ref().unwrap().summary, "Sends its masons to work on the monuments");
    let rows = values_section(&report, "Its specialists");
    let values: Vec<&str> = rows.iter().map(|row| row.value.as_str()).collect();
    let out = specialists_of(&context, masons);
    assert_eq!(values, ["Masons", &format!("{out} of 4"), &masons_at_work.to_string(), "Temple of Learning"]);

    let target = InspectTarget::Unit { id: mason.unit, cell: mason.cell };
    let report = inspect::inspect_target(&context, &target, Realm::DaiLong).expect("the mason's panel");
    assert_eq!(report.status.as_ref().unwrap().word, "At work");
    assert_eq!(report.subtitle, "Walker · from the Masons' guild");
}

fn specialists_of(context: &game::sim::SimContextMut, guild: BuildingKindAndId) -> usize {
    monuments::specialists_out(context.world(), context.task_manager())
        .iter()
        .filter(|specialist| specialist.guild == guild)
        .count()
}

// The instant_construction cheat finishes a stage once its materials are on site, no one sent
// (decision Q15).
fn test_instant_construction_skips_the_work() {
    let (mut env, _west, _east) = temple_city();
    cheats::get_mut().instant_construction = true;
    deliver_all_but(&mut env, 0, &[]);
    tick(&mut env);
    assert_eq!(env.sim.monuments().stages_finished("temple_of_learning"), 1);
    assert_eq!(variation_at(&env, Cell::new(12, 14)), "stage_1");
    assert_eq!(work_done(&env, 0, "masons"), 0.0, "no one worked on it");
}

// ----------------------------------------------
// Phase 4: finishing, ratings, goals and the UI
// ----------------------------------------------

fn take_notices(env: &mut TestEnvironment) -> Vec<MonumentNotice> {
    env.sim.monuments_mut().take_notices()
}

fn favours(env: &TestEnvironment) -> Vec<f32> {
    env.sim.faith().patrons().values().map(|patron| patron.favour).collect()
}

// Each stage finished is told at the temple (a log line), the last as the monument finished, with
// its popup; once finished, every patron's favour rises by its 15, once.
fn test_finishing_tells_and_gives_favour() {
    let (mut env, _west, _east) = temple_city();
    cheats::get_mut().instant_construction = true;
    let before = favours(&env);
    assert!(!before.is_empty(), "Đại Long's patrons");

    deliver_all_but(&mut env, 0, &[]);
    tick(&mut env);
    let notices = take_notices(&mut env);
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].kind, MonumentNoticeKind::StageFinished { stage: 0 });
    assert_eq!(notices[0].cell, Cell::new(12, 14));
    assert!(notices[0].building.is_some(), "its place: the temple");
    let (message, _) = monuments::notice_message(&notices[0]);
    assert_eq!(message.text, "The gate of the Temple of Learning is built: stage 1 of 4.");
    assert_eq!(message.kind, game::messages::MessageKind::Construction);
    assert!(game::messages::popups::monument(&notices[0], Realm::DaiLong).is_none(), "a stage is a log line");
    assert_eq!(favours(&env), before, "no favour for a stage");

    for stage in 1..4 {
        deliver_all_but(&mut env, stage, &[]);
        tick(&mut env);
    }
    let kinds: Vec<MonumentNoticeKind> = take_notices(&mut env).into_iter().map(|notice| notice.kind).collect();
    assert_eq!(kinds, [
        MonumentNoticeKind::StageFinished { stage: 1 },
        MonumentNoticeKind::StageFinished { stage: 2 },
        MonumentNoticeKind::Finished { months: 0 },
    ]);
    let finished = MonumentNotice {
        id: "temple_of_learning".into(),
        cell: Cell::new(12, 14),
        building: None,
        kind: MonumentNoticeKind::Finished { months: 14 },
    };
    assert!(monuments::is_finished_notice(&finished));
    let (message, _) = monuments::notice_message(&finished);
    assert_eq!(message.text, "The Temple of Learning is finished: all 4 stages built.");
    let popup = game::messages::popups::monument(&finished, Realm::DaiLong).expect("its popup");
    assert_eq!(popup.kicker, "Monument finished");
    assert_eq!(popup.title, "Temple of Learning");
    assert_eq!(popup.text, "The Temple of Learning stands finished, its 4 stages built over 14 months.");
    let lines: Vec<&str> = popup.lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(lines, [
        "Culture +10 · The Mandate +5, for as long as it stands",
        "Every patron's favour +15",
        "Its line is carved on the stele, and it takes its place on the world map",
    ]);

    let after = favours(&env);
    for (before, after) in before.iter().zip(&after) {
        assert_eq!(*after, (before + 15.0).min(100.0), "every patron's favour +15");
    }
    tick(&mut env);
    assert!(take_notices(&mut env).is_empty(), "told once");
    assert_eq!(favours(&env), after, "given once");
}

fn recompute(env: &mut TestEnvironment) {
    env.world.refresh_stats(env.sim.stats_sources());
    let context = env.new_sim_context(0.0);
    game::ratings::recompute(&context);
}

fn driver(env: &TestEnvironment, kind: RatingKind, id: &str) -> Option<i32> {
    env.sim.ratings().get(kind).drivers.iter().find(|driver| driver.id == id).map(|driver| driver.value)
}

// The monuments driver reads Culture and the Mandate from the temple's bonuses: a point of Culture
// for each stage built, and 6 more Culture and 5 of the Mandate once it's finished; in a game
// without monuments it's left out.
fn test_the_monuments_driver() {
    let mut plain = TestEnvironment::new();
    recompute(&mut plain);
    assert_eq!(driver(&plain, RatingKind::Culture, "monuments"), None, "no monument offered");

    let (mut env, _west, _east) = temple_city();
    recompute(&mut env);
    assert_eq!(driver(&env, RatingKind::Culture, "monuments"), Some(0));
    assert_eq!(driver(&env, RatingKind::Legitimacy, "monuments"), Some(0));

    env.sim.monuments_mut().get_mut("temple_of_learning").unwrap().set_stages_finished(2, 0);
    recompute(&mut env);
    assert_eq!(driver(&env, RatingKind::Culture, "monuments"), Some(2), "a point a stage");
    assert_eq!(driver(&env, RatingKind::Legitimacy, "monuments"), Some(0));

    env.sim.monuments_mut().get_mut("temple_of_learning").unwrap().set_stages_finished(4, 0);
    recompute(&mut env);
    assert_eq!(driver(&env, RatingKind::Culture, "monuments"), Some(10));
    assert_eq!(driver(&env, RatingKind::Legitimacy, "monuments"), Some(5));
    let points = monuments::points(env.sim.monuments(), monuments::config::MonumentPoints::Culture);
    assert_eq!(points, 10.0);
}

fn new_month(env: &mut TestEnvironment) {
    let date = env.sim.calendar().date(30, 60.0);
    let context = env.new_sim_context(0.0);
    monuments::on_new_month(&context, date);
}

// A month's start that finds the temple where the last one left it tells why it waits, once,
// until something moves; a monument first seen is only looked at.
fn test_a_month_without_progress_is_told_once() {
    let (mut env, _west, _east) = temple_city();
    new_month(&mut env);
    assert!(take_notices(&mut env).is_empty(), "first seen");
    new_month(&mut env);
    let notices = take_notices(&mut env);
    assert_eq!(notices.len(), 1);
    let holdup = "Bricks: 30 short · none in the stores".to_string();
    assert_eq!(notices[0].kind, MonumentNoticeKind::Waiting { holdup: Some(holdup) });
    let (message, _) = monuments::notice_message(&notices[0]);
    assert_eq!(message.text, "The Temple of Learning has waited a month. Bricks: 30 short · none in the stores.");
    assert_eq!(message.kind, game::messages::MessageKind::Warning);
    new_month(&mut env);
    assert!(take_notices(&mut env).is_empty(), "told once");

    // Bricks delivered: it moved, so the next still month tells again.
    deliver_all_but(&mut env, 0, &[(ResourceKind::Wood, 40), (ResourceKind::RoofTiles, 20)]);
    new_month(&mut env);
    assert!(take_notices(&mut env).is_empty(), "it moved");
    new_month(&mut env);
    let notices = take_notices(&mut env);
    let holdup = "Roof Tiles: 20 short · none in the stores".to_string();
    assert_eq!(notices.iter().map(|notice| notice.kind.clone()).collect::<Vec<_>>(), [MonumentNoticeKind::Waiting {
        holdup: Some(holdup)
    }]);

    // A finished monument waits for nothing.
    env.sim.monuments_mut().get_mut("temple_of_learning").unwrap().set_stages_finished(4, 0);
    new_month(&mut env);
    new_month(&mut env);
    assert!(take_notices(&mut env).is_empty());
}

fn holdups(env: &mut TestEnvironment) -> Vec<String> {
    let context = env.new_sim_context(0.0);
    let monument = context.monuments().get("temple_of_learning").unwrap().clone();
    monuments::holdups(&context, &monument).iter().map(monuments::Holdup::line).collect()
}

// What the stage under way waits for: its materials short (what the stores hold, what's on its way),
// then each trade's guild missing, paused or short of workers; nothing while a guild in reach is
// ready to send someone.
fn test_what_holds_it_up() {
    let (mut env, west, _east) = temple_city();
    stock(&mut env, west, ResourceKind::Bricks, 12);
    deliver_all_but(&mut env, 0, &[(ResourceKind::Bricks, 30), (ResourceKind::Wood, 5)]);
    assert_eq!(holdups(&mut env), ["Bricks: 30 short · 12 in the stores", "Wood: 5 short · none in the stores"]);

    deliver_all_but(&mut env, 0, &[]);
    assert_eq!(holdups(&mut env), ["Carpenters' guild: none in the city", "Masons' guild: none in the city"]);

    let (mut env, carpenters, masons, _house) = temple_guilds();
    deliver_all_but(&mut env, 0, &[]);
    assert_eq!(holdups(&mut env), Vec::<String>::new(), "both guilds ready, in reach");
    assert_eq!(game::labour::set_paused(&env.new_sim_context(0.0), masons, true), Some(true));
    remove_workers(&mut env, carpenters, 7);
    cheats::get_mut().ignore_worker_requirements = false; // The harness's, which would make it ready.
    assert_eq!(holdups(&mut env), ["Carpenters' guild: short of workers", "Masons' guild: paused"]);

    // A specialist out for a trade is its answer.
    assert_eq!(game::labour::set_paused(&env.new_sim_context(0.0), masons, false), Some(false));
    test_utils::find_building_mut(&mut env, masons).add_workers(8, _house);
    test_utils::tick_until(&mut env, 200, TICK, |env| out_of(env, "masons") != 0);
    assert_eq!(holdups(&mut env), ["Carpenters' guild: short of workers"]);
    cheats::get_mut().ignore_worker_requirements = true;
    send_everyone_home(&mut env);
}

// The monument finished in the test mission carves its line after the mission's on the stele, and
// its city shows on the campaign's world map as the player's; profile.set takes only a monument the
// campaign offers.
fn test_the_stele_and_the_world_map() {
    use game::{
        campaign::stele,
        profile::Profile,
        world_map::{
            WorldMapConfigs,
            config::CityKind,
            provider::{ConfigWorldMapProvider, WorldMapProvider},
        },
    };
    let configs = campaigns();
    if !WorldMapConfigs::is_initialized() {
        WorldMapConfigs::load();
    }
    assert_eq!(MonumentConfigs::get().world_map_problems(WorldMapConfigs::get()), Vec::<String>::new());
    let index = configs.campaigns.iter().position(|campaign| campaign.id == "test_monument").unwrap();

    let mut profile = Profile::new();
    profile.mission_finished_with(configs, index, 0, &[]);
    let lines = |profile: &Profile| -> Vec<(String, Option<String>)> {
        stele::stele(configs, profile, index, Some(0))
            .unwrap()
            .lines
            .into_iter()
            .map(|line| (line.text, line.monument))
            .collect()
    };
    assert_eq!(lines(&profile), [("Test: the Temple of Learning rose stage by stage.".to_string(), None)]);
    let temple_city = |profile: &Profile| {
        ConfigWorldMapProvider::new(configs, WorldMapConfigs::get(), index, profile, None)
            .unwrap()
            .cities()
            .into_iter()
            .find(|city| city.id == "temple_of_learning")
    };
    assert!(temple_city(&profile).is_none(), "not on the map until it's built");

    profile.monument_finished(configs, index, "temple_of_learning");
    profile.monument_finished(configs, index, "temple_of_learning");
    assert_eq!(profile.record("test_monument").unwrap().monuments, ["temple_of_learning"], "recorded once");
    assert_eq!(lines(&profile), [
        ("Test: the Temple of Learning rose stage by stage.".to_string(), None),
        (
            "We raised the Temple of Learning, and scholars came to its halls.".to_string(),
            Some("temple_of_learning".to_string())
        ),
    ]);
    let city = temple_city(&profile).expect("on the map once it's built");
    assert!(city.player_owned);
    assert_eq!(city.kind, CityKind::Monument);
    assert_eq!(city.name(), "Temple of Learning");

    // The Imperial Citadel's city, the same way.
    let citadel_city = |profile: &Profile| {
        ConfigWorldMapProvider::new(configs, WorldMapConfigs::get(), index, profile, None)
            .unwrap()
            .cities()
            .into_iter()
            .find(|city| city.id == "imperial_citadel")
    };
    assert!(citadel_city(&profile).is_none());
    profile.monument_finished(configs, index, "imperial_citadel");
    assert!(citadel_city(&profile).is_some_and(|city| city.player_owned && city.name() == "Imperial Citadel"));

    // profile.set's records: a monument the campaign offers, each once.
    let record = |monuments: serde_json::Value| {
        Profile::new()
            .set_campaign_records(configs, vec![serde_json::json!({ "id": "test_monument", "monuments": monuments })])
    };
    assert!(record(serde_json::json!(["temple_of_learning", "temple_of_learning"])).is_ok());
    let error = record(serde_json::json!(["no_such_monument"])).unwrap_err();
    assert!(error.contains("no mission offers monument 'no_such_monument'"), "{error}");
}

// ----------------------------------------------
// Phase 5: the Imperial Citadel
// ----------------------------------------------

fn citadel() -> &'static MonumentDef {
    MonumentConfigs::get().monument("imperial_citadel").expect("the Imperial Citadel")
}

// The Imperial Citadel: five stages on a 10x10 tile with a variation for each, its fee its tile's
// cost, and its points mostly the Mandate's: a point a stage, 5 more and 4 of Culture once
// finished.
fn test_the_imperial_citadel() {
    let def = citadel();
    let stages: Vec<&str> = def.stages.iter().map(|stage| stage.id.as_str()).collect();
    assert_eq!(stages, ["walls_and_moat", "gates", "flag_tower", "throne_hall", "gardens"]);
    assert_eq!(MonumentConfigs::get().realm_of("imperial_citadel"), Some(Realm::DaiLong));
    assert_eq!(def.fee(), 600);
    assert_eq!(monuments::monument_name("imperial_citadel"), "Imperial Citadel");
    assert_eq!(monuments::stage_name("imperial_citadel", "flag_tower"), "The flag tower");

    let tile_def = test_utils::find_building_def("imperial_citadel");
    assert_eq!(tile_def.size_in_cells(), Size::new(10, 10));
    let names: Vec<&str> = tile_def.variations.iter().map(|variation| variation.name.as_str()).collect();
    assert_eq!(names, ["stage_0", "stage_1", "stage_2", "stage_3", "stage_4", "stage_5"]);
    let config = BuildingConfigs::get().find_service_config_for_tile(tile_def).expect("its service config");
    assert!(config.kind == BuildingKind::Monument && config.max_workers == 0);
    assert_eq!(monuments::monument_for_tile(tile_def).map(|def| def.id.as_str()), Some("imperial_citadel"));

    use monuments::config::MonumentPoints;
    let mut state = MonumentState::new("imperial_citadel", Cell::new(0, 0), 0, def.stages.len());
    state.set_stages_finished(3, 0);
    assert_eq!((state.points(def, MonumentPoints::Culture), state.points(def, MonumentPoints::Legitimacy)), (0.0, 3.0));
    state.set_stages_finished(5, 0);
    assert_eq!((state.points(def, MonumentPoints::Culture), state.points(def, MonumentPoints::Legitimacy)), (4.0, 10.0));
}

// Offered without a site, the citadel goes on any open ground, its 10x10 footprint from its base cell,
// and its tile shows its stages finished.
fn test_the_citadel_is_placed_and_built() {
    let mut env = TestEnvironment::with_terrain(Size::new(40, 40), test_utils::find_terrain_def("grass"));
    env.sim.monuments_mut().start(&[MissionMonumentDef { id: "imperial_citadel".to_string(), site: None }]);
    let tile_def = test_utils::find_building_def("imperial_citadel");
    let placed =
        TilePlacement::place(&env.new_sim_context(0.0), Cell::new(16, 16), tile_def, true, false, ConstructionMode::Site);
    assert!(placed.is_ok());
    assert_eq!(variation_at(&env, Cell::new(16, 16)), "stage_0");
    let building = test_utils::find_building_id(&env, BuildingKind::Monument);
    let area = test_utils::find_building(&env, building).cell_range();
    assert_eq!((area.start, area.end), (Cell::new(16, 16), Cell::new(25, 25)));
    for finished in [2, 5] {
        env.sim.monuments_mut().get_mut("imperial_citadel").unwrap().set_stages_finished(finished, 1);
        monuments::show_stages(&env.new_sim_context(0.0));
        assert_eq!(variation_at(&env, Cell::new(16, 16)), format!("stage_{finished}"));
    }
    assert!(env.sim.monuments().get("imperial_citadel").unwrap().is_finished());
}

// ----------------------------------------------
// The instant_monuments cheat
// ----------------------------------------------

// Under the cheat a monument stands anywhere in any game, every stage built at once (its materials
// and work all in), quietly; it's still placed once.
fn test_the_instant_monuments_cheat() {
    let mut env = TestEnvironment::with_terrain(Size::new(40, 40), test_utils::find_terrain_def("grass"));
    cheats::get_mut().instant_monuments = true;
    let tile_def = test_utils::find_building_def("temple_of_learning");
    assert!(monuments::site_for_tile(&env.sim, tile_def).is_none());
    assert!(place_temple(&mut env, Cell::new(30, 2), false).is_ok(), "offered nowhere, off any site");
    let monument = env.sim.monuments().get("temple_of_learning").expect("recorded").clone();
    assert!(monument.is_finished());
    assert_eq!(variation_at(&env, Cell::new(30, 2)), "stage_4");
    for (stage, stage_def) in monument.stages.iter().zip(&temple().stages) {
        assert!(stage.has_materials(stage_def) && stage.has_work(stage_def));
    }
    assert!(take_notices(&mut env).is_empty(), "built quietly");
    assert_eq!(
        failure(place_temple(&mut env, Cell::new(10, 20), false)),
        "Temple of Learning stands already: a monument is built once."
    );
    cheats::get_mut().instant_monuments = false;

    // Without it, the same game refuses one it doesn't offer.
    let citadel = test_utils::find_building_def("imperial_citadel");
    let placed =
        TilePlacement::place(&env.new_sim_context(0.0), Cell::new(10, 20), citadel, true, false, ConstructionMode::Site);
    assert_eq!(failure(placed), "Imperial Citadel isn't offered in this game.");
}
