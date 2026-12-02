# Monuments and guilds

**Status (2026-12-02): done. Phase 0 (the data, the state, the goal and save v25), Phase 1 (the monument on the map), Phase 2 (deliveries, stone and the quarry), Phase 3 (guilds and specialists), Phase 4 (finishing, ratings, goals and the UI) and Phase 5 (the Imperial Citadel and the docs). The open decisions take their defaults (the user's go-ahead, 2026-12-02).** This plan adds heritage monuments (GDD 5.15): large projects placed on a chosen site and built stage by stage, each stage taking materials the storage yards deliver and work from specialists the guilds send, drawn growing on the map, and giving the city lasting bonuses once finished. It is milestone MG of the roadmap's Phase 2 ([roadmap](roadmap.md#phase-2-outline)), after defence (D). It covers Campaign I's two monuments, the Temple of Learning (mission 7, four stages) and the Imperial Citadel (mission 10, five stages), and the carpenters' and masons' guilds that build them ([campaigns.md](../design/campaigns.md), I-7 and I-10). Kambara's and Tampadesa's monuments and guilds (sculptors, stone carvers, gilders) come with their campaigns, as data on what this plan builds.

## How to resume this work

- Work through the [phases](#phases) in order. Tick the checkboxes and add dated notes as tasks land.
- The [open decisions](#open-decisions) each have a default. Proceed with the default unless the user has decided otherwise.
- Follow [AGENTS.md](../../AGENTS.md): keep both targets compiling, run `cargo test --workspace` and the scenarios, keep the simulation deterministic (the simulation's RNG only, a fixed order), and bump the save version with a migration script when the saved layout changes.

## Goals

1. A mission offers a monument, and the player places it once, on open ground (or on the favourable site the mission marks), paying a small fee in gold. It starts as a laid-out site.
2. A monument is built in stages, in order. Each stage needs its materials delivered to the site and a number of days' work from each kind of specialist it names.
3. The storage yards deliver the materials: their runners carry loads from storage to the site, as they carry goods between stores today. Nothing is taken from storage at placement (GDD 5.1.1).
4. Guilds (a carpenters' guild and a masons' guild for Campaign I) are buildings staffed from the labour pool that send their specialists to the site to work. Specialists are walkers: the player sees them walk there and work.
5. The monument grows on the map stage by stage, with scaffolding over the stage being built.
6. A finished stage, and the finished monument, matter: messages and a popup, lasting rating bonuses (Culture and Legitimacy), the patrons' favour, a stele line and the monument's place on the world map. A mission's goal can ask for the monument complete, or for certain stages (`MonumentComplete`).
7. The player follows it all on the City book's Heritage page (its Monument tab, empty today), in the monument's inspector panel and in the HUD's goals.
8. Everything is data: a monument's stages, materials, work, bonuses and art, a guild's specialty, so the later realms add theirs without code.

## What exists today

- **Construction sites** (M3, [construction.md](construction.md), `building/construction.rs`): a placed building pays its gold and materials at once and is a `ConstructionSite` on a timer (`ConstructionTier`: Instant, Decorative, Basic, Civic, Grand), drawn as `scaffold_NxN` by stage. Nothing is delivered to a site and no workers build it. The GDD keeps monuments out of this: their materials are delivered and their work is done by specialists.
- **Deliveries:** producers' runners deliver goods to the nearest store that takes them (`UnitTaskDeliverToStorage`); a store's runner carries goods to another store or fetches from one by its orders (M11, `StorageBuilding::runner`, `runner_load` 8, `storage_reach` 40 road cells); markets', garrisons' and dockers' runners fetch from stores (`UnitTaskFetchFromStorage`). There's no errand that carries goods to a building that isn't a store.
- **The builders' guild** (`BuildingKind::BuildersGuild`, M6): a service whose patrol resets collapse risk and mends walls and dykes. It isn't a monument guild, and stays as it is.
- **Labour** (M11): workers handed out city-wide by sector priority; a building's sector comes from its tile's `TileSector`.
- **Goals and the stele** (M9): `MissionGoal` has no monument goal (GDD 7's `MonumentComplete { id, stage }` is planned); a mission's stele line and its distinctions' lines are carved on the stele (`campaign::stele`).
- **Ratings** (M9): per-realm driver files (`assets/configs/game/ratings/<realm>.json`); no monument driver. The GDD names finished monuments under Culture and Legitimacy.
- **The City book's Heritage page:** its Monument tab is an empty card waiting for this (`menu/dialog/city_book/heritage.rs`). The mockups draw only the Festivals tab, so the Monument tab has no mockup.
- **The world map:** `CityKind::Monument` markers exist (Campaigns II's and III's files list Suryagiri and the Gilded Stupa as the player's), and the minimap has a `Monument` landmark icon. Campaign I's file has no Temple of Learning or Citadel yet.
- **Goods:** wood, bricks, roof tiles and metal exist; there's no stone, lacquer or gold leaf.
- **Defence:** raiders go for stores, granaries, the tax office, the palace (a war party) and houses; the citadel (`BuildingKind::Citadel`) and governor's palace count for the city falling. Neither knows monuments.
- **Art:** the Blender pipeline renders buildings up to 4 × 4 (the largest houses); nothing has stages of its own beyond the shared scaffolds.

## Design

### 1. Monument data

One file per realm, `assets/configs/game/monuments/<realm>.json` (`monuments::MonumentConfigs`, [monuments/config.rs](../../crates/game/src/monuments/config.rs), loaded at boot after the campaigns and faith and checked), as faith's and ratings' are:

```json
{
  "specialties": [{ "id": "carpenters" }, { "id": "masons" }],
  "monuments": [{
    "id": "temple_of_learning",
    "fee": 400,
    "stages": [
      { "id": "gate",
        "materials": { "Wood": 40, "Bricks": 30, "RoofTiles": 20 },
        "work": { "carpenters": 120, "masons": 60 } },
      { "id": "courtyards", "...": "..." },
      { "id": "hall", "...": "..." },
      { "id": "stele_garden", "...": "..." }
    ],
    "bonuses": { "culture": 10, "legitimacy": 6, "per_stage": { "culture": 2 }, "favour": { "patron": "all", "amount": 15 } }
  }]
}
```

- A monument's id is unique across every realm's file, so a mission and a goal name it alone. Its tile (Phase 1), its world map city (Phase 4) and a specialty's unit (Phase 3) join the file with the phases that use them.
- `work` is in specialist-days (a specialist working one calendar day on the site does one), by specialty id. Specialties are data too, so a realm adds sculptors or gilders without code.
- Names are keys worked out from the ids, as faith's are: a monument's `monument.<id>` and each stage's `monument.<id>.<stage>` (Realm), a specialty's `specialty.<realm>.<id>` (Realm), the stele line `monument.<id>.stele` (Story). `MonumentConfigs::validate` checks the ids (an id in two realms' files too), the goods (single goods, not gold, at most `MAX_CONSTRUCTION_MATERIALS` a stage, none at 0), each stage needing materials or work, the specialties, the bonuses (0 or more; favour to a patron of the realm's faith file, or `all`), and, against the campaigns (`campaign_problems`), each mission's `monuments` block (a monument of its realm, once, a site that's a rectangle) and every `MonumentComplete` goal or distinction (a monument its mission offers, a stage it has); `missing_text_keys` the strings.

### 2. The monument on the map

- A monument is a building (`BuildingKind::Monument`: a new archetype or a service with no workers, Phase 1 decides; its progress is `sim::CityMonuments`'s) on one tile def per monument: its footprint (the Temple of Learning 6 × 6, the Citadel larger, Q6), a variation per stage (`stage_0` the laid-out ground to `stage_N` finished), and no workers of its own.
- **Placing:** the build palette's Culture grid offers the monuments the game allows (Q12: a mission's `monuments` block names them; a custom game none, at first). Each is placed once a game, paying its fee (its tile's gold cost) only. A mission may mark a favourable site (Q7): a rectangle of cells, highlighted while the monument is picked; elsewhere is refused (`monuments::placement_refusal`).
- **Its state** (saved, Phase 0): `sim::CityMonuments` ([sim/monuments.rs](../../crates/game/src/sim/monuments.rs), `SimContext::monuments()`), by the monument's id, as the garrisons' militia are kept in `CityDefence` by their building's cell: the monuments the mission offers (`MissionMonumentDef`, with its site), and for each placed one (`MonumentState`) its building's cell, the month it was placed and per stage (`MonumentStage`) the materials delivered (saved by good name), the work done per specialty and the month it was finished. The stages finished are the first ones with a month. A load fits each monument's stages to its def (`sync_on_load`). The specialists on site are runtime, from their tasks (Phase 3).
- **Drawing:** its tile's variation is its stages finished, `stage_<n>`, and each variation's sprite shows the next stage under way in scaffolding (Q6), so the renderer draws it as any building; it needed only to stop culling a large footprint whose base cell is off the screen (Phase 1's notes).
- It isn't a construction site in M3's sense: it's operational from placement for deliveries and work, provides no service, holds no goods but its stage's materials, doesn't burn or collapse, and raiders don't go for it (Q8).

### 3. Materials: deliveries from the storage yards

- A stage's materials must all be on site before its specialists start work (Q2). The next stage's materials may be delivered while the current one is built, so the two overlap.
- **Who carries them** (Q1): each staffed storage yard and granary within `storage_reach` of the site sends its runner, when it has no Empty or Get errand to run, with a load (`runner_load`) of a good the current or next stage still needs, the nearest store first. A new task, `UnitTaskDeliverToBuilding` (a sibling of `UnitTaskDeliverToStorage` that unloads into a monument's stage stock), takes it there. The goods leave storage as the load is taken, as any runner's do.
- **Undo, demolish:** undoing a placement with nothing delivered refunds the fee; demolishing a monument (it asks first) gives nothing back (Q11).

### 4. Guilds and specialists

- **A guild** is a building of a new kind, `BuildingKind::Guild`, one per specialty (`carpenters_guild`, `masons_guild` for Campaign I), a 2 × 2 service with 4 to 8 workers in the Infrastructure sector (Q5) whose config names its `specialty` and `specialists` (how many it sends at most, 4, scaled by its staffing).
- **Specialists** are walkers (`UnitConfigKey` per specialty: `Carpenter`, `Mason`; Blender art in eight directions). While a monument within the guild's reach has work of its specialty in a stage whose materials are on site, the guild sends its specialists there (`UnitTaskBuildMonument`): each walks to a free work spot on the site's edge, works a shift (`shift_days`, 5 calendar days) adding a specialist-day a day to his specialty's work, then walks home and rests before going again (Q4). The guild's panel lists them; the site's lists who's at work.
- A stage finishes once every specialty's work is done; the next stage starts at once if its materials are there, or waits for them.
- Specialists are the city's walkers: raiders can kill them, as any other (defence Q16: a resident and a worker lost).
- `instant_construction` finishes a stage once its materials are on site; a custom game's fast construction scales the work needed (Q15).

### 5. Finishing: bonuses, goals, the stele, the world map

- **Each stage finished:** a message at the monument (`MessageKind::Construction`), its `per_stage` bonuses.
- **The monument finished:** an event popup (its picture, the stages, the bonuses), the `bonuses`: rating drivers (a `monuments` driver in Culture and in each realm's fourth rating, reading the finished monuments' and stages' points, `DriverKind::Monuments`), a one-off favour for its patrons (`favour`), its `stele_line` carved after the mission's (as a distinction's), and its world map marker (`world_map.city`: a `CityKind::Monument` city of the campaign's file, shown as the player's once the profile records it finished).
- **Goals:** `MissionGoal::MonumentComplete { id, stage }` (`stage` absent: every stage), read from the world stats (`WorldStats::monuments`); its goal line names the monument and the stage ("Temple of Learning: 3 of 4 stages"). A distinction can name it too (`{"Goal": ...}`).

### 6. Goods: stone and the quarry

- **Stone** (`ResourceKind::Stone`, a raw material in the storage yards), from a **quarry** (a producer in the Industry grid, 2 × 2, 4 to 8 workers) that stands beside rock outcrops (Q9: a rock prop or rubble within 2 cells, a tile def's `requires_rocks`). Thạch Lâm's karst valley (I-7's map B) has them; An Lạc (map A) imports stone or timber, as campaigns.md says.
- Lacquer and gold leaf, the GDD's other monument materials, wait for the silk chain and Tampadesa's gilders: Campaign I's monuments take wood, bricks, roof tiles, stone and metal.

### 7. The UI

- **The Heritage page's Monument tab** (no mockup; the City book's style): the monument's name and site, its stages as a row of steps (done, under way, to come), the stage under way's materials (delivered of needed, a meter each) and work by specialty (done of needed, specialists at work now), what's still short and why ("No masons' guild in reach", "Stone: none in storage"), and the bonuses to come. Without a monument it says what the mission offers, or that it offers none.
- **The inspector:** a monument's panel (its stage, materials and work, as the tab, and its specialists at work), a guild's (its specialists out and where), a specialist's (his guild, his shift).
- **The HUD's goals** show the monument goal's line; the minimap draws the monument as a landmark (`LandmarkKind::Monument`) and the Sectors lens colours it as Culture.
- **Messages:** a stage finished (a log line), waiting for materials or specialists for a month (a Warning, once), the monument finished (an event popup).

### 8. Art (Blender)

- The Temple of Learning in four cumulative stages (gate; courtyards; the hall; the stele garden), each a variation of its tile, plus `stage_0`, the laid-out ground; the Imperial Citadel in five (walls and moat, the gates, the flag tower, the throne hall, the gardens) and its `stage_0`.
- The carpenters' and masons' guilds, the quarry, the carpenter and mason walkers in eight directions with a working animation, and the palette glyphs (ui-art) for the guilds, the quarry and the two monuments.
- The monument scaffold overlay for the stage under way, drawn per stage over its part of the footprint, or one large scaffold (Q6).

## Phases

### Phase 0: Data, state and saves (medium)

- [x] `monuments::MonumentConfigs` and Đại Long's file with the Temple of Learning and the Imperial Citadel (placeholder numbers), its checks, the Realm and Story keys.
- [x] `ResourceKind::Stone` (goods plan's steps: no save bump), its group and storage.
- [x] The monuments' state (`sim::CityMonuments`); the mission's `monuments` block (which monuments, an optional site); `MissionGoal::MonumentComplete`; `WorldStats::monuments`.
- [x] Save v25 and its migration script; the sample saves migrated.
- [x] `monuments.state` and `monuments.set` (the stages finished, a stage's delivered materials and work); a hidden test campaign `test_monument` on a sample map, with the Temple of Learning and a `MonumentComplete` goal.
- [x] Tests (`tests/monuments.rs`): the file and its checks, the goal, the state's save round trip.

Notes (2026-12-02):
- **Deviation: no `MonumentBuilding` archetype's state, and no new building kinds yet.** A monument's progress lives in `sim::CityMonuments` by its id (above), not on its building, so the goal, the ratings and automation read it whether or not anything stands on the map, and Phase 0 is testable without placing one. `BuildingKind::Monument` comes with Phase 1, which decides whether the building is a new archetype or a service with no workers (as the gatehouse and river stakes are), and `Guild` with Phase 3.
- **Data:** names are keys worked out from the ids (§1), not keys named in the file; a stage has no description key. The file has no `tile`, `world_map` or specialty `unit` yet: each comes with the phase that uses it, so nothing in it goes unchecked.
- **The goal:** `MissionGoal::MonumentComplete { id, stage }` (`stage` optional, left out of its JSON when absent); its target is `stage`, else the monument's stage count (`monuments::stage_count`, from the configs); what it has, the monument's stages finished (`WorldStats::monuments`, `CityMonuments::tally`); its line "Temple of Learning: stages built". A goal's stage 0 is its own problem (`MissionGoal::problem`); the rest is `MonumentConfigs::campaign_problems`'s.
- **The game's start:** a mission's start offers its `monuments` (`campaign::active_mission_monuments`, `CityMonuments::start`); a custom game offers none (Q12); a new map's state is empty. Monuments already on a mission's map would keep their progress.
- **Automation:** `monuments.state` (the offer with each monument's stages, the realm's specialties, those placed and their stages' progress) and `monuments.set id=... [finished=N] [stage=<id>] [delivered={...}] [work={...}]` on a placed monument; until Phase 1 places one, the scenario checks the offer and the goal only.
- **Stone:** a raw material (`ResourceKind::Stone`, between weapons and gold), in the storage yards. Its quarry is Phase 2's.
- **The test campaign:** `test_monument`, after `test_defence`, on the 64 × 64 sample map, offering the Temple of Learning on the site [24, 24] to [39, 39] (Phase 1 checks it's open ground) with debt and Legitimacy failure off, so a long build can't lose it. It founds Phù Sa, as the other test campaigns do (the world map's test wants every mission to found a city).
- **Stone and an old test:** the construction materials' unit test used "Stone" as a name that isn't a good; it uses "Marble" now.
- **Verified:** `cargo test -p game --test monuments` (8 tests), `monuments.jsonl` headless (30 steps: the briefing's goal line, `monuments.state`, `goals.state`, a save and load, a new map), the save smoke test over the migrated saves, and the workspace's tests and both clippy runs.

### Phase 1: The monument on the map (medium to large)

- [x] `BuildingKind::Monument` and its building; the monument's `tile` in its realm's file, checked against the tile sets.
- [x] Placing it from the Culture grid, once a game, its fee, the favourable site and its refusal; undo and demolish.
- [x] Drawing it by its stage, the scaffold over the stage under way; footprints over 4 × 4 checked in the renderer (sorting, culling, picking, the minimap).
- [x] Blender art: the Temple of Learning's five variations and the scaffold; the palette glyph.
- [x] Tests and scenario: placing, the site refusal, the variation following the stage set by command.

Notes (2026-12-02):
- **The building:** a service with no workers (as the gatehouse and the river stakes are), `BuildingKind::Monument`, not a new archetype (Q6's "Phase 1 decides"): its progress is `CityMonuments`'s, so it needs nothing an archetype would hold. Every monument shares the kind, so services may now have a config per tile: `BuildingKind::per_tile_configs` (Monument; Phase 3 adds Guild), whose configs are found by the building's tile (`BuildingConfigs::find_service_config_for_tile`), also when a save loads (`ServiceBuilding::post_load`), the kind's lookup keeping the first. A monument's tile is `Instant` (no M3 construction site) and has no `risks` block, so it can't burn or collapse (Q8).
- **Its data:** `MonumentDef::tile` names it; its tile's gold `cost` is the fee (Phase 0's `fee` is gone, so it isn't written twice), and its variations must be `stage_0` to `stage_N`. The monuments now load after the tile sets (in the game and the tests) to check it. The Imperial Citadel is out of Đại Long's file until Phase 5 brings its tile (its strings stay).
- **Placing it** (`monuments::placement_refusal`, `on_placed`, `on_cleared`, `show_stage`): refused where the game doesn't offer it, where it stands already, or with its footprint off its site; placed, it's recorded with its cell and month and shows `stage_0`. Cleared (demolished, or its placement undone), its record goes: undo gives the fee back, demolishing nothing (Q11), and redo places it afresh, its progress gone. The palette's Culture grid lists it only in a game that offers it (`is_offered`), disabled with "Already built" once placed; while it's picked its site's cells are highlighted (terrain `Highlighted` flags, `TilePlacement::show_monument_site`, taken off when it's dropped or placed) and the preview is invalid where it's refused.
- **Art:** `hbgen/recipes/monuments.py` (after Hanoi's Temple of Literature: the gate on the front right face, the courtyards' walls, lawns and trees, the great hall at the back with its side halls, the stele garden's pond and stele houses and the pavilion over the cross wall's gate), five variations each showing the stages finished and the next in bamboo scaffolding, at 4 px per logical px (`catalog/monuments.json`): at 8 a stage's sprite would be 3072 px wide, most of an atlas page each; at 4 it's a 3 × 3 building's size, soft only from about zoom 5. Its own hipped roof (`_roof`): the Builder's pagoda roof has tips sized for a small building. The palette glyph is the mockup generator's (`palette_glyphs.py`: the hall's double roof over the wall and its three-arched gate), rendered by ui-art in each realm's carving.
- **The renderer:** nothing larger than 5 × 5 had been drawn. Sorting held up in the cases tried (walkers along each face, front and back; the building is low but for the hall). Culling didn't: a building was drawn only from its base cell, so close up, with that cell off the screen, the whole temple vanished. The objects pass now adds a building once from a blocker on the visible range when its base cell isn't (it could also hit the 4 × 4 houses at high zoom).
- **A fix on the way:** `TilePlacement::clear` asks whether the tile is a building before despawning it (it asked after, of a tile no longer valid).
- **Found, not fixed:** a unit in a footprint blocks placing a building, while the preview doesn't show it: the sample map's bird, paused over the site, made a click on a valid-looking preview do nothing. It's old (every building), more likely under a 6 × 6 footprint; in known-issues.
- **The test site:** [34, 24] to [41, 31], open ground beside the sample map's town (the first guess, [24, 24] to [39, 39], covered the town).
- **Two tests follow:** `construction`'s check that every building's footprint has a scaffold skips buildings placed finished (`Instant`: a monument is never an M3 site), and `defence`'s check that a kind's bit is free looks past the last kind (the monument took bit 33).
- **Verified:** `cargo test -p game --test monuments` (12 tests: Phase 1's four on the tile, placing once on the site, the stage shown, clearing and undo), the workspace's tests, both clippy runs, every scenario headless with determinism and record and replay, `monuments.jsonl` headless (77 steps), and by hand in a headless game through hb-ctl: the Culture grid, the site's highlight and the red preview off it, a click placing it, undo and redo, a save and load, demolishing it from its panel, walkers along its faces, and the close-up after the culling fix.

### Phase 2: Deliveries (medium)

- [x] `UnitTaskDeliverToBuilding`; storage yards' and granaries' runners carrying the current and next stage's materials, after their own errands.
- [x] The monument's panel: its stage, materials delivered of needed.
- [x] Stone and the quarry (its placement beside rocks, its art and glyph).
- [x] Tests and scenario: materials carried in from two yards, the next stage's delivered early, a quarry's stone reaching the site.

Notes (2026-12-02):
- **The task:** `UnitTaskDeliverToBuilding` ([unit/task/deliver_to_building.rs](../../crates/game/src/unit/task/deliver_to_building.rs)) walks a load to one building, has it visited, and brings back what it didn't take: home to its store (the store's callback takes it back in), or, with its store gone, to any store that takes it. A new task variant, last in `UnitTaskArchetype`, so no save bump. The deliver-to-storage task wasn't reused: it searches for any building that takes a good and would wander for ever with a load the monument no longer wants (demolished, or its stage set by hand).
- **The site's visit** (`monuments::visited_by`, from `Building::visited_by` for a `Monument`): it takes what the stage under way still needs of the load's good, then the next stage's (`MonumentState::receive`, `stages_taking_materials`, `still_needed`).
- **Who sends** (`monuments::delivery_for_store`, from `StorageBuilding::send_on_errand` after its Empty and Get errands): a staffed store whose runner is home sends a load (`runner_load`, 8) of the first material a monument within `storage_reach` of it along the roads still needs (the stage under way's first) that it holds, less what's already on its way (`monuments::in_transit`, read from the runners' tasks, so nothing is saved and nothing goes stale). Every store in reach sends what it holds; the nearest isn't preferred (a deviation: the loads on their way keep the total right, and a store farther off only walks longer). The store's panel and the runner's panel say where the load goes, or that it's brought back (`inspect::unit`).
- **The panel** (`inspect::building::read_monument`): "Monument · 6×6"; its status (Waiting for materials, Building once the stage's are all on site, Finished), the stage under way's materials and the next stage's as delivered of needed, its stages (built, under way, to come), its costs and Demolish. `monuments.state` reports each placed monument's loads `on_the_way`.
- **Stone and the quarry:** the quarry is a producer of the mine's kind (`BuildingKind::Mine`, as the clay pit is) on its own tile, `quarry`: 4 to 8 workers, a stone every 30 seconds into the storage yards. A tile def's `requires_rocks` (`TilePlacementErrReason::RequiresRocks`, `placement::is_near_rocks`, `ROCKS_REACH` 2) keeps it within two cells of rocks or rubble (Q9). Its art is the Blender pipeline's (`build_quarry` in `hbgen/recipes/monuments.py`, `catalog/monuments.json` at 8 px per logical px: a rock outcrop cut back in steps, cut blocks on pallets, a derrick and a tool shed) and its glyph the mockup generator's (`palette_glyphs.py`).
- **Verified:** `cargo test -p game --test monuments` (16 tests: Phase 2's two yards supplying the gate and the courtyards with nothing over-delivered, a load brought back when the temple is demolished on the way, a quarry only near rocks, and a quarry's stone reaching the site through a yard), `monuments.jsonl` headless (100 steps: the town's yard's bricks and roof tiles carried in, the panel's figures, a quarry beside rubble), and by hand in a headless game: the runners walking the loads to the site, the panel.

### Phase 3: Guilds and specialists (large)

- [x] `BuildingKind::Guild`, the guild buildings (carpenters', masons'), their configs, labour sector and art; the carpenter and mason walkers, each specialty's `unit` in the realm's file.
- [x] `UnitTaskBuildMonument`: sent while their specialty has work and the materials are on site; shifts, work spots, rest; a stage finishing and the next starting.
- [x] The guild's and specialist's panels; the monument's panel with work and who's at work.
- [x] Tests and scenario: a stage built by both guilds, a stage waiting for materials, a specialist killed in a raid.

Notes (2026-12-02):
- **The guilds:** `BuildingKind::Guild` (bit 34), a service with a config per tile like the monument (`BuildingKind::per_tile_configs` is now `Monument | Guild`): "Carpenters' Guild" (`carpenters_guild`) and "Masons' Guild" (`masons_guild`), 2 × 2, 4 to 8 workers, an `effect_radius` of 50 (their reach, from their road link to the monument's footprint), road access, fire and collapse risk, 30 gold with wood and bricks, in the Infrastructure sector (Q5) and the build palette's Infrastructure grid. Their art is the Blender pipeline's (`_guild_hall` and `build_carpenters_guild`, `build_masons_guild` in `hbgen/recipes/monuments.py`: a plastered hall at the back, its trade's yard in front: beams on trestles and a saw-horse, or cut blocks and a banker), their glyphs the mockup generator's.
- **Deviation: the specialty names its guild, not the guild its specialty.** Q3's "specialty in the data" lives in the realm's monuments file: a `SpecialtyDef` has its `id`, its `guild` (a Guild building's tile) and its `unit` (a unit config), checked once the tile sets are loaded (the guild's tile a Guild's, the unit known, a guild for one specialty only). The specialists a guild sends at most are `MonumentRules::specialists_per_guild` (4, `GameConfigs::sim.monuments`) for every guild, not a field of its config.
- **The specialists:** `UnitConfigKey::Carpenter` and `Mason`, whole Blender units (`hbgen/recipes/specialists.py`, at 8 px per logical px as the walkers): walk, idle and a work loop of 4 frames (the carpenter's adze swung at a beam, the mason's mallet on his chisel), five directions rendered and three mirrored. `UnitAnimSets::WORK_*` and `Unit::work_toward` play the work loop facing a cell.
- **Sending** (`monuments::step`, [monuments/guilds.rs](../../crates/game/src/monuments/guilds.rs), on each world step after the commands, beside the militia's): a ready guild (finished, staffed to its minimum, not paused, not burning) with fewer out than it may have (`specialists_per_guild` times its staffing, rounded, at least one) sends one more to the first monument in its reach, in the order they were placed, whose stage under way has its materials on site (Q2) and still needs its specialty's work (`has_work_for`). He goes to the free cell on the ring round the site's footprint nearest the guild's door that he has a way to (the ring's order breaking ties; a spot is no one else's). **Deviation:** they go out one at a time, each once the one before has left the door, rather than on a clock, so nothing is saved and the tests' steps (which don't run the calendar) send them as the game does.
- **The task** (`UnitTaskBuildMonument`, last in `UnitTaskArchetype`, so no save bump): Going (over open land and roads, eight ways, as the militia), Working at his spot, Returning to the guild's door, where he goes back in (despawned); he goes home once his shift is over or his specialty has no more work on the stage (it's finished, set by hand, or the monument is gone). **Deviation: a shift is `shift_days` 15 calendar days, not 5,** since a walk across town takes days of game time and a 5-day shift would be spent mostly walking; **and there's no rest** but the walk home and the wait at the door. Who's out is read from the units' tasks (`specialists_out`), as the loads on their way are, so the specialists on site are runtime state, kept by the saved units.
- **The work:** each step, a specialist at his spot adds the step's share of a calendar day (`seconds_per_month / days_per_month`, 2 seconds) to his specialty's work on the stage under way, up to what it needs, and plays his work facing the footprint. A stage whose materials and work are all in is finished that month (its month saved), the tile shows it (`show_stage`), and the next stage's work starts once its materials are on site. The `instant_construction` cheat finishes a stage as soon as its materials are on site (Q15); a custom game's fast construction scales nothing, since custom games offer no monuments (Q12).
- **Raids:** a specialist is one of the city's walkers, so raiders strike him down as any other (defence's Q16): `raids::walker_origin` reads his guild from his task (and a store's runner's from its delivery to a monument, missing from Phase 2), so his guild loses a worker and the house that gave it one a resident.
- **The panels:** the monument's status says Waiting for specialists once its stage's materials are in while no one's out to it, and a Work section lists the stage under way's work by trade ("112 of 120 days · 3 at work"); a guild's says it sends its trade to the monuments, and its specialists' section its trade, how many are out of how many it may have, at work, and the monument they work on; a specialist's says he's going to work on it, working on it with the days left of his shift, or going home. Realm names: "Carpenters' guild", "Masons' guild".
- **Automation:** `monuments.state` reports each placed monument's `specialists` (unit, specialty, guild, state, cell, spot) and `at_work` by specialty, and the `guilds` (cell, specialty, ready, reach, allowed, out, at_work).
- **Verified:** `cargo test -p game --test monuments` (21 tests: Phase 3's guilds' configs and specialties, both guilds building the gate with each specialist at his own spot, no more work than it needs, the panels and the specialists walking home; a stage waiting for its materials and a guild short of workers sending fewer, one at a time; a mason struck down taking a worker and a resident; the cheat skipping the work), `monuments.jsonl` headless (141 steps: the guilds placed and built in the test mission's town, staffed by the labour allocation, their specialists at work, the panels, a save while they work, the gate finished and the specialists going home).

### Phase 4: Finishing, ratings, goals and the UI (medium)

- [x] Stage and monument messages and the finished monument's popup; the `monuments` rating driver in each realm's files; favour; the stele line; the world map marker (a monument's `world_map` city in its realm's file; Campaign I's world file gains the Temple of Learning and the Citadel as monument cities).
- [x] The Heritage page's Monument tab; the HUD's goal line; the minimap landmark.
- [x] Tests and scenario: the test campaign's monument finished end to end (the goal met, the debrief, the stele line, the world map marker, the ratings).

Notes (2026-12-02):
- **Finishing** ([monuments/finishing.rs](../../crates/game/src/monuments/finishing.rs)): `monuments::step`'s `finish_stages` calls `on_stage_finished`, which queues a `MonumentNotice` (`sim::monuments`, runtime, `CityMonuments::take_notices`) and, for the last stage, raises the patrons' favour once (its bonuses' `favour`: every patron's for `all`; nothing while favour is off for the mission). `GameLoop::notify_monuments` posts them (`monuments::notice_message`): a stage finished is a Construction line at the monument ("The gate of the Temple of Learning is built: stage 1 of 4."), the monument finished a Construction message with its event popup (`messages::popups::monument`: its stages and how long they took, its Culture and fourth-rating points, the favour, the stele and the world map), and in a campaign mission it's recorded in the profile (`profile::on_monument_finished`). Stages set by automation (`monuments.set`) tell nothing and give no favour.
- **A month's wait** (§7's warning): each month's start (`monuments::on_new_month`, before the ratings) compares each unfinished monument's progress (stages, materials delivered, whole days of work: `MonumentState::progress_mark`) with the last month's start's; unchanged, it's a Warning once until it moves again, naming the first thing that holds it up. The watch is runtime (`CityMonuments`'s `watch`), so a loaded game looks for a month first.
- **What holds it up** (`monuments::holdups`, `Holdup`): the stage under way's materials short (how many, on their way, held in the storage yards and granaries), else each trade with work left and no one out for it, its guild none in the city, none in reach, still being built, paused or short of workers; nothing while a guild in reach is ready. The monument's panel lists them ("Holding it up"), the Monument tab too, and `monuments.state` reports each monument's `holdups` and `points`.
- **The ratings** (decision Q10): `DriverKind::Monuments { points }` (`culture` or `legitimacy`, `monuments::config::MonumentPoints`) sums each placed monument's `per_stage` points for each stage finished and its own once finished (`MonumentState::points`), lasting; offered only in a game that offers or has a monument. Each realm's Culture and fourth rating take it (max 10), the room taken from festivals' Culture (25 to 15) and, in the fourth, Đại Long's requests (30 to 25) and floods (24 to 19), Kambara's requests (25 to 20) and favour (45 to 40), Tampadesa's festivals (20 to 16) and favour (46 to 40). Its names: "Monuments", Kambara's "Prasats", Tampadesa's "Stupas". The Temple of Learning's bonuses are fitted to the cap: Culture 1 a stage and 6 more once finished, the Mandate 5, every patron's favour 15.
- **The stele:** a campaign record keeps the monuments finished (`CampaignRecord::monuments`, left out of the file while empty: no `PROFILE_VERSION` bump); `campaign::stele` carves each one's `monument.<id>.stele` after its mission's line and distinctions (`SteleLine::monument`) once the mission is finished. The debrief carves it with the mission's (it adds this game's finished monuments to its copy of the profile, as it does this play's distinctions); `profile.set` takes a record's `monuments` if a mission of the campaign offers them.
- **Deviation: the world map's link is on the city, not the monument.** A world city's `monument` (`WorldCityDef::monument`, a monument city, not `player`) is shown only once the profile records that monument finished in the campaign, then as the player's (`ConfigWorldMapProvider::cities`); `MonumentConfigs::world_map_problems` checks it names a monument. So the world map module owns the rule and a monument def needs no field. Campaign I's file gains the Temple of Learning (by Hoa Thành, west of it); **the Citadel's city comes with its data in Phase 5**, since its monument isn't in the file yet.
- **The Heritage page's Monument tab** ([city_book/monument.rs](../../crates/game/src/menu/dialog/city_book/monument.rs), no mockup): one card for the game's first monument offered (else the first placed): its name and the stage under way (or "Not placed yet", "Finished"), its stages as steps (built, under way, to come), the stage under way's materials and work by trade (with those at work), what holds it up, and what it gives with its points now; before it's placed, each stage's needs and how to build it; once finished, how long it took. Its canvas, `CityManagement/Heritage/Monument/monument`, records it all (`state`, `note`, `stages`, `materials`, `work`, `holdups`, `held_up`, `bonuses`, `points`). The book is built again when a monument is placed, a stage's materials are all in or a stage finishes (`monument::monuments_key`).
- **The HUD's goal line and the minimap landmark** needed nothing more: Phase 0's goal line reads "Temple of Learning: stages built" with what's built of the target (4 of 4 on the debrief), and Phase 1's tile has the `Monument` landmark in the Culture sector.
- **A fix on the way:** an event popup opened right after a full-screen dialog closed (the temple's, opened from its log line after the debrief) was laid out wrong: its kicker measured as the width egui had left, the debrief's whole screen, so the date beside it wrapped a letter a line and the lines and buttons were pushed out of sight. `UiRichText::natural_width` measures text unwrapped, and the popup's kicker takes its own width. `ui.layout_issues` didn't see it (the popup's contents scrolled).
- **Verified:** `cargo test -p game --test monuments` (26 tests: Phase 4's stage and monument notices with their texts and popup and the favour given once, the driver's points by stage and finished, a month's wait told once until it moves, what holds a stage up (materials, guilds none in the city, paused, short of workers), the stele's line and the world map's city from the profile, `profile.set`'s check), `monuments.jsonl` headless (202 steps: the gate's log line and its point of Culture, the holdups, the Monument tab under way, the temple finished by its masons, the debrief's stele with its line, the popup from the log, the ratings' 10 and 5, the goal met, the profile and the world map's city, the tab finished), the workspace's tests, both clippy runs, the ui-art and tile set checks, every scenario headless (`ui_intermission.jsonl`'s stele lines now report `monument`), determinism twice the same, record and replay of `ui_build` and `determinism`, and the save smoke test.

### Phase 5: The Imperial Citadel and the docs (medium)

- [x] The Citadel's five stages and their art; its larger footprint.
- [x] AGENTS.md, `.claude/rules/known-issues.md`, the roadmap's save table and this plan's notes.

Notes (2026-12-02):
- **The Imperial Citadel** (Đại Long's file): 8 × 8, its fee 600 (its tile's cost), five stages: the walls and moat (stone 60, bricks 60; masons 240, carpenters 40 days), the gates (bricks 40, wood 40, roof tiles 30; masons 120, carpenters 120), the flag tower (bricks 50, stone 30; masons 180), the throne hall (wood 80, roof tiles 60, stone 40, metal 20 for its gilding; carpenters 300, masons 150) and the gardens (stone 30, wood 20; masons 60, carpenters 60). Its bonuses lean on the fourth rating: the Mandate 1 a stage and 5 more once finished, Culture 4 once finished, every patron's favour 10; with the temple's in one city, the driver's caps (10 each) hold them (Campaign I's missions build one each, in different cities). First guesses for M13, as the temple's are. Its service config is a Monument's like the temple's, and Q13 holds: it's a monument, not the citadel or palace the city falls with.
- **Its art** (`build_imperial_citadel` in `hbgen/recipes/monuments.py`, `catalog/monuments.json`, at 4 px per logical px: a 2048 × 1068 sprite, a 4 × 4 house's at 8): after Thăng Long's Imperial Citadel. A square enclosure in a moat: brick ramparts with merlons and corner bastions, the moat's stone kerbs and a bridge at each gate; Đoan Môn on the front right face, five arches under a two-storey pavilion, and a three-arched side gate on the front left; the flag tower in the right corner (three brick tiers, an octagonal column, its lookout and a red flag); Kính Thiên at the back on two terraces with its dragon steps and a double roof with gilt finials; and the gardens (lawns, paved paths from the gates, a lotus pond, trees along the walls and a kiosk). Each of its six variations shows the stages finished and the next in scaffolding; `stage_0` has the moat dug, the walls a third up and the throne hall's terraces staked out. Its glyph is the mockup generator's (`palette_glyphs.py`: Đoan Môn's base and pavilion with the flag tower beside it), rendered by ui-art in each realm's carving, Đại Long's architecture in every realm as the temple's is.
- **The footprint:** nothing new was needed: Phase 1's culling (a building added once from a blocker on the visible range) draws it whole close up with its base cell off the screen, and the sort, picking and the minimap took it as they took the temple.
- **Its world map city:** Campaign I's file gains the Imperial Citadel (`monument: imperial_citadel`) by Phù Sa, where Campaign II's map puts Thăng Hà, the new capital; shown once the profile records it built.
- **The test campaign:** `test_monument` offers the citadel too, without a site, so the scenario places it from the Culture grid on open ground beyond the town; the Monument tab still shows the temple, the first offered.
- **Later (2026-12-02), for the developer editor:** the `instant_monuments` cheat places a monument finished (`MonumentState::build_all`: every stage's materials and work in, quietly) in any game, its offer and site set aside but still once a game; its fee is still charged, so on a new map's 100 gold `ignore_tile_cost` goes with it. The developer palette lists the monuments in a Monuments group of their own, each button drawn from its last (finished) variation. Tested by `test_the_instant_monuments_cheat` and the end of `monuments.jsonl` (249 steps).
- **Later (2026-12-03), larger footprints:** at the user's request each monument grew by two cells a side, the Temple of Learning to 8 × 8 and the Imperial Citadel to 10 × 10, to look more striking on the map. The models are unchanged: the recipe builds each on its old footprint (6 × 6, 8 × 8) and scales it evenly to the new one (`_scale_model`), so its walls, roofs and trees are a third and a quarter larger; the art may be redrawn for the new sizes after a look in the game. Still 4 px per logical px (the citadel's sprite 2560 × 1336). The test mission's site, [34, 24] to [41, 31], now fits the temple exactly, in one place. On the sample map the bird is over [40, 28] when `monuments.jsonl` places it, so the scenario takes the bird off the map first (a unit in a footprint refuses a placement, known-issues.md); that changes the simulation's random rolls, and an outbreak then emptied houses and left the carpenters' guild unstaffed, so the scenario turns risks off from the start (it did from Phase 4 before) and sets the treasury before placing the citadel. Verified: `cargo test -p game --test monuments` (29 tests, the sizes and the guilds' places moved) and `monuments.jsonl` headless (253 steps).
- **Verified:** `cargo test -p game --test monuments` (28 tests: Phase 5's citadel data, tile, variations, config and points, and placing it with no site, its 8 × 8 footprint and its stages shown; its world map city), `monuments.jsonl` headless (238 steps: the citadel offered, its glyph's tile in the Culture grid, placed by a click, its fee, its panel's "Monument · 8×8", stages 0, 3 and 5 on the map and close up, both monuments' points held at the driver's caps), the workspace's tests, both clippy runs, the ui-art and tile set checks, every scenario headless, determinism twice the same, record and replay of `ui_build` and `determinism`, and the save smoke test.

## Risks

- **Large footprints.** Nothing larger than 4 × 4 has been drawn yet. A 6 × 6 or 8 × 8 sprite sorted as one object may draw over walkers in front of it, as the dyke and the 4 × 4 houses already strain the sort; if it does, a monument draws as parts (Q6), which costs art and code.
- **Delivery traffic.** Every store's runner joining in could flood the roads near the site and starve the markets and the stores' own errands. Deliveries come after a store's own errands, and a site takes a limited number of loads on their way at once.
- **Balance.** A stage that takes too long stalls a mission; the numbers here are first guesses for M13 (or Phase 2's missions) to tune against the one-hour target.
- **Art volume.** Two monuments in nine stages, three buildings and two walkers in eight directions with working frames is the largest art batch since the defence.

## Open decisions

**Q1. Who carries the materials to the site?**
*Default: the storage yards' and granaries' runners, after their own errands* (Pharaoh's way). Alternatives: the monument's own porters (it would need workers), or materials taken from storage at once when each stage starts (simplest, but against GDD 5.1.1's "delivered over time").

**Q2. Must a stage's materials all be delivered before its work starts?**
*Default: yes,* with the next stage's delivered meanwhile. The alternative, work using materials as it goes, is closer to Pharaoh but harder to read on the panel.

**Q3. One guild building kind with a specialty from data, or a building kind per guild?**
*Default: one `Guild` kind, its specialty in its config,* so the later realms' guilds are data.

**Q4. How do specialists work?**
*Default: they walk to the site, work a shift of 5 days, walk home and rest,* each working a specialist-day a day. Alternative: they stay on site until the stage is done (less walking, less to see).

**Q5. Which labour sector are guilds in?**
*Default: Infrastructure,* with the builders' guild.

**Q6. How is a monument drawn?**
*Default: one tile with a variation per stage and one scaffold over the footprint,* falling back to parts if large footprints sort badly (Risks).

**Q7. Favourable sites (GDD 14's open question)?**
*Default: a mission may mark a site (a rectangle of cells) and the monument must stand in it;* no Feng Shui system scoring sites.

**Q8. Can a monument be damaged?**
*Default: no:* it doesn't burn or collapse, and raiders leave it alone (they can still kill its specialists).

**Q9. Where can a quarry stand?**
*Default: beside rock outcrops,* a rock prop or rubble within 2 cells.

**Q10. What do finished monuments give?**
*Default:* the `monuments` rating driver (Culture and the fourth rating), a one-off favour for its patrons, the stele line and the world map marker. Trade fame waits for relations (game Phase 2's diplomacy).

**Q11. Undo and demolishing?**
*Default:* undo refunds the fee while nothing's been delivered; demolishing asks first and gives nothing back.

**Q12. Where can monuments be built?**
*Default:* in a mission that names them, each once; not in custom games at first (a Custom Game option later).

**Q13. Does the finished Imperial Citadel count as the citadel when the city falls?**
*Default: no:* it's a monument; the citadel and palace buildings keep that role.

**Q14. Materials beyond Campaign I's?**
*Default:* stone now; lacquer and gold leaf with the silk chain and Tampadesa's gilders.

**Q15. Construction speed settings?**
*Default:* `instant_construction` finishes a stage once its materials are on site; a custom game's fast construction scales the work needed by its factor.
