# Technical roadmap

**Status (2026-11-27): Phase 1 in progress: M1, M3, M4, M5, M6, M7, M8, M9, M10, M11 and T done.** This is the top-level implementation plan. It turns the design in [docs/design/](../design/README.md) into milestones, puts them in order, and links to a detailed plan for each one. It was researched against `d0696fe` on `main`.

## How to use this file

- **One plan per milestone.** Each milestone gets its own plan in `docs/plans/` when work on it starts. That plan holds the detail and the checkboxes. This file keeps the order, the dependencies and the status.
- Plans written so far:
  - [game-time.md](game-time.md) (M1);
  - [construction.md](construction.md) (M3);
  - [placeholder-art.md](placeholder-art.md) (M2);
  - [terrain-height.md](terrain-height.md) (T);
  - [unit-movement.md](unit-movement.md) (U);
  - [minimap.md](minimap.md) (MM);
  - [realm-ui.md](realm-ui.md) (UI);
  - [city-risks.md](city-risks.md) (M6);
  - [finance.md](finance.md) (M4);
  - [goods.md](goods.md) (M5);
  - [seasons-floods.md](seasons-floods.md) (M7);
  - [faith.md](faith.md) (M8);
  - [ratings.md](ratings.md) (M9);
  - [messages.md](messages.md) (M11);
  - [trade.md](trade.md) (M10).
