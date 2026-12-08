"""Recipe registry. A recipe is build_<name>(B, **params): it builds the model
with the Builder B (B.rng is seeded per variation) and returns its ground size G
in cells. Keep 1 world unit = 1 cell and centre the footprint on the origin.

To add one, write it in a module here and list it in RECIPES. The build cache
hashes the recipe's module file, so editing one module re-renders only the tiles
whose recipes live in it.
"""

from . import (bridges, defence, disease, faith, farms, floods, fortress, heights, militia, monuments, naval, overlays, raids, risks,
               services, specialists, test, towers, trade, walkers, workshop)

RECIPES = {
    "fortress": fortress.build_fortress,
    "bagan_fortress": fortress.build_bagan_fortress,
    "khmer_fortress": fortress.build_khmer_fortress,
    "roof_tile_kiln": workshop.build_roof_tile_kiln,
    "test_hut": test.build_test_hut,
    "scaffold": overlays.build_scaffold,
    "renovation": overlays.build_renovation,
    "rubble": risks.build_rubble,
    "fire": risks.build_fire,
    "sickness": disease.build_sickness,
    "fire_watch": services.build_fire_watch,
    "builders_guild": services.build_builders_guild,
    "festival_square": faith.build_festival_square,
    "communal_hall": faith.build_communal_hall,
    "farmstead": farms.build_farmstead,
    "rice_field": farms.build_rice_field,
    "dyke": floods.build_dyke,
    "bridge": bridges.build_bridge,
    "sluice_gate": floods.build_sluice_gate,
    "dock": trade.build_dock,
    "trade_ship": trade.build_trade_ship,
    "cliff": heights.build_cliff,
    "rim": heights.build_rim,
    "ramp": heights.build_ramp,
    "settler_family": walkers.build_settler_family,
    "peasant": walkers.build_peasant,
    "medic": walkers.build_medic,
    "fire_watcher": walkers.build_fire_watcher,
    "trader": walkers.build_trader,
    "dog": walkers.build_dog,
    "buffalo": walkers.build_buffalo,
    "wall_piece": defence.build_wall_piece,
    "gatehouse": defence.build_gatehouse,
    "wall_cracks": defence.build_wall_cracks,
    "raider": raids.build_raider,
    "fallen": raids.build_fallen,
    "tower": towers.build_tower,
    "watchtower": towers.build_watchtower,
    "arrow": towers.build_arrow,
    "garrison": militia.build_garrison,
    "city_fortress": militia.build_city_fortress,
    "weapons_workshop": militia.build_weapons_workshop,
    "militia": militia.build_militia,
    "archer": militia.build_archer,
    "river_stakes": naval.build_river_stakes,
    "raider_boat": naval.build_raider_boat,
    "temple_of_learning": monuments.build_temple_of_learning,
    "imperial_citadel": monuments.build_imperial_citadel,
    "quarry": monuments.build_quarry,
    "carpenters_guild": monuments.build_carpenters_guild,
    "masons_guild": monuments.build_masons_guild,
    "carpenter": specialists.build_carpenter,
    "mason": specialists.build_mason,
}

# The fortress studies predate the engine camera and keep the original one (--cells, 6 px pad).
LEGACY_CAMERA = {"fortress", "bagan_fortress", "khmer_fortress"}
