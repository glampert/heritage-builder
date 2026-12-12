# Missions I-1 to I-5

**Status (2026-12-10): decided; Phases 0 to 4 done (but the web smoke test's run, in CI, and a mission's `labour` block, if Phase 6 asks for one); Phase 5 next.** The user settled Q1 (map files, the debug presets made map files too, a compact format), the house ladder (the large well at level 4), Q12 (the mission scenarios run headless in CI) and Q13 (every mission built first, then one playtest from start to finish); the other open decisions take their defaults. This plan is milestone M13 of the [roadmap](roadmap.md#m13-missions-i-1-to-i-5-large-content), the last one of Phase 1. It turns Campaign I's three placeholder missions into the five designed ones ([campaigns.md](../design/campaigns.md), missions 1 to 5): The River's Gift, Fish and Clay, The Village of Spirits, Taming the Cinnabar River and The Mountain Market. It covers their maps, their rules, their text and their balance, and a scenario for each that plays it to victory. Once it's done, Phase 1 is done: a player can start the campaign, play missions 1 to 5 with their briefings, meet each mission's goals and see the debrief, on desktop and on the web.

## How to resume this work

- Work through the [phases](#phases) in order. Tick the checkboxes and add dated notes as tasks land.
- The [open decisions](#open-decisions) are settled: the user's answers where they gave them (2026-12-08), the defaults elsewhere.
- Follow [AGENTS.md](../../AGENTS.md): keep both targets compiling, run `cargo test --workspace` and the scenarios, keep the simulation deterministic, and bump the save version with a migration script when the saved layout changes.
- Every number in this plan (goals, costs, gold, sizes, months) is a first guess for the balance pass (Phase 6), after the user's playtest, to tune.

## Goals

1. Campaign I has the five designed missions, in order, each on a map made for it, with its city on the world map, its briefing, its goals, one or two distinctions and its stele line.
2. Each mission teaches what campaigns.md says it teaches. Its buildings unlock mission by mission, so the build palette grows with the player, and the systems it hasn't taught yet are switched off.
3. Every mission can bootstrap itself (GDD 5.1.1's map design rule): from its starting stock and local production, or through an import route open from the start.
4. Each mission takes about an hour at normal speed.
5. The missions load on the web as well as on desktop.
6. Each mission has a script scenario that plays it to victory, with time compressed by `time.fast_forward`, running in CI.
7. I-B plays after mission 5's debrief, its trigger no longer waiting.

Not in this plan: missions 6 to 10 and their systems (elite housing, the silk chain, examinations, diplomacy), Campaigns II and III, advisors as characters, real art (the art set is M2's), difficulty's effects (Custom Game's setting, ratings.md Q10).

## What exists today

- **The missions:** Campaign I in `campaigns.json` has three placeholder missions, "A Humble Beginning", "A Thriving Town" and "Master of the Realm". Their goals are placeholders (population 20; 50 people, 30 employed and 1,000 gold; 100 people and 5,000 gold), and their maps are sample saves (`tiny_island`, `test_map_64x64`, `test_map_96x96`). Their text is already I-1 to I-3's: the lead-ins, briefings, "New in this mission" lists, threats and stele lines in `en.json` were written for the designed missions (realm-ui Phase 3). Their names (`mission.dragon_legacy.N`) are the placeholders'.
- **What a mission can set** (`campaign::config::MissionDef`): the calendar, finance (gold, tax level, wage), risks (`enabled`, `disease`), failure (`debt`, `legitimacy`, `city_falls`), faith (`favour`, `festivals`), floods (the profile), trade (partners, their terms and entries, requests), defence (raids), monuments, its city on the world map, choices, the briefing's text, distinctions, and goals with an optional time limit. Every goal I-1 to I-5 needs exists: `Population`, `HousesAtLevel`, `Treasury`, `Rating`, `FestivalsHeld`, `FloodsSurvived`, `TradeIncome`, `RequestsFulfilled`.
- **What it can't set yet:** which buildings it offers (`campaign::BuildingAvailability` allows every building; the palette already greys out a building it refuses, with "palette.locked"), its labour priorities (messages.md left a mission's `labour` block to M13), and scripted events (GDD 5.18's "scripted mission events": messages.md left them to M13, if the missions need them).
- **Maps are saves.** `MissionMap::SaveGame { save_file }` loads a save from `saves/`, through the save storage: the desktop's `saves/` directory, the browser's localStorage on the web. The mission maps aren't in localStorage, so **Campaign I can't start on the web today.** The sample saves are big (4.7 MB for the 64 × 64 map, 7.7 MB for the 96 × 96, 53 MB for `tiny_island`), they're committed only as `saves/sample_saves.zip`, and every save-version bump migrates them. The web build preloads every asset in `web/asset_manifest.json` at start, so shipping saves of that size as assets would slow every start.
- **The developer editor** paints terrain, water, heights, roads, buildings and props, and places the settlers' spawn point (`TileFlags::SettlersSpawnPoint`). Nothing exports a map as data.
- **The debug presets** are 15 maps written in code (`debug/preset_maps.rs`: grids of grass, dirt, road and vacant lot, buildings and trees by letter, spawn points, heights, and cheats a preset turns on, `ignore_worker_requirements` in most), reached by number: `--map preset:N`, `session.load_preset preset=N`, `LoadMapSetting::Preset`, `MissionMap::Preset`, Custom Game's `MapSource::Preset` (three maps in `maps.json`, with a preview from `preset_layout`), the developer settings' list, the test harness's `TestEnvironment::with_preset_map` (`unit_tasks`, `risks`, `campaign`, `realm_profile`), `ui_snapshot.jsonl`, hb-ctl's help, the drive-game skill and the web smoke test.
- **The house ladder doesn't fit the missions.** `HousesAtLevel` counts levels from 1 as the player reads them, the config's level 0 being level 1, so I-1's "10 houses at level 1" is met by any 10 houses. The config's level 2 (the player's level 3) needs a large well, a market, a shrine, an apothecary and a police station, with rice, fish or meat and pottery: I-2 asks for "15 houses at level 2, which needs pottery" two missions before the shrine and the apothecary, and no mission in 1 to 5 brings the police station.
- **Wood comes too late.** The tax office (I-2), the apothecary, the fire watch, the builders' guild, the festival square and the temple (I-3) and the sluice gate (I-4) need wood. The design brings the lumberyard in I-5 ("timber and mining"). Bricks come from the brick maker (clay), roof tiles from the roof-tile kiln (clay).
- **The communal hall** (I-3: "Khai Sơn honours their communal hall before he builds his own office") isn't a building yet (faith.md Q16 left it to M13).
- **The world map** already has the five missions' cities: Phù Sa, Bến Gốm and Thần Khê as the placeholder missions' `city`, Đê Sơn and Chợ Đèo as realm cities waiting to become missions 4 and 5's (known-issues). Chợ Đèo trades with the Clan camps (an open hill track) and Đê Sơn (a closed road, `cho_deo_de_son`); Đê Sơn stands for the delta until mission 4 founds it, and a trade partner can't be a mission's city yet.
- **The story:** I-A plays before mission 1; I-B, after mission 5, is data that waits (its trigger names mission index 4, `StoryConfigs::pending`).
- **Tests that lean on Campaign I:** ten scenarios (`ui_intermission`, `ui_world_map`, `ui_story`, `ui_hud`, `ui_menus`, `ui_dev_screens`, `messages`, `trade`, `profile`, `ui_snapshot`) and four test files (`campaign`, `trade`, `story`, `world_map`) use its missions, maps or counts. `ui_intermission` plays Campaign I end to end because its first mission's map already meets its goals. There's no command that finishes a mission (only `campaign.fail`).
- **Consumption rates** were per `SimConfigs::seconds_per_day` (600 s), not per calendar month (game-time.md, goods.md). Phase 2 moved them.

## Design

### 1. Maps as data files

Every map that isn't a save becomes a map file, `assets/maps/<id>.json` (Q1): the missions' maps and the debug presets alike, which leave code (`debug/preset_maps.rs` goes, and with it every path that builds a map from a preset number). A map file holds what a map is, not a game, and is built into a fresh session, never loaded as a save:
- `version` (the format's, 1), `size`, an optional `name` (a Menu key, for Custom Game), and for a debug map the `cheats` it turns on as it's built (by name, as `cheats.set` spells them), as a preset does now;
- **palettes**: the terrain tiles, object tiles, variations and unit configs it uses, by name, each name once;
- **grids**, each a run-length encoding of one value per cell, row by row: the terrain (a palette index), the terrain variations that can't be worked out from the neighbours (the water's decorative `rock` and `plant`; 0 elsewhere), the objects (0, or the palette index plus 1 at an object's base cell: buildings, trees, rocks, fields, walls; blockers follow from the footprint), the object variations, and the heights (the elevation byte);
- **extras by cell**: a store's starting stock (goods by name), a house's residents (I-3's villages) and the settlers' spawn points. No walkers: they come and go (the bird is the ambient effects' own). The camera's starting place is left out until a mission needs one.

Compact first: a grid is written as one string, its runs as `[value, count]` pairs of LEB128 varints, base64 (URL alphabet, no padding), so a 96 × 96 map's terrain is a few hundred bytes and an object scattered over grass costs about three. Names are kept once each in the palettes and everything else refers to them by index, which is smaller than a hash per entry (an index takes one or two bytes, a 32-bit hash four or more), so string hashes don't earn a place: a name in the palette also lets a missing tile be reported by name, and a renamed tile is a one-line edit. A tile set's order, a tile's variation list and the save version can all change without touching a map file.

`map::build` makes a session from one: a new tile map of its size, the terrain painted, the heights set, every object placed finished and free through the `Spawner`, the stocks and residents added, the units spawned, the spawn points flagged, its cheats turned on, then `debug::utils::refresh_cached_tile_visuals` for shores, road junctions, rubble and walls. It draws nothing from the RNG, so a map builds the same way every time. `map::export` writes one from the session in hand.

Where a map is named:
- `MissionMap::Map { map }` (`MissionMap::Preset` goes; `SaveGame` stays for the hidden test campaigns on sample saves), Custom Game's `MapSource::Map { map }` (`Preset` goes; the three preset maps in `maps.json` become map files), `LoadMapSetting::Map`;
- `--map NAME` (`--map empty:WxH` stays), `session.load_map map=...` in place of `session.load_preset`, `session.maps` listing them (`id`, `name`, `size`);
- the developer editor's Save menu: Export map (to `out/maps/<name>.json`) and Load map (any file under `assets/maps/`), and `map.export name=... [path=...]`;
- the test harness: `TestEnvironment::with_map("debug/market_granary")`, the presets' `PRESET_*` constants replaced by their map ids;
- Custom Game's preview, baked from the map file's grids, so a mission map previews as well as a debug one.

The debug presets keep their content: each is built once from today's code and exported, `assets/maps/debug/<id>.json` with an id from its name (`ring_road`, `farm_granary`, `market_granary_yard`, ...), and the tests and scenarios that used it are moved to its id before `preset_maps.rs` is deleted. The mission maps are `assets/maps/dragon_legacy/<mission>.json`.

### 2. Buildings mission by mission

A mission names the buildings it brings, `unlocks` (tile names: buildings, fields, walls, road kinds, canals, dykes), and offers those of every step before it too (Q3): the campaign's steps in order, so a variant offers what its choice point does. A mission without `unlocks` (the hidden test campaigns', every custom game) offers everything. `BuildingAvailability::current()` reads it from the mission being played; the palette leaves out what it doesn't offer, and a sector with nothing offered (Q3); `TilePlacement::place` refuses it (`TilePlacementErrReason::Locked`, its toast "That isn't built in this mission yet."), so automation can't place it in a mission either, unless the `unlock_all` cheat is on. `CampaignConfigs::validate` checks every name. Proposed (campaigns.md's lists):

| Mission | Brings |
|---|---|
| I-1 | Dirt road, vacant lot, small well, farmstead and rice field, granary, market |
| I-2 | Fishing wharf, clay pit, lumberyard (Q4), pottery kiln, brick maker, storage yard, tax office |
| I-3 | Large well, shrine, temple, communal hall (Q5), apothecary, fire watch, builders' guild, festival square, roof-tile kiln (the garden waits for desirability, missions 6 on) |
| I-4 | Dyke, sluice gate, canal, bridge, hospital, livestock farm |
| I-5 | Mine, paved road (and the world map's routes) |

Left for missions 6 to 10: the distillery, police station, theatre, university, dock, governor's palace, citadel, the walls and every defence, the weapons workshop, the quarry, the guilds and the monuments.

### 3. The house ladder

The ladder moves to the campaign's order (Q6), so each mission's housing goal asks for what that mission teaches. Goals keep counting levels from 1 as the player reads them. Proposed:

| Level (player's) | People | Needs | Reached in |
|---|---|---|---|
| 1 (hut) | 2 | nothing | I-1 |
| 2 | 8 | a well, a market, one food | I-1 |
| 3 | 12 | a well, a market, rice and fish (or meat), pottery | I-2 |
| 4 | 20 | the above, a large well, a shrine or temple, an apothecary | I-3 |
| 5 | 25 | the above, a temple, a hospital, a tax office | I-4, I-5 |

The police station, theatre, university, garden and wine move to the elite track and missions 6 on (Phase 2). The goals then read: I-1 "10 houses at level 2", I-2 "15 houses at level 3" (campaigns.md's "level 1" and "level 2", counted from the first upgrade). With it, consumption rates move to calendar months (Q8): `consumption_rates` per resident per month, the 600-second unit gone.

### 4. Each mission's rules

Proposed, from campaigns.md (Q10 for the failures):

| | I-1 The River's Gift | I-2 Fish and Clay | I-3 The Village of Spirits | I-4 Taming the Cinnabar River | I-5 The Mountain Market |
|---|---|---|---|---|---|
| City | Phù Sa | Bến Gốm | Thần Khê | Đê Sơn | Chợ Đèo |
| Map | 64 × 64 flood plain, the river along one edge, flat | 80 × 80 coast, the river mouth, sea on one side | 96 × 96 karst valley: raised ground, rocks, two villages already there | 112 × 112 delta lowland, the river through the middle, flat | 96 × 96 highland pass: raised ground and ramps, forest, ore |
| Starts | Year 1 | Year 3 | Year 6 | Year 9 | Year 15 |
| Starting stock | none | wood and bricks in a storage yard, enough for the tax office | wood, bricks and roof tiles for a temple | wood for sluice gates | little: imports bring the rest |
| Fire and collapse | off | off | on | on | on |
| Disease | off | off | off | on | on |
| Favour | off | off | off | on | on |
| Festivals | off | off | on | on | on |
| Floods | none | none | none | the river's (`floods` block) | none |
| Trade | none | none | none | none | the Clan camps open, Đê Sơn closed |
| Requests | none | none | none | none | the court's, from month 4, every 6 months |
| Lost by | nothing | debt | debt | debt | debt, the Mandate |
| Goals | population 150; 10 houses at level 2 | population 300; treasury 1,500; 15 houses at level 3 | population 500; Culture 25; 1 festival held | 3 floods without a breach; population 800; Prosperity 30 | trade income 1,000 a year; 3 requests fulfilled; Mandate 30 |
| Distinctions (proposed) | never short of rice; within 24 months | never in debt; 20 houses at level 3 | no house lost; Culture 40 | never breached; 10 houses at level 5 | within 48 months; trade income 1,500 a year |

No mission has a time limit: they teach. A mission's labour order (messages.md's `labour` block) is added only if the balance pass needs one.

### 5. Teaching: mission events

campaigns.md's missions teach the camera, roads and how a house upgrades, and the briefing's "New in this mission" list alone won't. A mission gets a short list of `events` (Q7): each an `id`, a trigger (`start`, `month: N`, `built: <tile>`, `population: N`, `goal_met: <index>`), a `Messages` key, an optional place (a cell, a building kind, a City book page) and whether it opens a popup (the M11 event popup) or is a log line. They're checked once a simulated second and each fires once; the ids fired are saved in `Simulation` (`CityMissionEvents`, save v26). Examples for I-1: at the start, "Lay a road from the river track to the plain" with the spawn point as its place; once a house stands, "Houses grow when a well and a market reach them"; at population 50, "Open the City book to see what your houses need". I-2's "The first tax caravan leaves for the capital" is its story beat. `missions.events` reports them and `missions.fire id=...` sets one off.

### 6. Trade in I-5

I-5's city is Chợ Đèo, and Đê Sơn is I-4's city by then. Đê Sơn stays a partner (Q9): the player's delta city sells the highland market wood and bricks over the road `cho_deo_de_son`, opened for gold, and the Clan camps trade over the open hill track. A partner may then name a mission's city (its world map position comes from the mission's `city`), shown as the player's on the map. The court's requests come from Hoa Thành. The bootstrap check (Phase 1) counts what the open partners sell.

### 7. Scenarios and the tests that lean on Campaign I

- **A mission scenario per mission** (`mission_1.jsonl` to `mission_5.jsonl`), run headless in CI (Q12: `--headless --render-api Wgpu` on lavapipe, its frames drawn as fast as they go, an exception to the rule that CI runs scenarios in a window): it starts the mission with `session.start_mission`, builds a sensible city through the player's paths (`world.place`, `world.road`, `world.place_area`), with costs and the mission's risks on, fast-forwards, checks the goals met and the debrief opened, and prints the game months it took (`goals.state`'s `months_elapsed`) as a balance signal. It proves the mission can be won through the game's own rules; it isn't the balance's proof (Q13).
- **`campaign.complete`**: a new command that finishes the mission being played as if its goals were met (the debrief opens; the profile records it), so the scenarios that walk the campaign's screens (`ui_intermission`, `ui_world_map`, `ui_story`, `ui_hud`) stop depending on a map that meets its own goals. They move to it in Phase 0, before the missions change, and each mission phase then only updates their counts ("Missions 3 of 3" becomes 5).
- **No extraction**: once Campaign I's maps are map files, the scenarios that play it no longer need the sample saves extracted. The hidden test campaigns keep theirs.
- **The presets' users**: the tests and `ui_snapshot.jsonl` move to the debug maps' ids, hb-ctl's help, the drive-game skill, the web smoke test and AGENTS.md to `--map NAME` and `session.load_map`.

### 8. Ending the slice

With mission 5 as Campaign I's last step for now, finishing it finishes the campaign: I-B plays on the debrief's Continue, then the campaign-complete stele, and Campaign II is reached ("coming soon"). When missions 6 to 10 land, a profile that finished Campaign I with five steps resumes at step 6: `CampaignRecord::finished` is worked out again on load from the steps finished (Q11).

## Phases

### Phase 0: Map files, the presets moved to them, and the campaign's test hooks (large)

- [x] The map file format (`crate::map`, [design §1](#1-maps-as-data-files)): its serde types, the varint run grids, `map::export` and `map::build_tile_map`.
- [x] `MissionMap::Map`, `MapSource::Map`, `LoadMapSetting::Map`, loaded from `assets/maps/` through the asset file system (desktop and web); a map that fails to resolve is a `LoadFailure`, as a save that fails to load is, and leaves the session as it was.
- [x] Automation and the command line: `map.export`, `session.load_map`, `session.maps`, `--map NAME`; the developer editor's Save menu: Map, Load Map, Map Name, Export Map.
- [x] The debug presets exported to `assets/maps/debug/`, with their cheats; every user moved to them; `debug/preset_maps.rs`, `session.load_preset`, `session.list_presets` and `--map preset:N` gone.
- [x] Tests (`tests/map_files.rs`): every map builds with every object placed, round trips through export and `to_json`, builds the same twice, keeps stock, heights and spawn points, and a bad file says why; the grid codec's unit tests.
- [x] Measure (below).
- [x] `campaign.complete`; `ui_intermission` finishes mission 2 with it.
- [ ] The web: the web smoke test loads a debug map and starts Campaign I's mission 1 on its map file. Written; not run locally (no Playwright here): CI's web job runs it.

Notes (2026-12-08):
- **The presets** were exported by building each with the old code and writing it out (a test, since deleted), each checked to build back the same file. They're 0.4 to 1.2 KB each; their ids follow their content (`debug/hamlet` was preset 2, `debug/lumberyard_trees` 7, `debug/crossroads_houses` 13, ...).
- **The placeholder missions moved to map files early**: their sample saves exported to `assets/maps/dragon_legacy/placeholder_1` to `_3` (`tiny_island`, 256 × 256, 53 MB as a save, is 9 KB; the 64 × 64 map 11 KB; the 96 × 96 20 KB, most of it the grass's random variations), so Campaign I starts on the web now. A map doesn't keep a save's gold or workers, so placeholder mission 2's map no longer meets its goals on Begin: `ui_intermission` finishes it with `campaign.complete`, and its debrief reads the gold and workers as not met. `fail_loads` fails a map's load too (`messages.jsonl`). The hidden test campaigns stay on the sample saves.
- **Starting stock goes straight into a store's slots** (`StorageSlots::receive_resources`): a store refuses deliveries until it's staffed, and a new map's stores aren't yet. The placeholder maps were exported again from a build, so their files hold the shores the game works out now (the sample saves kept older ones).
- **No walkers or camera** in the format: walkers come and go, and the bird is the ambient effects'. A camera's starting place can be added when a mission needs one.
- **Measured**: an hour of game time (`time.fast_forward sim_secs=3600`, 216,000 steps) took 3.9 s in a release build, headless, on `test_map_128x128`'s small city (with event popups off, which would pause it); a city of 800 will take longer, still well inside a CI job.

### Phase 1: Mission rules (medium)

- [x] `MissionDef::unlocks` and `BuildingAvailability` from the campaign's steps up to the mission; the palette leaves out what's locked, and greys out a sector with nothing offered; `TilePlacementErrReason::Locked`, `RoadSegmentError::Locked` and their toast; the `unlock_all` cheat; `campaign::unlock_problems` checks the names. Tests in `tests/campaign.rs`.
- [x] Mission events ([design §5](#5-teaching-mission-events), Q7): `MissionDef::events`, `CampaignProgress::events_fired` (save v26, `v25_to_v26.py`, the sample saves migrated), the triggers, the messages and popups, `missions.events` and `missions.fire`. Tests: each trigger, once only, kept by a save, a new mission starting with none fired, the checks.
- [ ] A mission's `labour` block, if Phase 6 asks for one.
- [x] The bootstrap check (`campaign::bootstrap::problems`, logged once the tile sets load and tested on the shipped campaigns).

Notes (2026-12-08):
- **A sector with nothing offered was greyed out, not hidden** (the design said hidden): the sector column was built at fixed places, and greying kept its layout; the grids hide their locked buildings as planned. Phase 6 hid it after all, at the user's request (below).
- **A variant offers its choice point's unlocks too**, and a step after a choice point offers both sites' missions', whichever was played.
- **Locked placements are refused in play and by automation alike**, not in the developer editor, so a mission scenario can only build what the mission offers (`unlock_all` lifts it).
- **The fired events live with the campaign's progress** (`CampaignProgress`), not the simulation: they belong to the mission, which the session already saves, and a new mission's start empties them. That still changed the save layout: v26.
- **Mission events are checked every 30 frames**, not each simulated second: cheap triggers, read from the world's stats and the tile map. A Start event fires under the briefing: its line goes to the log, and its popup waits until the briefing closes.
- **The bootstrap check** doesn't look at the land (trees for a lumberyard, water for a clay pit, rocks for a quarry): the map's author sees to those.

### Phase 2: Houses and buildings (medium)

- [x] The house ladder of [design §3](#3-the-house-ladder) in `assets/configs/buildings/configs.json` (Q6, the large well at level 4); the City book's Population page and the inspector follow it from the configs.
- [x] Consumption per calendar month (Q8): `consumption_rates` in units per resident per month, read with `SimConfigs::seconds_per_month`; `seconds_per_day` gone.
- [x] The communal hall (Q5): a Culture service with no patron (Culture's `communal_halls` driver in Đại Long's ratings, a need of levels 4 and 5), its art from the Blender pipeline (`faith.build_communal_hall`, `catalog/buildings_daiLong.json`) and its HUD glyph from ui-art (`palette_glyphs.communal_hall`); `building.<realm>.communal_hall` names it.
- [x] Bring the scenarios and tests that count house levels or consumption up to date.

Notes (2026-12-08):
- **The ladder as built** (levels as the player reads them): 1, nothing; 2, a well and a market with one food; 3, a well and a market with rice, fish or meat, and pottery; 4, a large well, a market, a shrine or temple, a communal hall and an apothecary, with the same goods; 5, those and a temple, a hospital and a tax office. Wine, the police station, the theatre, the university and the garden left the ladder for missions 6 on.
- **The communal hall is 3 × 3** (briefly 2 × 2; the user kept the design's size, 2026-12-08): a hall at the back of a courtyard with an incense urn, a half-moon pond behind a spirit screen and banner poles; 1 or 2 workers, an effect radius of 14, a road, 12 gold and 4 wood (Civic). It's Đại Long's art in every realm, named the sala in Kambara's words and the zayat in Tampadesa's (the house levels are every realm's, so their houses need one too until their campaigns give them their own). Culture's caps already summed to 100: the schools' driver went from 15 to 5 to make room for the halls' 10 (the university comes after mission 5).
- **Consumption keeps its pace**: the rates were divided by ten (a 600-second "day" was ten 60-second months), so houses eat exactly as before; a house's carried debt is still capped at the old day's worth, ten months'. The balance pass (Phase 6) tunes the rates.

### Phase 3: I-1 and I-2 (large)

- [x] I-1's map (Q2): the flood plain, the river along an edge, the road entry and the spawn point; `assets/maps/dragon_legacy/river_gift.json`. A draft for the user to refine in the editor.
- [x] I-1 in `campaigns.json`: its name "The River's Gift", map, unlocks, rules, goals, distinctions and events; its text reviewed against the map (Q15).
- [x] `mission_1.jsonl`: plays it to victory.
- [x] I-2's map (`dragon_legacy/fish_and_clay`): the coast, the river mouth, the village, the storage yard and its stock; I-2's data and text; `mission_2.jsonl`.
- [x] The placeholders' missions 1 and 2 gone; the scenarios' and tests' counts updated.

Notes (2026-12-08):
- **The maps are drafts** for the user's review (Q2): drawn by a script (the map format written directly: terrain, the river, groves, a few boulders), built in the game and exported again so their shores and junctions are the game's. I-1, 64 × 64: the river along the plain's north side (the screen's upper right), a dirt track along its bank from the map's edge (the settlers' spawn point) to the landing, where a granary holds the seed rice (60, the briefing's), groves in the far corners, open plain between. I-2, 80 × 80: the sea along the south-west (upper left) and the river along the north (upper right) with a wooded far bank, meeting at the top; the river track from the map's edge to the village of Bến Gốm on the coast (six huts of two people on lots, a lane) and its storage yard with 8 wood and 8 bricks (the tax office's 4 and 4, and some over); a forest inland for the lumberyards; red dirt along the shore.
- **I-1**: 1,000 gold (it has no taxes: the tax office is I-2's), risks, favour, festivals and both failures off; its goals population 150 and 10 houses at level 2; distinctions never short of rice (the seed rice in the granary makes it possible before the first harvest) and within 24 months. Its events: the landing (a popup, after the briefing), the lots, a well, the market, a farmstead, the City book at 50 people. Its threats line was "Fire" while risks are off: now "Hunger, until the first harvest is in."
- **I-2**: 1,000 gold (800 ran the scenario into debt before the taxes came), lost to debt only; goals population 300, 1,500 gold and 15 houses at level 3; distinctions never in debt and 20 houses at level 3. Its events: the taxes (a popup), a wharf, a clay pit, a pottery kiln, the tax office, the Finances page at month 6 and the first tax caravan once the treasury goal is met (the plan's story beat).
- **The scenarios' months**: I-1 23 months, both distinctions earned; I-2 72, never in debt earned. They build sensibly, not optimally: I-1 three streets of lots, five wells, a market, two farmsteads with 70-odd fields; I-2 four streets, six wells, four wharves, three clay pits (one gives 2 clay a month), two kilns, four markets, two farmsteads, the tax office. Both are under 3 seconds headless in a release build. For the balance pass: I-1 is fast for an hour, I-2 slow; a clay pit, a wharf and a kiln each make 2 to 3 a month, so I-2 needs several of each, and houses hold 10 of a good each before the stores fill.
- **Houses shop for the next level a good at a time.** A house bought its next level's goods only when its market held them all at once (all or nothing), but a market's runner brings one good a trip, so with three goods (level 3's rice, fish and pottery) houses upgraded a handful in ten years. A house now buys what its market has of them at each visit and keeps it until it has the rest; it still shops only while it has room to upgrade. I-2 went from 5 houses at level 3 in 120 months to 15 in 72.
- **Mission events wait for their mission's map.** A Start event could fire between a mission's start and its session's switch, on the old session's log, which the switch empties: its popup was lost (Restart of the same mission in `ui_story`). `campaign::events::due` returns none while a mission start is pending.
- **`time.fast_forward stop_if_paused=true`** ends a run as a success when the simulation pauses (the debrief opening once the goals are met), its result saying `paused`: the mission scenarios fast-forward to victory with it.
- **Placeholder mission 3 offers I-1's and I-2's tiles only** (a campaign that lists unlocks offers what its steps list), so `ui_hud` and `ui_intermission`, which place other tiles in it, turn on `unlock_all`. `ui_intermission`, `ui_world_map`, `ui_story` and `ui_menus` close I-1's or I-2's start popup and finish I-1 with `campaign.complete` (its map no longer meets its goals); `campaign.complete` awards the distinctions not spoiled, so the stele carries I-1's two lines and I-2's never in debt, and the campaign-complete screen reads "Distinctions 3 of 4".
- **The mission scenarios run in CI** with the others, in a window under Xvfb for now (Phase 6 moves them headless, Q12).

### Phase 4: I-3 and I-4 (large)

- [x] I-3's map (`dragon_legacy/village_of_spirits`): the karst valley with raised ground and rocks, two villages of a few houses with their residents, and the starting stock; its data, text and `mission_3.jsonl` (a festival held, Culture 25).
- [x] I-4's map (`dragon_legacy/cinnabar_river`): the delta with the river through it and its flood reach; the `floods` block (the river's name, `river.cinnabar`, and its source); its data, text and `mission_4.jsonl` (three floods held back by dykes, Prosperity 30).
- [x] Đê Sơn becomes mission 4's city; the placeholder mission 3 gone.

Notes (2026-12-10):
- **The maps are drafts** for the user's review, as Phase 3's. I-3, 96 × 96: a valley floor at level 0 between two terraces at level 1, each reached by a three-wide ramp; karst towers three levels above their ground, crowned with boulders, bamboo and bushes; a lake and a pond on the floor; woods on both terraces. Its two villages: five huts by the lake with their shrine, a well and the old communal hall (the briefing's), and four huts up the southern terrace with a shrine and a well; eighteen people. The yard by the road in holds 24 wood, 28 bricks and 4 roof tiles (the temple's, and the fire watches' and builders' guilds' the risks call for at once: 12 wood and 8 bricks ran the scenario's town into fires and debt). I-4, 112 × 112: the Sông Son through the middle, five or six cells wide with two four-cell narrows for bridges, an oxbow pond on the south bank, woods, silt-red banks; the road in with a yard of 32 wood, 24 bricks and 8 roof tiles (the plan's "wood for sluice gates", and the dyke-side services).
- **I-3**: 1,500 gold and a wage of 3 a year (6 ran it into debt: its huts' workers draw wages but level-0 houses pay no tax), fires and collapses on, disease and favour off, festivals on, lost to debt; goals population 350 (500 was out of reach: the scenario's town peaks near 410), Culture 25, a festival held; distinctions no house lost and Culture 40. Three of Đại Long's four festivals take wine, which no mission up to I-5 makes, so its festival is the Mid-autumn lanterns (rice and pottery), and its event says so.
- **I-4**: 1,500 gold, every risk, favour, festivals and the floods on, lost to debt; goals three floods without a breach, population 200 (800 was out of reach on the south bank alone: the scenario's town, which doesn't bridge the river, settles near 230) and Prosperity 30; distinctions never breached and ten houses at level 5. The flood's source is named (a cell of the river), so the oxbow never floods.
- **Đê Son is mission 4's city and stays a trade partner**: a mission's city may now share the id of a realm city of its campaign's realm that the world file shows (not one the player has from the start): the world city stands until the mission is played, then the mission's city, the player's, its trade terms the file's still (Phase 5's partner naming a mission's city, needed here).
- **System changes (the user's call, 2026-12-10)**, from what the I-3 scenario found:
  - A patrol visits the buildings within two cells of the road cell it walks (a 5 × 5 square, at its own ground level), once per cell, where it visited only the building whose road-link cell it stood on: a house on the back row of two-deep lots had no visitor at all, so with risks on it burned and spread its fire; now fire watchers, builders, vendors and tax collectors reach it.
  - The patrols that keep risks down (fire watch, builders' guild, hospital) walk to the dead ends in their reach first, in a shuffled order: a patrol that only walked to its range's rim never went down a short side road, whose buildings collapsed after about thirty months.
  - A builder mends the dyke cells within two cells of his walk, not only the one he stands on, so a road beside a dyke keeps it up.
  - A market's runner, with goods it has the same room for, goes round them by the calendar instead of always fetching the first (rice): with the back rows served, rice drained between trips and fish never came.
  - `world.place wait_frames=N` tries again while a walker stands in the footprint, for scenarios placing in a living town.
- **The scenarios' months**: I-1 18, I-2 84 (lots one row deep now: with the back rows served, I-2's two-deep blocks kept 150 huts that ate the food the upgrading houses needed), I-3 32, I-4 30. What they had to do to win is balance input for Phase 6: lots one row deep with room behind for the houses to grow; roads looped or patrolled (side roads are walked by the risk patrols only); fire watches and builders' guilds from the first month, at the kilns and the farms; a granary close to the markets, set to Get from the farms'; markets paused before a festival so the pottery gathers in the yards (they take every pot), the lanterns held during month 9 once the harvest is in (at its start the granaries are empty); the brick maker paused once the yards hold bricks, so the clay goes to pottery; a builders' guild on a road two cells inside the dyke; shrines to the Water Lord, whose displeasure brings the severe floods. Four farmsteads feed about 400 people; a wharf makes about 2 fish a month.

### Phase 5: I-5 and I-B (medium to large)

- [x] A partner naming a mission's city ([design §6](#6-trade-in-i-5), Q9): its position and name from the mission's `city`, shown as the player's.
- [x] I-5's map: the pass with raised ground and ramps, the forest, the ore, the caravans' entries; its `trade` block (the Clan camps open, Đê Sơn closed), the court's request schedule, its data, text and `mission_5.jsonl` (a route opened, imports, three requests met, the Mandate 30).
- [x] Chợ Đèo becomes mission 5's city; I-B's trigger plays (no longer pending), then the campaign-complete stele ([design §8](#8-ending-the-slice)); `CampaignRecord::finished` worked out again on load (Q11).

Notes (2026-12-10):
- **A partner naming a mission's city** came with Phase 4 (Đê Son, mission 4's city and I-5's partner). Chợ Đèo was the world file's realm city of the same id, so mission 5's `city` takes it over the same way: the world city until the mission is played, then the player's.
- **The map is a draft** for the user's review, as the others'. I-5, 96 × 96: a pass running west to east, its floor at level 0 between terraces at level 1 and highlands at level 2 on both sides, reached by three-wide ramps (two up each terrace, one up each highland); the track along the floor from the Clan camps' edge (west, their caravans' entry) to Đê Son's (east, its entry and the settlers' spawn point); woods on the high ground; ore outcrops (boulders) at the cliffs' feet and on the terraces; a pond on the floor and a tarn by the track's eastern end for the potters' clay. By the track: a storage yard with 16 wood, 8 bricks and 4 roof tiles, and the market's granary with 60 rice. The design's "little: imports bring the rest" grew the rice and the roof tiles: without food until the first harvest (month 9), half the huts fell sick, and with no roof tiles there's no hospital, without which an outbreak runs until its house is empty (the scenario's town fell from 120 people to 20).
- **I-5**: 1,500 gold, every risk, favour and festivals on, lost to debt and the Mandate (no `failure` block); its unlocks the mine and the paved road; its partners the Clan camps (open: they buy rice and pottery, sell wood and metal) and Đê Son (400 gold to open: buys wood and metal, sells bricks and roof tiles); the court's requests from Hoa Thành, wood (month 4, 20), pottery (12, 10 within 9 months since Phase 6), metal (16), bricks (22) and rice (28), the others each within 6 months, a failed one asked again for more; goals trade income 1,000 a year, 3 requests met and the Mandate 30; distinctions within 48 months and trade income 1,500 a year. Its events: the market (a popup, the world map), the limits (month 2), the court (month 3, the Goods page), the mine, the Mandate (population 100, the Ratings page) and the pottery request (month 9, month 10 since Phase 6: pause a market to let the pots gather; it replaced a line on the requests goal met, which came with the debrief).
- **I-B plays after mission 5**, on its debrief's Continue, then the campaign-complete screen: five missions, ten distinctions, the stele's eleven lines fitting.
- **`Profile::refresh_finished`** works out each campaign's `finished` again from the steps finished when the profile loads (after the campaigns: `profile::initialize`), so a profile that finished Campaign I with four steps, or five once missions 6 to 10 land, resumes at the new one. Tested in `tests/realm_profile.rs`.
- **The scenario's months**: I-5 23 (its first distinction earned). It builds three streets of lots one row deep across the track with loops at their ends, three markets, four wells, four farmsteads with their fields, the granary, a second yard, lumberyards up two ramps, the mine by an outcrop, two clay pits, a kiln and a brick maker by the tarn, a shrine to each patron, a fire watch, a builders' guild, the tax office, then a hospital and two apothecaries; it sells the clans rice above 30 and buys their wood and metal at first, sends the court its wood (month 8), opens Đê Son's road and sells it wood and metal above what the town keeps, and sends the metal (month 17) and the bricks (month 23). For the balance pass: the Mandate ends at exactly 30 (requests 18, fair taxes 10, favour and festivals the rest), so a tuning that lowers it needs the fourth request; the pottery request fails (the markets take every pot), and a failed request costs half again what a met one gives; a caravan carries 32 a visit, so the clans' four-monthly caravans earn at most about 580 a year and the trade income goal needs Đê Son's road; huts that can't grow never buy food and fall sick, so a hospital is a must with disease on.

### Phase 6: Balance, the web and the docs (medium to large)

- [ ] The user's playtest, from start to finish once the five missions are built (Q13); each tuning goes into the configs with a note here (costs, rates, the goals' numbers, starting gold and stock, floods, trade, requests, festivals, risks, favour), and the mission scenarios follow it.
  - **First notes (2026-12-11, I-3 played for an hour).** The home menu's Campaign went straight to I-3: the profile had missions 1 and 2 finished from before M13 (progress is kept by index, Q14). Pottery never gathered for the Mid-autumn lanterns, for three reasons the save showed (`world.stats`'s new `by_place`): each house kept up to 15 pots (its level's `stock_capacity`) while a family of 12 uses a quarter of one a month, so 109 houses held 157 of the city's 179; the yards were full of wood (237 of 256 places), so the kilns held their pots; and 75 people looked for work while 3 buildings went short (the labour reach, below). Changes: a house buys pottery and wine only up to three months' use, at least 2 (`HouseConfig::stock_months`, `min_stock_units`; food still fills its cupboard, `food_stock_months` 0: capping it at 3, 6, 12 or 24 months slowed or lost one scenario or another, their results swinging on small changes); a festival's costs are taken as it's planned and given back if it's cancelled or not held (granaries and yards first, then markets, then houses, the rest lost with a Warning; save v27); the palette hides a sector with nothing offered and the tiles a mission doesn't offer (it was built before a loaded save's mission was known, so it showed every building greyed), and the roads' tile picks the dirt road at once while it's the only road; the garden left I-3's unlocks (desirability comes with missions 6 on); the top bar's ratings shrink as a whole on a narrow window, the stats squeezing first; the Overview's Needs attention scrolls (`UiScrollFrame`). Tried and left: faster clay pits and kilns (12 or 20 seconds) filled the yards' slots with clay and made the scenarios' results swing; a labour reach of 60 road cells in place of 20 employed more people and lost I-4 to its wages. The I-2 scenario gained a third farmstead (its rice ran short once more houses held pottery), and the I-3 scenario's comment says why it still pauses its markets. The scenarios' months after the changes: I-1 18, I-2 86, I-3 32, I-4 30, I-5 23 (with the settings tried along the way I-2 took anywhere from 47 to 95: these months are a rough guide).
  - **Open for the user**: whether a yard should cap how many of its slots one good takes, so the lumberyards can't fill it.
  - **The labour reach (2026-12-11).** 20 road cells stranded a quarter whose road runs far from the jobs (I-3's lakeside clay pits and builders' guild got no one while 141 looked for work). The five scenarios at 20, 40 and 60, each on three seeds: at 40 or 60 with the old allocation (each sector filled to its maximum before the next got anyone), a town short of workers gave food and industry every worker and its services none (I-5 at month 8: the fire watch, builders' guild and tax office empty where 20 had left them 5), so fires, collapses and no taxes: I-3 at 60 in debt twice over (its tax office burnt down), I-5 burnt out. The allocation now gives every building its minimum first, in priority order, then the rest in priority order (`labour::allocate`). With that, 40 and 60 give the same results on I-3 to I-5 (their maps lie within 40): I-3 32 months on every seed with no job unfilled (8 to 15 at 20), I-4 32 to 54 months where 20 lost one seed of three; I-1 doesn't change, I-2 swings with the seed as before (39 to 74). The reach is 40 (60 gains nothing and costs a longer road search per workplace a pass). Wages stay at 6 (I-5's at 3): no run went into debt, since every mission has more people than jobs, so a longer reach adds few paid workers; the one debt was a tax office burnt down. I-5's scenario now waits for the hospital's bricks (the mine takes workers the brick maker had at 20). I-5 stays fragile on other seeds (2 of 5 pass): its Mandate goal of 30 is about what fair taxes (10) and favour (20) give, so each court request left to fail (pottery: three markets hold 10 pots each, the one kiln can't also gather the court's 15; rice: the scenario doesn't send it) tips it under, and a failed request is asked again for more. Next for the balance: I-5's pottery request or its Mandate goal, or a market's buffer of each good.
  - **I-5's pottery request (2026-12-11).** The court asked for 15 pots at month 10 within 6 months, and the scenario let it fail (three markets hold 10 pots each and the one kiln shares its clay with the brick maker), so the Mandate (fair taxes 10, favour 20, requests) fell to 27 or below: a failed request costs 9 against a met one's 6, and it's asked again for more each time it fails (on two seeds of five the pottery and rice requests failed fifteen times over, the Mandate at 3 to 7). Now it asks for 10 pots at month 12 within 9 months, and the advice to pause a market comes at month 10. The scenario does what that advice says: it pauses its three markets once the request opens, sends the pots once the yards hold 10, and opens the markets again (the yards held them within the months on every seed), then sends the metal; it no longer sends the bricks, since the goals are met first. The Mandate goal stays at 30: with three requests met it ends at 43 to 45, and 25 met it no sooner (trade income, about 1,000 a year by month 19 to 21, is the last goal met); at 30 it still asks for normal taxes, the patrons' favour and no request left to fail. The scenario also waits for the apothecaries' 4 bricks. I-5 now wins on five seeds of five, in 19 to 21 months (24 before, and lost on three). A failed request asked again without end was still harsh (below).
  - **The court asks again once (2026-12-12).** A failed court request was asked again for 1.25 times the amount each time it failed, without end: I-5 played sending no request failed 16 or 17 times, up to 63 wood. Now the court asks again once (`RatingRules::ask_again_limit`, 1) and lets the request go when that fails too ("It will not ask for it again"), so each request costs at most two failures. I-5 on three seeds, sending nothing: 10 failures in place of 16 or 17; sending the wood and metal only: 8 in place of 10. Either way the requests driver reaches its floor (−30) by month 20 or so and the Mandate 0 (fair taxes 10 and favour 20 are all that hold it up), so the court recalls the governor at month 47 to 50: a player who ignores three of the court's five requests is recalled, the cap or not. The driver's floor decides that, not the cap: at −20 ignoring the court alone would leave the Mandate at 10, recalled only with harsh taxes or neglected patrons besides (not changed; the user's call). The scenario, which meets three, is unchanged (21 months).
- [ ] The five mission scenarios in CI, headless (Q12), the months each takes recorded here.
- [ ] The web: all five missions start and save on the web build; the web smoke test plays mission 1's first minutes.
- [ ] known-issues.md: the "M13 writes..." notes resolved or moved on to missions 6 to 10; AGENTS.md: map files, unlocks, mission events, the commands, the scenarios; the roadmap: M13 done, Phase 1 done.

## Risks

- **Content is design work.** Maps, text and balance decide whether the missions are any good, and drafts made by automation can look artificial. The user's review of the maps and the playtest after all five are built are on the critical path (Q2, Q13); a problem found then may reach back into several missions.
- **Balance across systems tuned alone.** Every system's numbers so far are first guesses (known-issues lists them), and the five missions are the first time they meet. Expect several passes, and changes that ripple back into earlier missions.
- **CI time.** Five scenarios of an hour of game time each. Headless, frames aren't held to a display, so they run as fast as the simulation and lavapipe draw (Q12); Phase 0 measures it.
- **Breaking the tests.** Replacing Campaign I's missions breaks ten scenarios and four test files, and the new ladder breaks those that count house levels. Phase 0 moves the campaign walk-throughs to `campaign.complete` first, and each phase updates the rest as it lands.
- **Old saves and profiles.** A save names its mission by its campaign's id and the mission's index, so a save of a placeholder mission loads after Phase 3 as the new mission with the old map, and a profile's finished missions carry over by index (Q14).
- **Map files drifting from the editor.** Built through the Spawner and `refresh_cached_tile_visuals`, a map must look as it did when exported. The round-trip test guards it, and every new placement rule (a wall's tier, a field's farmstead) must be rebuilt the same way.
- **Web load time.** Map files are preloaded with the other assets, the debug maps too; the compact grids keep each to kilobytes. Phase 0 measures them.
- **Moving the presets.** Some thirty tests and a scenario build preset maps; each must build the same map from its file, or tests that count cells, paths and walkers drift. The exported maps are checked against the presets before the code goes.

## Open decisions

**Q1. Mission maps: saves, or map files?**
*Decided (2026-12-08): map files in `assets/maps/`, built into a fresh session ([design §1](#1-maps-as-data-files)); the debug presets become map files too, and their code path goes; the format compact first.* They load on the web, they're small and survive save-version bumps. String hashes in place of names were considered: the names sit once in a palette and the grids refer to them by index, which is smaller than a hash, so hashes aren't used.

**Q2. Who makes the maps?**
*Default: Claude drafts each one by automation from campaigns.md (terrain, river, heights, forests, ore, the starting buildings), shows screenshots, and the user refines it in the developer editor and exports it; the committed file is the source.* Alternatives: the user draws them from the start, or Claude alone.

**Q3. Locked buildings: hidden or greyed out?**
*Default: hidden,* and a sector with nothing offered is hidden too, so I-1's palette shows a handful of buildings. The alternative, greyed out with "Not available in this mission" (the palette's tooltip today), shows what's coming but crowds the first missions.

**Q4. When does the lumberyard come?**
*Default: in I-2, beside the clay pit,* so wood and bricks are both made locally from I-2 on, and I-5's "timber and mining" teaches the mine and imported timber. The alternative, campaigns.md's I-5, needs every wooden building of I-2 to I-4 paid from starting stock.

**Q5. The communal hall.**
*Default: a new building in I-3,* a Culture service with no patron that houses need at level 4 beside the shrine, as the story asks. The alternative leaves it to the briefing's text and the shrine stands for it.

**Q6. The house ladder.**
*Default: reshaped to the campaign's order ([design §3](#3-the-house-ladder)),* the goals counting from 1 as now, campaigns.md's "level 1" and "level 2" read as the first and second upgrades (2 and 3). The alternative keeps the ladder and changes the goals and what each mission brings around it.

**Q7. Teaching with mission events.**
*Default: yes, a short data list per mission ([design §5](#5-teaching-mission-events), save v26),* messages and popups on simple triggers. The alternative is the briefing's list and the City book's warnings only, which leaves I-1's "camera and roads" untaught.

**Q8. Consumption per calendar month.**
*Default: yes, in Phase 2 with the ladder,* as game-time.md and goods.md left it to M13. The alternative keeps the 600-second unit and tunes its numbers.

**Q9. Đê Sơn in I-5.**
*Default: it stays a partner as the player's own delta city,* selling the highland market wood and bricks. The alternative trades with the Clan camps and a new realm city only.

**Q10. How the early missions can be lost.**
*Default: I-1 can't be lost; I-2 to I-4 by debt; I-5 by debt and the Mandate* (ratings.md Q9). No time limits.

**Q11. After mission 5.**
*Default: the campaign ends there for now* (I-B, then the campaign-complete stele, Campaign II "coming soon"), and a profile that finished it resumes at mission 6 once missions 6 to 10 exist. The alternative holds the campaign-complete screen back and shows a "to be continued" note.

**Q12. The mission scenarios in CI.**
*Decided (2026-12-08): each plays its mission to victory through the player's paths, with costs and the mission's risks on, headless in CI with no frame time cap,* which keeps them fast enough.

**Q13. Balance sign-off.**
*Decided (2026-12-08): Claude builds all five missions first, then the user playtests them from start to finish;* a mission is done when it takes about an hour (45 to 75 minutes) and nothing stalls it. The scenarios' months taken are a guide only.

**Q14. Old saves and profiles of the placeholder missions.**
*Default: accepted:* they load as the new missions by index, so the known-issues note says to start Campaign I afresh, and `profile.reset` does it. The alternative records a mission id in the save header and refuses a save whose mission changed.

**Q15. The missions' text.**
*Default: Claude drafts what's missing* (the names, I-4's and I-5's briefings, lead-ins, lists, threats and stele lines, the distinctions' lines and the mission events), in the style of I-1 to I-3's and story.md, and the user edits it.