- When a milestone starts, finishes or changes scope, update its row in the [Phase 1 table](#phase-1-campaign-i-missions-15-the-vertical-slice) and its entry in the [save-version log](#save-version-log).
- Follow [AGENTS.md](../../AGENTS.md) throughout:
  - keep desktop and web compiling;
  - run `cargo test --workspace` and the scenarios;
  - follow the Saves workflow for every change to the save format;
  - route edits through `TilePlacement`, `SimCmds` and the `TileMap` setters;
  - list each new plan in AGENTS.md's Plans section.

## Phases

These follow [overview.md](../design/overview.md#development-phases).

| Phase | Result | Plans |
|---|---|---|
| **0. Prototype** | Done: engine, renderers, egui UI, saves, housing, services, production, walkers, a campaign framework, automation | [agent-automation.md](agent-automation.md), [egui-migration.md](egui-migration.md) |
| **1. Core city sim** | Campaign I, missions 1–5 playable from start to finish with placeholder art, on desktop and web | This file (M1–M13, T) |
| **2. Advanced systems** | All of Campaign I: elite housing, monuments and guilds, defence and attacks, diplomacy, story presentation in full | Outlined [below](#phase-2-outline) |
| **3. Kambara** | The realm layer as data, the Kambara art set, the water network (barays and canals), the lake's pulse, temple estates, rest houses. Campaign II | Later |
| **4. Tampadesa** | The merit economy, policies, two peoples, calling on allies. Campaign III and the epilogue | Later |
| **5. Polish and release** | Balance, difficulty, Custom Game, localisation, accessibility, performance, store pages | Later |

## Phase 1: Campaign I, missions 1–5 (the vertical slice)

**Goal:** a player can start the campaign, play missions 1–5 with their briefings, meet each mission's goals, and see the debrief. Every system those missions teach works (see [campaigns.md](../design/campaigns.md), mission I-1 to I-5, and the GDD).

**Done when:**
- missions 1–5 can be finished on desktop and on the web;
- every mission has a script scenario that plays it to victory (with time compressed by `time.fast_forward`), running in CI;
- all existing tests and scenarios pass.

| # | Milestone | Size | Depends on | Plan | Status |
|---|---|---|---|---|---|
| M1 | Game time and calendar | Small | — | [game-time.md](game-time.md) | Done (the hand check on macOS too, 2026-11-30) |
| M2 | Placeholder art pipeline | Medium | — (runs alongside) | [placeholder-art.md](placeholder-art.md) | In progress: the pipeline is done (Phases 0–2); recipes and the building set next |
| M3 | Building costs and construction | Medium to large | M1 | [construction.md](construction.md) | Done (fast build option waits for Custom Game) |
| M4 | Finance | Medium | M1 | [finance.md](finance.md) | Done (the tax level's and wage's effects on ratings, and the overdue debt's failure, come with M9) |
| M5 | Goods and production for missions I-1 to I-5 | Medium | M3 | [goods.md](goods.md) | Done (vegetables, house level 5 and month-based consumption rates deferred; see the plan) |
| M6 | City risks: fire, collapse and disease | Medium | M3, M1 | [city-risks.md](city-risks.md) | Done: risk state (save v7); fire, collapse, rubble; fire watch, builders' guild; disease and hospital dispatch (save v8); the Risk lens, the info panel's risk lines and the World Debug Risks tab |
| M7 | Seasons, floods and irrigation | Large | M1, M5 | [seasons-floods.md](seasons-floods.md) | Done: the floods' data and state (save v11); farmsteads with rice fields the player lays around them, replacing the rice farm, sown and reaped in harvests; the flood (its damage, the crops it takes, silt, the water drawn on the map, its messages, faith's flood events and the Flood lens); dykes drawn like roads, their wear and the builders who keep them, breaches and the `FloodsSurvived` goal; fertility, sluice gates (a dry-season harvest, the silt without the water) and the Fertility lens; irrigation as connected water (canals from the river or a gate's outlet, water flowing from field to field; Phase 6, at the user's request). Its balance is M13's |
| M8 | Faith and festivals | Medium | M1 | [faith.md](faith.md) | Done: data, state and save v10; the patrons' shrines and temples, picked from the palette's variation submenu; favour, the Patrons tab and the Faith lens; blessings and misfortunes; festivals and the festival square (floods' events came with M7 Phase 2; Culture and Legitimacy wait for M9) |
| M9 | Ratings, goals and failure | Medium | M4, M7, M8 | [ratings.md](ratings.md) | Done (2026-11-26: the ratings, their data, save v17; the HUD's rings and the City book's Ratings page; the rating, houses and time-limit goals, requests' Legitimacy and the court asking again, save v18; failure by debt, Legitimacy or time and the failure screen; distinctions on the debrief, the stele, the campaign-complete screen and the picker; custom games' goal sets, their short debrief and the Failure switch; the docs). No `Stockpile`: `Resource` counts what's in storage (Q6); the survival and monument goals wait for game Phase 2; the difficulty isn't applied yet (Q10, M13) |
| M10 | Trade v1 and court requests | Large | M1, M4, M5 | [trade.md](trade.md) | Done (2026-11-22: the data, the state, save v12; land routes, the trade limits dialog, caravans; docks, trade ships and their dockers, save v13; prices that move with trade and drift back; court requests and the `TradeIncome` and `RequestsFulfilled` goals, save v14; the docs). No trade post: caravans trade at the storage yards and granaries (Q1); docks and trade ships brought forward from Phase 2; the `TradeIncome` and `RequestsFulfilled` goals brought forward from M9 (Q10) |
| M11 | Messages and advisors | Medium to large | M9 (grows with each system) | [messages.md](messages.md) | Done (2026-11-27: typed messages with a priority, a place and a date, the HUD log's lines going there; event popups for floods, requests, blessings and misfortunes, outbreaks and the last failure warnings, with a Settings switch; labour priorities by sector handed out city-wide, Pause work, a store's Get and Empty runners, save v19; the City book's Labour and Food pages). Advisors as characters, attack warnings and scripted mission events come later (game Phase 2, M13) |
| M12 | Story presentation v1 | Small to medium | — | — | Briefing and stele debrief done with realm-ui Phase 3, the comic viewer (I-A and I-B as data) with Phase 4, I-B playing after mission 5 with M13 Phase 5; the other sequences wait for their missions |
| M13 | Missions I-1 to I-5: maps, configs, balance, scenarios | Large | All of the above | [missions-1-5.md](missions-1-5.md) | In progress (2026-12-08): Phase 0 (map files, the debug presets moved to them) and Phase 1 (unlocks, mission events, save v26, the bootstrap check) and Phase 2 (the house ladder, consumption per month, the communal hall) Phase 3 (I-1, The River's Gift, and I-2, Fish and Clay) and Phase 4 (I-3, The Village of Spirits, and I-4, Taming the Cinnabar River; patrols reaching two cells and walking side roads) and Phase 5 (I-5, The Mountain Market, I-B after it and the campaign-complete stele; a profile's finished campaigns worked out again on load) done; Phase 6 (the balance pass, the web, the docs) under way: the first playtest's notes (houses buy pottery for three months only, a festival's costs taken as it's planned, save v27, the palette hiding what a mission doesn't offer) |
| T | Terrain height | Medium to large | M3 (spike after) | [terrain-height.md](terrain-height.md) | Done (2026-11-23: the spike a go, at 32 px a level; Stage 1: the data, the editor's tools and save v15; Stage 2: the cliff, rim and ramp pieces from Blender, ramps two cells long; Stage 3: raised ground drawn; Stage 4: picking and placement follow heights; Stage 5: paths follow heights, ramps cost more; Stage 6: floods, irrigation and a farmstead's reach follow heights, save v16; the defence hooks came with D, 2026-11-30) |
| U | Eight-direction movement for off-road walkers | Medium | M3; art from M2 Phase 6 | [unit-movement.md](unit-movement.md) | Done (2026-11-27: the plan brought up to date with terrain height, the responders, caravans and ships; Phase 1, the directions and the animation fallback, Phase 2, eight-way searches over open land and ships keeping off the shore, Phase 3 (2026-11-28), even speed on diagonals and the corner rule as walkers go, and Phase 4 (2026-11-28), the ship's facings and the off-road walkers' diagonals from Blender beside their hand-made art, done) |
| MM | Minimap: painted relief, lenses and tools | Medium | — (lenses grow with M6, M7, M8) | [minimap.md](minimap.md) | Done (the Risk lens came with M6, the Faith lens with M8, the Flood lens with M7 Phase 2, the Fertility lens with M7 Phase 4) |
| UI | Realm UI: menus, world map, intermission, comics, HUD and city pages in each realm's style | Large | — (screens fill in with M4, M9, M10, M11, M12) | [realm-ui.md](realm-ui.md) | Phases 0–8 done (skins, main menus, world map, intermission and briefing, story comics, HUD, City book, old assets, the inspector's panels) |

Suggested order:
- **First:** M1 → M3 → M5, with M2 running alongside from the start.
- **Then, in parallel:** M4, M6 and M8.
- **Then:** M7, then M10, M9 and M11.
- **Last:** M13, with M12 slotted in anywhere.
- **Terrain height:** the T spike runs after M3, and Stages 1–4 come before M13 builds mission 5's map.
- **Minimap:** MM can run any time; its Risk, Faith, Flood and Fertility lenses come with M6, M8 and M7.
- **Realm UI:** UI's Phase 0 (skins, widgets, art pipeline) should land before M4, M9, M10, M11 and M12 build their screens, so they build them in the new style. Its later phases ship with today's data and leave hooks those milestones fill.
- **Eight-direction movement:** U runs after M3 and, ideally, before T's pathfinding stage (Stage 5), since both change the same step check. Its art waits on the Blender walker experiment (M2, placeholder-art Phase 6), with a fallback to existing directions until then.

### M1: Game time and calendar (small)

Plan: [game-time.md](game-time.md), which records the decisions (month length, where the settings come from, the event order).

**Problems today:**
- The only game-time unit is `SimConfigs::seconds_per_day = 600`, used only by house consumption.
- `Simulation::elapsed_secs` isn't saved.
- **Bug:** the world update's delta is multiplied by speed twice, so every building timer runs at speed squared (`sim/mod.rs:165–166`; `time_since_last_secs()` has already been scaled once when it's multiplied by `self.speed`). Every timer-driven system after this depends on the fix.

**Tasks:**
- Fix the speed-squared delta and add a regression test: building timers run at 1× and 2× speed for the same simulated span.
- Add `GameCalendar`, saved:
  - a game-time clock, with day, month and year, measured in game seconds;
  - the season, wet or dry, from a per-mission season table (start month, wet months);
  - the World Year plus the realm's era name, for display (see [world.md](../design/world.md#shared-timeline)).
- **Events:** `on_new_month`, `on_new_season` and `on_new_year`, broadcast to systems through the `GameSystem` trait.
- **HUD:** date and season in the top bar (`menu/in_game/bars.rs`).
- **Automation:** `sim.state` reports the date, and `wait.until` can wait for a date.
- Bump the save version: version 3, the calendar alone (M3 didn't land with it).

### M2: Placeholder art pipeline (medium, alongside)

See [placeholder-art.md](placeholder-art.md):
- move the Blender generator into the repo;
- fit its camera and anchor to the engine;
- add a catalog, a batch driver and `tile_set.json` syncing;
- write generic recipes and render the Phase 1 building set, scaffolds, rubble and the new terrain kinds.

Each later milestone adds its buildings to the catalog, when it needs them (see the conventions below).

### M3: Building costs and construction (medium to large)

See [construction.md](construction.md):
- material costs taken from a city-wide stock at placement;
- construction sites on a game-time timer, refunded in full when cancelled;
- house renovation and the downgrade grace period;
- scaffold rendering;
- save v3.

### M4: Finance (medium)

Plan: [finance.md](finance.md). It starts by putting all the city's gold in one signed treasury.

GDD 5.7: wages, tax rate, upkeep, yearly accounts and debt. Building on `GlobalTreasury` (`sim/resources.rs:739`), the tax collectors and the existing finances dialog (`menu/dialog/city_management/finances`):
- **Wages:** paid monthly per employed worker from the treasury, at a rate the player can set; wages affect Prosperity later.
- **Tax rate:** set by the player, scaling `HouseBuilding::generate_tax`.
- **Upkeep:** an optional monthly cost per building, from its config.
- **Yearly accounts:** income and spending by category, last year against this year, in the finances dialog.
- **Debt:** the treasury can go negative. Being in debt for a while sets a failure flag that M9 uses.
- **Tests:** a new `finance.rs` test.

### M5: Goods and production for missions I-1 to I-5 (medium)

Plan: [goods.md](goods.md). It starts by saving goods by name, so that adding a good later needs no save-version bump.

- **New `ResourceKind`s** that missions 1–5 use, such as roof tiles and vegetables (see GDD §8). `ResourceKind` is a `u32` bitflag with 10 bits used. Check how it serializes, because adding kinds may change the save format.
- **New producers:** a roof-tile kiln, plus any others the missions need. Config entries in `buildings/configs.json`, art from M2.
- **Rebalance storage capacity** (8 slots × 4 units today) against construction costs, and against the house goods needs for common levels 1–5.
- **Common house level 5**, if missions 1–5 need it.

### M6: City risks: fire, collapse and disease (medium)

See [city-risks.md](city-risks.md). GDD 5.9:
- **Risk build-up:** fire and collapse risk per building, from its config and age; it goes up each month and is reset by a patrol walker's visit.
- **New service buildings:** the fire watch and the builders' guild. Both reuse the `ServiceBuilding` patrol machinery (`unit/task/patrol.rs`).
- **Events:**
  - a fire spreads to neighbours and leaves rubble;
  - a collapse leaves rubble;
  - rubble is a tile that can be cleared.
- **Overlay:** a risk overlay.
- **Tests:** tests and a scenario.

- **Disease** (added 2026-11-10, at the user's request; city-risks.md Phase 4): a house's disease risk, an outbreak rolled against it, deaths until a hospital's medic cures it, and spread to the houses around it. M7's floods add disease risk ("disease after a flood").

(Crime comes in Phase 2, with unrest.)

### M7: Seasons, floods and irrigation (large)

GDD 5.10 and Đại Long's water layer (GDD §6):
- **Floodplain:** a floodplain terrain kind or flag and a per-cell fertility value, which floods raise.
- **Flood event:** once each wet season, the mission's flood profile (height and extent) floods unprotected floodplain cells. Buildings there are damaged or destroyed and fields are reset.
- **Dykes:** a linear building with junction variations, like roads (art from M2). Dykes block the flood. They can **breach** if under-maintained, which ties into M6's collapse.
- **Sluice gates:** let water into chosen paddies to irrigate them.
- **Farm yield** depends on fertility and irrigation; irrigation allows a second harvest.
- **Interaction with terrain height:** floods only reach cells below the flood level (terrain-height §9).
- **Goal type:** `SeasonsSurvived` (shared with M9).
- **Overlays:** flood risk and fertility.
- **As built** ([seasons-floods.md](seasons-floods.md)): on flat maps a flood's reach is a distance from the river; a dyke is a road-like terrain tile that builders keep up by walking it; fields are tiles the player lays around a farmstead; the goal is `FloodsSurvived`, the floods that breached no dyke. Irrigation (Phase 6, added 2026-11-20) is connected water: canals drawn like roads carry it from the river or a sluice gate's outlet, fields pass it on to the fields beside them, and a gate needs water across its dyke; an open canal carries the flood too.

### M8: Faith and festivals (medium)

GDD 5.11:
- **Patrons:** 3–5 per realm, defined as data (names fictionalised; see world.md). Shrines and temples are dedicated to a patron.
- **Favour** per patron rises with coverage and festivals, and fades with neglect.
- **Blessings and misfortunes** come from an event table, through the message system (M11).
- **Festivals:** a festival square building; hosting a festival costs gold and goods and raises Culture, favour and calm.
- **Đại Long:** the Mountain Lord and the Water Lord hook into the flood severity (M7).
- **UI:** the City book's Heritage page, Patrons and Festivals tabs (realm-ui.md Phase 6; mockup `city-heritage-<realm>.jpg`).

### M9: Ratings, goals and failure (medium)

See [ratings.md](ratings.md). GDD 5.17 and 7:
- **Ratings:** Prosperity, Culture, Security and Legitimacy (the Mandate), recomputed monthly, each with a breakdown of what drives it.
- **Goals:** extend `MissionGoal` (`campaign/config.rs`) with `Rating`, `HousesAtLevel`, `Stockpile`, `SurviveUntil` and `SurviveAttacks`. The last two are for Phase 2. The goals of the systems that came first came with them: `FloodsSurvived` (M7, for `SeasonsSurvived`), `FestivalsHeld` (M8), `TradeIncome` and `RequestsFulfilled` (M10).
- **Legitimacy from requests:** M10's request log (`CityTrade::request_log`) keeps each request met or failed with its `legitimacy` effect; the Mandate applies it, and "the court may ask for more" after a failure (GDD 5.14).
- **Failure conditions:** debt (M4: `Finance::is_debt_overdue`, at `FinanceConfigs::debt_limit_months`), Legitimacy near zero, and time limits. Fair taxes and wages feed Legitimacy and Prosperity from the tax level and wage M4 records.
- **Optional distinctions** for the stele.
- **Goals panel** in the HUD, live; a ratings dialog.
- **Tests:** extend `tests/campaign.rs`.
- **As built** ([ratings.md](ratings.md)): each rating is the sum of its drivers, read at each month's start from per-realm data files, events fading over a year (requests two); the goals added are `Rating` and `HousesAtLevel`, with `Resource` as `Stockpile` (what's in storage) and a mission time limit, while `SurviveUntil`, `SurviveAttacks` and `MonumentComplete` wait for game Phase 2; the ratings page is the City book's Ratings page; a mission's `failure` block turns debt's or Legitimacy's failure off; custom games got goal sets, a short debrief and a Failure switch, off by default.

### M10: Trade v1 and court requests (large)

GDD 5.12 and 5.14:
- **World map:** a mission-defined world map with partner cities and routes, set up in mission config; a world-map dialog.
- **Opening a route** costs gold.
- **Caravans:** buy and sell within limits set per good and per partner. A **caravan** walker comes from the map edge's entry point and trades at the storage yards and granaries, store by store, as in Pharaoh: there's no trade post (decided with the user, 2026-11-21).
- **Docks and ships:** river and sea partners trade only once the city has a dock; a trade ship sails in, moors there, and the dock's dockers carry its goods to and from the stores.
- **Imports** fill storage yards through deliveries; this is how construction materials are imported (GDD 5.1.1).
- **Prices** come from a per-partner table with simple supply and demand.
- **Court requests:** "deliver N goods within M months"; goods are sent from the stores (the Goods page's Send now). Fulfilling one raises Legitimacy, and failing one lowers it.
- **Scope:** mission I-5 needs only land routes. Docks and ships come in M10 too, at the user's request (2026-11-21), so later missions can trade by river and sea.

### M11: Messages and advisors (medium)

Done (2026-11-27): see [messages.md](messages.md). The message log is the HUD's three lines with their places, not a log panel (its Q11); a goal met opens the debrief, not a popup (Q3); automation reads `messages.state`.

- **Message log:** a typed message system with priorities, a log panel, and a popup for important events (floods, fires, requests, blessings, goals). A request opening (M10) gets the mockup's event popup (`event-kambara.jpg`: what's asked, what meeting it brings, what lateness costs), with a way to the Goods page.
- **Advisor screens:** labour, food, finance (M4) and ratings (M9), at a basic level.
- **Pause work:** the inspector's Pause work button (realm-ui Phase 8 adds it, disabled with a tooltip) stops a workplace and frees its workers: a flag saved on the building (a save-version bump). Hook the button up here, and give the inspector's workers note the sector's labour priority ("2 short · Industry is priority 2").
- **Storage orders:** the inspector's Get and Empty orders on a storage yard's or granary's goods (realm-ui Phase 8 adds them, disabled): Get sends its runners to fetch a good from other stores and producers; Empty takes in no more of the good and sends its runners to carry out what it holds to other stores. Saved per building. Accepting and refusing a good comes with Phase 8 itself.
- **Automation:** `messages.list` for scenarios.

### M12: Story presentation v1 (small to medium)

- **Briefing dialog:** a scroll with text, goals and an image, from mission config. Done with realm-ui Phase 3 (`MissionBriefing`).
- **Debrief:** stele lines added, then the stele shown. Done with realm-ui Phase 3 (the debrief and the campaign-complete stele).
- **Comic viewer:** a sequence of full-screen images with caption and dialogue text, from data. It's used for the I-A and I-B sequences ([story-script.md](../design/story-script.md)). Done with realm-ui Phase 4 (`StoryComic`, `assets/configs/story/`); I-B plays after mission 5 (M13 Phase 5), and I-C to I-E wait for their missions.
- **Text** lives in the localized strings (`assets/configs/ui/text/<language>.json`) or a new story file, ready for localisation later.

### M13: Missions I-1 to I-5 (large, content)

See [missions-1-5.md](missions-1-5.md).

- Build the five maps in the developer editor, as saves (`campaigns.json` `MissionMap::SaveGame`). Mission 5 uses terrain height if T has landed.
- **Starting conditions:** gold, a pre-placed storage yard with starting stock (bootstrap rule, GDD 5.1.1), the season table, the flood profile, world-map partners and the request schedule.
- **Unlocks per mission:** which buildings appear in the build menu (a new field in the mission config).
- **Balance** against the 1-hour target. House consumption rates are still per `seconds_per_day` (600 s), not per calendar month; move them to months here if retuning them (M5 left them as they were, [goods.md](goods.md)).
- **One scenario per mission** that plays it to victory with `time.fast_forward`, in CI.

### T: Terrain height (medium to large)

See [terrain-height.md](terrain-height.md):
- Stage 0, a go/no-go spike: done 2026-11-22, a go, at 32 px a level;
- then the data and saves (v15), the cliff and ramp pieces from Blender, rendering, picking and placement, pathfinding, and the floods' and farms' hooks (save v16): done 2026-11-23; the defence hooks (towers' range from high ground, raiders through ramps) came with D on 2026-11-30.

### U: Eight-direction movement for off-road walkers (medium)

See [unit-movement.md](unit-movement.md):
- searches over open land (settlers, harvesters, fire watchers and medics on a call, caravans, dogs and buffalo) go through 8 neighbours, without cutting corners, at costs of 10, 14 and 15 (a ramp) on every map;
- trade ships sail diagonally too, keeping off the shore where they can, with N, S and E facings from their Blender recipe;
- road walkers don't change;
- `UnitDirection` gets N, S, E and W, with a fallback to existing art;
- the new walk angles come from the Blender walker experiment, or by hand.

No save-version bump: the new enum variants go at the end, so old saves still load.

Done 2026-11-28: walkers off the road and ships move through eight neighbours at one speed every way, ships keep off the shore, and the off-road walkers' and the ship's diagonals are Blender art beside the hand-made directions (the plan's Q5: new units are Blender's in every direction).

### MM: Minimap (medium)

See [minimap.md](minimap.md):
- a painted base baked on the CPU, with buildings, roads and icons drawn as egui shapes on top;
- lenses (sectors and water first; risks, faith, floods and fertility with their milestones);
- tools: zoom, alerts, home, world map, collapse;
- realm styles as JSON, and a `minimap` block on tile defs for fields and landmarks.

No save-version bump: the minimap is rebuilt on load.


### UI: Realm UI (large)

See [realm-ui.md](realm-ui.md):
- skins per realm as data (9-slice panels, buttons, controls, fonts, colours), and a script that draws their placeholder art from the mockup generator;
- the main menus with a persistent profile (Continue, campaign progress, Custom Game);
- the world map, the intermission and briefing, the comic viewer;
- the HUD restyle (goals tracker, rating badges, message log) and the City book of management pages;
- Đại Long moves to the mockup style, and the prototype's UI sprites go.

No save-version bump: progress lives in a profile file in the user configs folder (`saves/user/profile.json`).

## Phase 2 outline

These get their own plans when Phase 2 begins:

- **Elite housing:** the second housing track and elite lots (GDD 5.2.1).
- **Monuments and guilds** (milestone MG, [monuments.md](monuments.md): drafted 2026-12-01, done 2026-12-02: the data, the state and save v25, the monument on the map, deliveries and the quarry, guilds and specialists, finishing, ratings, goals and the UI, and the Imperial Citadel): staged construction with materials delivered and guild workers; the Temple of Learning and the Imperial Citadel (GDD 5.15).
- **New walkers** (militia, raiders, caravans) use 8-way movement (U) and get all 8 directions of art from the start.
- **Defence and attacks** (milestone D, [defence.md](defence.md): planned 2026-11-28; done 2026-11-30: Phase 0, the data and save v20; Phase 1, walls and gatehouses; Phase 2, raids and raiders; Phase 3, towers, arrows and the watchtower, save v21; Phase 4, garrisons, fortresses, militia and weapons, save v22, done 2026-11-29; Phase 5, the ratings' defence drivers, the `SurviveAttacks` and `RaidsRepelled` goals, the city falling, the Defence lens and the panels, save v23, done 2026-11-30; Phase 6, bridges, moats, river stakes and naval raids, save v24, done 2026-11-30):
  - walls, gatehouses, moats, towers, watchtowers and fortresses with automatic militia, and the weapons workshop;
  - attacker AI, raids, warnings and damage (GDD 5.16);
  - plunder: losing a tax office to an attack takes gold from the city treasury (decided in [finance.md](finance.md));
  - uses terrain height for chokepoints.
- **Foreign partners on the world map;** gifts, relations and tribute (GDD 5.12 and 5.14). Docks and ships came into M10.
- **The silk chain;** Đại Long's signature goods.
- **Examinations and scholar-officials** (GDD §6).
- **Crime and unrest.** (Disease and the hospital's medics came early, with M6.)
- **Map choices** for missions 6–8 (two maps each).
- **Story presentation:** the remaining comics, in-mission story events, and the stele screen.
- **Missions I-6 to I-10.**

## Fixes the research turned up

These are bugs or gaps, each tied to the milestone that fixes it:

| Issue | Where | Fixed in |
|---|---|---|
| The world update's delta is multiplied by speed twice | `sim/mod.rs:165–166` | M1 (fixed, with the frame the step fires on, which it also left out) |
| `SimCmds` building spawns charge the tile cost through `Spawner` defaults | `sim/commands.rs:684`, `:851` | M3 Phase 0 (fixed) |
| Service access doesn't check that the service building is operational | `sim/context.rs:510` | Decided under construction.md Q2 |
| Undo refunds gold without updating `world.stats` | `undo_redo.rs`, `sim/resources.rs` | M3 Phase 1 (fixed) |
| Storage accessors see only the first slot holding a good, so walkers fetch at most 4 at a time; a granary reports room for goods it can't hold, and a runner taking wine there crashes | `building/storage.rs` | After M3 (fixed) |
| A market full of one good still asks for 0 of it; with nothing else in storage, its runner stays at a storage holding that good, taking nothing, and the market can't send another | `building/service.rs`, `unit/task/fetch.rs` | After M3 (fixed) |
| Demolishing a tax office throws away the gold it holds | `building/service.rs` | M4 Phase 0 (fixed: collectors pay into one city treasury) |
| Save and load failures are only logged (known-issues) | `session.rs` | Fixed 2026-11-30: a Warning and a popup over any dialog, in game or the home menu (`GameLoop::notify_file_failures`) |

## Save-version log

Bumps should be grouped where milestones land close together. Each bump needs a migration script, migrated sample saves and `--smoke-test-saves`.

| Version | Contents | Milestone | Status |
|---|---|---|---|
| 2 | Current | — | Shipped |
| 3 | Calendar | M1 | Done |
| 4 | Building construction state; house renovation timers | M3 | Done |
| 5 | Goods saved by name, not position | M5 | Done |
| 6 | One signed treasury (tax offices hold no gold); the yearly ledger, saved by category name; the finance rates and debt counter | M4 | Done |
| 7 | Fire and collapse risk per building; the city's risks switch | M6 | Done |
| 8 | Disease risk and outbreaks per house; the city's disease switch and death count; the fire watcher's task generalised to `UnitTaskRespond` | M6 | Done |
| 9 | A store's orders per good (refuse, accept, get, empty), set in the inspector | UI (realm-ui Phase 8) | Done |
| 10 | The city's faith: the realm, the patrons' favour, the festival plan and log, the effects under way (`sim.faith`) | M8 | Done |
| 11 | The river's floods and the land's fertility (`sim.floods`); a farmstead's fields on every producer (`fields`); old saves' rice farms turned into livestock farms | M7 | Done |
| 12 | The city's trade: its partners (the mission's entry for each), routes opened, limits, this year's amounts, price offsets and next arrivals; the court's requests and their log (`sim.trade`) | M10 | Done (Phase 0) |
| 13 | A dock's berth and dockers on its service building (`dock`, null for every other service) | M10 | Done (Phase 2) |
| 14 | The mission's request schedule (`sim.trade.scheduled`) and each request's Legitimacy and relations effects | M10 | Done (Phase 4) |
| 15 | Each cell's level and shape (`tile_map.elevation`, saved as runs) | T | Done (Stage 1) |
| 16 | The flood's level, the highest ground it rises over (`sim.floods.profile.flood_level`) | T | Done (Stage 6) |
| 17 | The four ratings, the failure switches and clocks, the distinctions out of reach (`sim.ratings`), and the months' disasters (`sim.risks.disasters`) | M9 | Done (Phase 0) |
| 18 | How many times the court has asked again for each request (`again` on `sim.trade`'s requests) | M9 | Done (Phase 2; Phases 3 to 5 needed no bump: a custom game's goal set and Failure switch are in the save header) |
| 19 | The sectors' labour order and the allocation's clock (`sim.labour`), each building's `paused` (its own worker timer gone), a store's runner and errand clock | M11 | Done (Phase 2) |
| 20 | The city's defence (`sim.defence`: random raids, raids scheduled, under way and logged, the walls' condition) and each unit's `health` | D | Done (Phase 0) |
| 21 | The towers' reload and tally and the arrows in flight (`sim.defence.towers`, `arrows`) | D | Done (Phase 3) |
| 22 | The garrisons' and fortresses' militia (`sim.defence.garrisons`: trained, out, training, tally) | D | Done (Phase 4) |
| 23 | The failure switches' `city_falls` (`sim.ratings.fails_on`: raiders bringing the palace down lose the game) | D | Done (Phase 5) |
| 24 | Raids by water (`by_water` on `sim.defence`'s scheduled raids, raids under way and log; a raid's `boats`, `launched` and `boats_sunk`) | D | Done (Phase 6) |
| 25 | The city's monuments: those the mission offers and, for each placed, its cell, month and each stage's materials delivered, work done and month finished (`sim.monuments`) | MG | Done |
| 26 | The campaign mission's events fired so far, by id (`campaign_progress.events_fired`) | M13 | Done |
| 27 | A planned festival's costs, taken as it's planned (`sim.faith.plan.paid`, null for a plan that pays as it's held) | M13 | Done |

## Conventions for every milestone

- **Art on demand** (decided 2026-11-05): a milestone that adds a building, overlay or terrain kind without art generates it with the Blender pipeline as part of its own work: a recipe, a catalog entry and `tilegen.sh` ([placeholder-art.md](placeholder-art.md), the generator's README). Art isn't rendered ahead of the milestone that needs it.
- **Data first:** new buildings, goods, events, patrons and mission settings live in `assets/configs/` JSON, so Phases 3 and 4 can add realms without code changes where possible. Nothing realm-specific is hard-coded, not even Đại Long names.
- **Determinism:** new systems draw from the simulation's RNG and run in a fixed order. `determinism.jsonl` keeps passing.
- **Automation:** every new system can be read through a query command (for `assert.*` and `wait.until`) and driven by a command where it makes sense. Each milestone adds a scenario.
- **Tests:** unit and integration tests use the custom harness in `crates/game/tests/`, one file per system.
- **UI:** retail UI goes through the `engine::ui` API and the style files; new screens pass `ui.layout_issues`.
- **Docs:** each milestone updates AGENTS.md or `.claude/rules/` with anything durable it learned, and ticks its plan.
