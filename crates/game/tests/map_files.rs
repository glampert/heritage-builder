use common::coords::Cell;
use game::{
    map::{self, MapFile, MapStock},
    sim::resources::ResourceKind,
    tile::{TileFlags, TileKind, TileMapLayerKind},
    world::World,
};

mod test_utils;
use test_utils::*;

// ----------------------------------------------
// Integration tests for map files (crate::map, docs/plans/missions-1-5.md, §1).
// ----------------------------------------------

fn main() {
    test_utils::run_tests("Map files", &[
        test_utils::test_fn!(test_every_map_builds),
        test_utils::test_fn!(test_maps_round_trip),
        test_utils::test_fn!(test_a_map_builds_the_same_twice),
        test_utils::test_fn!(test_stock_residents_and_heights),
        test_utils::test_fn!(test_bad_maps_say_why),
    ]);
}

// Every map under assets/maps loads, resolves and builds, with nothing left unplaced.
fn test_every_map_builds() {
    let ids = map::list();
    assert!(ids.iter().any(|id| id == "debug/hamlet"), "{ids:?}");
    for id in &ids {
        let file = map::load(id).unwrap_or_else(|err| panic!("{err}"));
        let placed = file.resolve().unwrap_or_else(|err| panic!("{id}: {err}")).objects.len();
        let mut world = World::new();
        let tile_map = map::build_tile_map(&mut world, &file).unwrap_or_else(|err| panic!("{id}: {err}"));
        let mut built = 0;
        tile_map.for_each_tile(
            TileKind::Building | TileKind::Vegetation | TileKind::Rocks | TileKind::Field | TileKind::Wall,
            |_, tile| {
                if !tile.is(TileKind::Blocker) {
                    built += 1;
                }
            },
        );
        assert_eq!(built, placed, "{id}: every object placed");
    }
}

// A map built and exported again is the file it was built from (its cheats aside, which a map in
// play doesn't keep).
fn test_maps_round_trip() {
    for id in map::list() {
        let file = map::load(&id).unwrap();
        let mut world = World::new();
        let tile_map = map::build_tile_map(&mut world, &file).unwrap();
        let mut expected = file.clone();
        expected.cheats.clear();
        assert_eq!(map::export(&world, &tile_map, &file.name), expected, "{id} round trips");
        // And the file on disk is what to_json writes.
        let text = std::fs::read_to_string(format!("../../assets/maps/{id}.json")).unwrap();
        assert_eq!(map::to_json(&file), text, "{id} is written as to_json writes it");
    }
}

fn test_a_map_builds_the_same_twice() {
    let file = map::load("debug/crossroads_houses").unwrap();
    let build = || {
        let mut world = World::new();
        let tile_map = map::build_tile_map(&mut world, &file).unwrap();
        map::to_json(&map::export(&world, &tile_map, ""))
    };
    assert_eq!(build(), build());
}

// A store's stock, a house's residents and the heights come back as they went.
fn test_stock_residents_and_heights() {
    let mut env = TestEnvironment::with_map("debug/ring_road");
    spawn_building(&mut env, Cell::new(3, 3), "storage_yard");
    env.tile_map.set_elevation_byte(Cell::new(1, 7), 1);

    let mut file = map::export(&env.world, &env.tile_map, "test");
    file.stock.push(MapStock { cell: [3, 3], goods: [("Wood".to_string(), 12), ("Bricks".to_string(), 4)].into() });
    file.spawn_points.push([0, 0]);

    // A store unstaffed, as a new map's is: the stock goes in all the same.
    file.cheats.clear();
    let cheat = game::cheats::get().ignore_worker_requirements;
    game::cheats::get_mut().ignore_worker_requirements = false;
    let mut world = World::new();
    let tile_map = map::build_tile_map(&mut world, &file).unwrap();
    game::cheats::get_mut().ignore_worker_requirements = cheat;
    let store = world.find_building_for_cell(Cell::new(3, 3), &tile_map).expect("the yard");
    assert_eq!(store.available_resources(ResourceKind::Wood), 12);
    assert_eq!(store.available_resources(ResourceKind::Bricks), 4);
    assert_eq!(tile_map.elevation().byte(Cell::new(1, 7)), 1);
    let spawn = tile_map.try_tile_from_layer(Cell::new(0, 0), TileMapLayerKind::Terrain).unwrap();
    assert!(spawn.has_flags(TileFlags::SettlersSpawnPoint));

    let again = map::export(&world, &tile_map, "test");
    assert_eq!(again.stock, file.stock);
    assert_eq!(again.heights, file.heights);
}

fn test_bad_maps_say_why() {
    let file = map::load("debug/hamlet").unwrap();

    let mut unknown = file.clone();
    unknown.object_tiles[0] = "no_such_tile".into();
    let err = unknown.resolve().err().unwrap();
    assert!(err.contains("no_such_tile"), "{err}");

    let mut short = file.clone();
    short.size = [10, 9];
    assert!(short.resolve().err().unwrap().contains("terrain grid"));

    let mut newer = file.clone();
    newer.version = 99;
    assert!(newer.resolve().is_err());

    assert!(map::load("debug/nowhere").is_err());
    assert!(map::load("../saves/autosave").is_err());
    let _: MapFile = file;
}
