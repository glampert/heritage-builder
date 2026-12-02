use std::collections::BTreeMap;

use common::coords::Cell;
use game::{
    building::{BuildingKind, config::BuildingConfigs},
    campaign::config::{CampaignConfigs, MissionGoal, MissionMonumentDef, MonumentSiteDef},
    faith::FaithConfigs,
    monuments::{
        self,
        MonumentConfigs,
        RealmMonumentsDef,
        config::{MonumentBonusesDef, MonumentDef, MonumentFavourDef, MonumentStageDef, SpecialtyDef},
    },
    realm::Realm,
    sim::{CityMonuments, resources::ResourceKind},
    world::stats::WorldStats,
};

mod test_utils;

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
    assert_eq!(configs.monument("imperial_citadel").unwrap().stages.len(), 5);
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

fn minimal_def() -> RealmMonumentsDef {
    RealmMonumentsDef {
        specialties: vec![SpecialtyDef { id: "masons".to_string() }],
        monuments: vec![MonumentDef {
            id: "pagoda".to_string(),
            fee: 100,
            stages: vec![stage("base", &[("Stone", 10)], &[("masons", 20)])],
            bonuses: MonumentBonusesDef { culture: 5.0, ..Default::default() },
        }],
    }
}

fn test_validation_finds_errors() {
    assert_eq!(minimal_def().validate(None), Vec::<String>::new());

    let mut bad = minimal_def();
    bad.specialties.push(SpecialtyDef { id: "masons".to_string() });
    bad.specialties.push(SpecialtyDef { id: "Bad-Id".to_string() });
    let monument = &mut bad.monuments[0];
    monument.stages.push(stage("base", &[], &[])); // Twice, and needs nothing.
    monument.stages.push(stage("roof", &[("Wood", 1), ("Bricks", 1), ("RoofTiles", 1), ("Metal", 1), ("Gold", 1)], &[
        ("sculptors", 5),
        ("masons", 0),
    ]));
    monument.bonuses.per_stage.culture = -1.0;
    monument.bonuses.favour = Some(MonumentFavourDef { patron: "no_one".to_string(), amount: 0.0 });
    bad.monuments.push(MonumentDef { id: "empty".to_string(), ..Default::default() });

    let faith = FaithConfigs::get().for_realm(Realm::DaiLong);
    let errors = bad.validate(faith);
    for expected in [
        "specialty 'masons' is given twice.",
        "specialty id 'Bad-Id' must be [a-z0-9_] and not empty.",
        "monument 'pagoda': stage 'base' is given twice.",
        "monument 'pagoda', stage 'base' needs neither materials nor work.",
        "monument 'pagoda', stage 'roof' needs 5 goods: at most 4.",
        "monument 'pagoda', stage 'roof': 'Gold' isn't a good it can be built from.",
        "monument 'pagoda', stage 'roof': no specialty 'sculptors'.",
        "monument 'pagoda', stage 'roof': 0 days of masons' work; leave it out instead.",
        "monument 'pagoda': its bonuses must be 0 or more.",
        "monument 'pagoda': its favour must be more than 0.",
        "monument 'pagoda': its favour goes to no patron 'no_one'.",
        "monument 'empty' has no stages.",
    ] {
        assert!(errors.iter().any(|error| error == expected), "missing \"{expected}\" in {errors:#?}");
    }
    assert_eq!(errors.len(), 12, "{errors:#?}");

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
            "name": "One", "map": { "Preset": { "preset_number": 1 } },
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
    assert_eq!(mission.monuments.len(), 1);
    assert_eq!(mission.monuments[0].id, "temple_of_learning");
    let site = mission.monuments[0].site.expect("its site");
    assert!(site.is_valid());
    assert!(site.contains(Cell::new(30, 30)) && !site.contains(Cell::new(10, 30)));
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
