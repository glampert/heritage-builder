# Defence and attacks

**Status (2026-11-29): in progress. Phase 0 (the data, the state and save v20), Phase 1 (walls and gatehouses) and Phase 2 (raids and raiders) done.** This plan adds the city's defences and the attacks they answer: walls drawn like roads with gatehouses through them, towers that shoot, a watchtower that warns early, a garrison or fortress whose militia sally out, weapons from a workshop; and raiders who come from the map's edge after a warning, break through, loot and burn, kill the city's walkers and militia, and leave or die. It is the first milestone of the roadmap's Phase 2 (D, [roadmap](roadmap.md#phase-2-outline)), and covers GDD 5.16 for Campaign I's missions 6 and 8; mission 9's moats, river stakes and naval raiders are its last phase, with wooden bridges over narrow water. Its decisions' defaults were accepted on 2026-11-28, with the user's own on civilians (Q14 to Q16), bridges (raiders never target them) and ships under bridges (Q13).

## How to resume this work

- Work through the [phases](#phases) in order. Tick the checkboxes and add dated notes as tasks land.
- The [open decisions](#open-decisions) each have a default. Proceed with the default unless the user has decided otherwise.
- Follow [AGENTS.md](../../AGENTS.md): keep both targets compiling, run `cargo test --workspace` and the scenarios, keep the simulation deterministic (the simulation's RNG only), and bump the save version with a migration script when the saved layout changes.

## Goals

1. Walls block attackers. The player draws them with the road tool in three tiers (palisade, rampart, wall), and a gatehouse lets the city's own walkers through where a road crosses one.
2. Attacks come with warning: a message and event popup name the enemy, the direction, the rough size and the months until they arrive (GDD 5.16), earlier with a watchtower.
3. Attackers act on their own: they come from the map's edge, go for loot (stores, granaries, the treasury through a tax office), the palace and houses, break walls and gates in their way, attack the city's walkers and militia they meet, set fires, and leave once they've looted or lost too many.
4. Defence is automatic: towers and militia archers shoot arrows at attackers in range (further from high ground), and a garrison or fortress sends its militia to fight attackers within its radius and brings them back.
5. Attacks cost people: a walker or militiaman killed is a resident lost, and his building loses a worker; a house a raider destroys loses all its residents.
6. Attacks matter: damage through M6's fires and collapses, goods and gold lost, the Security rating's defence drivers and Legitimacy, a `SurviveAttacks` goal, and a mission lost when its palace falls (in the missions that say so).
7. Wooden bridges carry roads over canals and narrow rivers, as in Pharaoh and Caesar (with the water defences, Phase 6).
8. Every unit, building and projectile has Blender art: the wall pieces, gatehouses, towers, the watchtower, garrison, fortress, weapons workshop and bridges, the raiders and militia in all eight directions ([unit-movement.md](unit-movement.md) Q5), and the arrow.

## What exists today

- **Barriers:** the dyke (`crate::floods`, [tile/road.rs](../../crates/game/src/tile/road.rs)) is a terrain tile drawn with the road tool (`RoadKind::Dyke`), its 16 pieces joining only other dykes (`road::dyke_junction_mask`), a road along its crest; `CityFloods` keeps each dyke cell's wear (`DykeWear`), a builders' guild walker standing on it resets it, and a breach clears the tile and lays dirt and rubble. Walls can follow this model: the road tool, junction pieces from Blender, per-cell condition kept in the simulation's state, repair by builders, a breach to rubble.
- **Buildings:** `BuildingKind` is a `u32` of flags with 27 of 32 bits used ([building/mod.rs](../../crates/game/src/building/mod.rs)); a `Citadel` and a `GovernorPalace` exist as services with no defence role. The `PoliceStation` sends a `Guard` patrol; Security reads its coverage. A tile def's `requires_dyke` (the sluice gate) is the model for a gatehouse that needs a wall.
- **Walkers:** units have no health and nothing fights. Off-road searches are eight-way ([unit-movement.md](unit-movement.md)), and new units get Blender art in every direction (`hbgen/recipes/walkers.py`: `person` with a spear or bag, `quadruped`). Paths follow heights (terrain height Stage 5), so attackers climb by ramps.
- **Damage:** M6's `Building::ignite_now`, `destroy_building` and collapse risk (`add_risk`); the risks' notices and minimap alerts.
- **Warnings and messages:** M11's typed messages with places and event popups (`messages::popups`); the failure warnings' model (`failure::notice_message`).
- **Ratings:** Security has `police` (coverage), `safety`, `calm_streets` and `disasters` drivers ([ratings/dailong.json](../../assets/configs/game/ratings/dailong.json)); a failure is a `FailureReason` (debt, Legitimacy, time); goals are `MissionGoal`s with no `SurviveAttacks`.
- **Custom games:** the dialog's "Raids and invasions" switch is stored (`CustomGameSettings::raids`) but disabled, waiting for this.
- **Pathfinding:** `NodeKind` flags (`EmptyLand`, `Road`, `Water`, `Building`, ... `Field`) decide what a search walks; a wall or a gate needs kinds of its own.
- **Saves:** version 19.

## Design

### 1. Walls and gatehouses

- **Walls** are terrain tiles drawn as segments with the road tool, like the dyke: `RoadKind::Palisade`, `Rampart` and `Wall` (wood, earth, then brick or stone: GDD 5.16's three tiers; Đại Long's earthen ramparts and citadel walls), each a tile def with 16 junction pieces from Blender, joining walls of any tier (a tier's pieces meet another's). Their path kind is a new `NodeKind::Wall`: no one walks it, the city's walkers path round, attackers bash through (§3). Flat ground only, as dykes; cliffs are walls already.
- **Condition:** `CityDefence` keeps each wall cell's condition (0 to its tier's strength), synced with the map when walls are drawn or cleared, as `CityFloods` keeps dyke wear. Attackers lower it; at 0 the cell breaches: the tile goes, rubble is laid (`rubble::place_pile`), and a message says where. A builders' guild walker standing on a damaged wall cell repairs it over time (Q4). A damaged cell is drawn with a cracked overlay, and the Defence lens colours walls by condition.
- **Gatehouse:** a building placed in a wall line, on a piece of it (which makes way for it, a road laid under it) or a gap (`requires_wall`: walls on both sides along the line, as `requires_dyke`), joining the roads either side of the wall, its variation the line's axis, a tier per wall tier (Q3). Its node kind is `Road | Gate`: the city's walkers pass, attackers treat it as a wall with more strength, and it closes (blocks all) while attackers are within a few cells (Q5).

### 2. Raids: warning, arrival and the raid's end

- **Data:** a mission's `defence` block in `campaigns.json` lists its `raids` (id, month after the start, `from`: a map-edge cell or a named entry, enemy `kind`, `size`, `warning_months`), checked as missions load; I-6 has two (Vijara pirates), I-8 four waves (Kambara raiders). A custom game with Raids on gets raids drawn from the simulation's RNG every few years, sized by the city (Q9). `DefenceRules` (`GameConfigs::sim.defence`) holds the knobs.
- **State:** `sim::defence::CityDefence` (saved in `Simulation`, save v20): the raids scheduled and under way (their units), the log (each raid's outcome: losses on both sides, goods and gold taken, buildings damaged), and the walls' condition.
- **Warning:** `warning_months` before arrival (more with a working watchtower facing the raid's side: §4), a Warning message and event popup: the enemy in the realm's words, the side of the map it comes from, its rough size ("a band of about 20"), the months left. Again a month before. The minimap pings the edge it comes from.
- **Arrival:** each raider spawns at the raid's entry over a few seconds, with `UnitTaskRaid` (§3).
- **End:** the raid ends when every raider has left the map or fallen. Its outcome is logged and posted (a message, and an event popup for a city that lost its palace or a lot), Security's and Legitimacy's drivers read the log (§6), and a repelled raid (no building lost, no goods taken) counts for `RaidsRepelled`.

### 3. Attackers

- **Units:** `UnitConfigKey::Raider` (a pirate in I-6, a Kambara soldier in I-8: art by realm and kind, Q11), eight-way over open land (`EmptyLand | Road`, never `Wall` or `Gate`).
- **Health:** every unit gains `health` (saved), full on spawn by its config (`max_health`); raiders, militia and the city's walkers can lose it (not the bird, ships or animals). At 0 a unit falls: a brief fallen sprite, then it despawns (§3a).
- **`UnitTaskRaid`:** pick a target by the raid's kind (Q6: raiders go for the nearest store, granary or tax office holding something, then houses; war parties also the palace), path to it; with no path (walls in the way) path again letting `Wall` and `Gate` cells cost by their condition (`find_path` with a weighted kind), walk to the first wall or gate cell on that path and strike it until it breaches; at the target, take a load (goods from a store, gold from the treasury through a tax office: finance.md's plunder) and set it alight with a chance (`ignite_now`), then pick the next target, or retreat to its entry once it carries enough or the raid has lost half its number (Q7). On its way it attacks any of the city's units within reach (§3a): militia (who fight back, §5) and civilian walkers (who don't).

### 3a. The city's walkers under attack, and what a death costs

- **Civilians as targets:** a raider attacks any of the city's walkers that comes within reach (Q14: two cells), any kind (runners, patrols, settlers, traders' caravans, dockers, responders). A walker under attack **stops where it is** (its navigation paused, its task waiting) until the raider falls or moves on, or it falls: no fleeing and no chasing (Q15), so a raider strikes a walker it has reached until one of them is gone, then goes back to its own task.
- **A walker or militiaman killed is a resident lost:** the city's population drops by one. The resident comes from the dead walker's household: the house that supplies his building's workers (`Employer`'s households, the nearest first), else the house he came from (a settler's population never arrives: the settler's whole group is lost), else the largest house (Q16).
- **And his building loses a worker:** if the walker came from a building with workers (his task's origin, `Employer`), that building loses one from its staff at once (`labour`'s allocation then hands out the workers left at its next pass, from a smaller workforce).
- **A house a raider destroys loses all its residents:** a house collapsed or burnt down by a raider's strikes or fire is a `destroy_building` (M6), and its residents are lost with it, counted as deaths in the raid's log and M9's disasters (`CityRisks::record_disaster`).
- **Notices:** a walker's or militiaman's death is a log line (one message a raid, its count rising, not one per death), and the raid's end message sums the dead.
- **Pathing:** walls and gates block the ordinary searches; the weighted search for a way through is new (a cost per kind on top of `Connectivity`), and terrain height already funnels attackers through ramps.

### 4. Towers and the watchtower

- **Tower:** a 1×1 building on or beside a wall (Q8), staffed (2 to 4 workers), with a `range` in cells, plus one per level of height above the ground around (terrain height's defence hook). Every `fire_secs` it shoots the nearest raider in range: an arrow (§4a). Weapons: Q2.
- **Watchtower:** a 1×1 staffed building with no weapons. A working one adds `watch_months` to the warning of raids from its side of the map, and shows the raid's approach on the minimap (the raiders' route, drawn once they're on the map).

### 4a. Projectiles

Arrows from towers and militia archers are new game logic and new art, not units:
- **State:** `CityDefence` keeps the arrows in flight (saved, so a save mid-volley loads the same): each its origin and target unit, start and land points, flight time (`arrow_speed`), damage and who fired it.
- **Flight:** an arrow flies on a short arc from its archer to where its target stood when it was loosed, advanced with the simulation's clock. On landing it hits the target if the target is still within `hit_radius` of that point (a walker that moved on is missed, Q17), for its damage; otherwise it falls and is gone.
- **Drawing:** the renderer draws each arrow in flight at its point on the arc, lifted by the arc's height and the ground's, sorted with the objects at its nearest cell, its sprite picked by its screen direction (eight rendered, or one rotated: Q18). No unit, tile or path search.
- **Art:** the arrow from Blender (`catalog/defence.json`), and an archer's draw-and-loose frames for the tower's look and the militia archer's.

### 5. Garrison, fortress and militia

- **Garrison** (I-6) and **fortress** (I-8): service buildings (2×2 and 3×3) that train militia from their staff, up to a number each, one every `train_secs`, each needing a weapon from their stock (Q2). Militia (`UnitConfigKey::Militia`: spearmen; archers come with the fortress) stay inside until a raider comes within the building's `defence_radius`; then each walks out (`UnitTaskDefend`, eight-way over land and roads) to the nearest raider, fights it (alternating strikes, `damage` and `strike_secs` from their configs, the simulation's RNG for who strikes first only), goes on to the next within the radius, and walks back when none is left. A militiaman who falls is trained again.
- **Archers:** the fortress also trains archers, who stand off at `range` and shoot arrows (§4a) at the nearest raider instead of closing in.
- **Combat** (Q1): no formations, no morale; a fight is two units within one cell striking in turn until one falls or leaves. Towers' and archers' arrows and militia damage raiders; raiders damage militia, the city's walkers (who don't strike back, §3a), walls, gates and buildings (a building takes collapse risk, so M6 collapses it at 100). A militiaman who falls is a resident lost and his garrison's worker (§3a).

### 6. Weapons, ratings, goals, failure and the UI

- **Weapons:** a new good, `Weapons` (a raw material: stored in the storage yards), made by the weapons workshop (a producer, `Factory`) from metal and wood, and delivered to garrisons, fortresses and towers by the existing runners (Q2).
- **Ratings:** Security's `defence_coverage` (residents within a garrison's or fortress's radius or a tower's range) and `attacks` (raids repelled lift it, buildings and goods lost lower it, fading as events do: `ratings::fade`); Legitimacy's `attacks` for the Mandate (a palace lost, a city looted). Per realm in `assets/configs/game/ratings/`.
- **Goals:** `MissionGoal::SurviveAttacks { min }` (raids ended without the palace lost) and `RaidsRepelled { min }`; the debrief and goals panel read them as the others.
- **Failure:** `FailureReason::CityFallen` when the palace (or citadel) is destroyed, in missions whose `failure` block sets `city_falls` (Q10).
- **UI:** the Defence lens on the minimap (walls by condition, towers' ranges, garrisons' radii, watchtowers' sides, raiders on the map); the inspector's panels for walls (condition, last repaired), gatehouses, towers (staff, weapons, range), garrisons (militia trained and out, weapons) and raiders and militia (health, task); the build palette's Defence sector; the City book's Ratings page shows the new drivers. Messages and popups as §2.
- **Automation:** `defence.state` (raids scheduled, under way and logged; walls; towers; garrisons; units' health), `defence.set` (a wall's condition, a raid's month), `defence.raid_now [raid=...] [from=...] [size=...]`, `defence.end_raid`; `world.building_at` and `inspect.at` report the new parts.

### 7. Water defences and bridges (mission 9)

- **Moats:** water dug into the map with the canal tool (`RoadKind::Moat`: a canal that blocks attackers on land and can carry water, GDD 5.16).
- **River stakes:** placed in rivers, damaging and blocking enemy boats (Đại Long).
- **Naval raiders:** ships that sail in as trade ships do (`ships::find_water_path`) and land their raiders at the shore.
- **Wooden bridges** (as in Pharaoh and Caesar): drawn with the road tool across narrow water, a canal or a river up to `max_bridge_cells` (Q19: 4) wide, from land to land in a straight line along a grid axis; a terrain tile on the water cells (`RoadKind::Bridge`), its pieces by axis and part (each end, the middle), with path kind `Road`, so walkers, caravans and raiders cross it, and the water under it stays water for the irrigation network and the flood. Trade ships can't pass under a wooden bridge (Q13), so a bridge that would cut every working dock off from the map's edge is refused, with a clear reason. Raiders cross bridges as roads and never target or break them: a broken bridge could cut them off from the city. This also answers the known issue that nothing crosses a canal (seasons-floods Q27).

### 8. Art (Blender)

Walls in three tiers × 16 junction pieces (`catalog/defence.json`, as the dyke's), a cracked overlay; gatehouses per tier × 2 axes; tower, watchtower, garrison, fortress, weapons workshop; raiders (pirates, Kambara soldiers) and militia (spearmen, archers) with walk, idle, strike, shoot (archers) and fall animations in all eight directions (`person` with new gear), and a fall frame for the city's hand-made walkers (or the fallen sprite alone, Q20); the arrow (§4a); wooden bridges' pieces (§7); Đại Long's look first (Q11). The weapons good's icon and the palette's Defence sector glyph come from ui-art and ui-icons.

## Phases

### Phase 0: Data, state and saves (medium)

- [x] `BuildingKind` from `u32` to `u64` (it's saved by flag name; check the saves and every `as u32`), and the new kinds: `Gatehouse`, `Tower`, `Watchtower`, `Garrison`, `Fortress` (the weapons workshop is a `Factory`).
- [x] `NodeKind::Wall` and `Gate`; `RoadKind::Palisade`, `Rampart`, `Wall` (no art yet: placeholder pieces). *Deviation: the road kinds move to Phase 1, below.*
- [x] `sim::defence::CityDefence` and `DefenceRules`; a unit's `health` (`max_health` in the unit configs); save v20 with its migration script, the sample saves migrated, `--smoke-test-saves`.
- [x] A mission's `defence` block and its checks; Custom Game's Raids switch enabled. *Deviation: wired, but the toggle stays disabled until Phase 2.*
- [x] `defence.state` and `defence.set`; tests in a new `tests/defence.rs`.

**Notes (2026-11-28): done.**
- **Building kinds** ([building/mod.rs](../../crates/game/src/building/mod.rs)): `BuildingKind` is a `u64`, with `Gatehouse`, `Tower`, `Watchtower`, `Garrison` and `Fortress` (bits 27 to 31) among the services and `BuildingKind::defences()`; none has a config, tile or behaviour yet (their phases add them). Buildings save their kind by flag name, so saves need nothing for it. A tile's `TileGameObjectHandle` packed a building's kind bits in a `u32`; it holds a `u64` now, its invalid value still `u32::MAX` (a kind is a single bit and a generation stays below it), so an older save's numbers, invalid handles included, read as they did. The risks' jitter hashes the same bits (`risks.rs`, no `u64::from` any more), so no building's jitter moves.
- **Path kinds** ([pathfind/mod.rs](../../crates/game/src/pathfind/mod.rs)): `NodeKind::Wall` and `Gate` (a `u16`, 14 of 16 bits used), with debug colours; nothing sets them yet.
- **Deviation: the walls' `RoadKind`s go with Phase 1,** where they get their tile defs and Blender pieces; placeholder tiles now would only be replaced.
- **State** ([sim/defence.rs](../../crates/game/src/sim/defence.rs)): `CityDefence` in `Simulation` (`defence()`, `defence_mut()`, on `SimContext` and `SimContextMut` too): a custom game's random raids and the next one's month, the raids scheduled (`ScheduledRaid`: id, `RaidKind` (raiders, war party), `RaidFrom` (a `MapSide` or a cell), size, enemy key, arrival and first warning as ordinal months, warnings sent), those under way (`RaidUnderWay`), the log (`RaidRecord`, with `RaidLosses`: walkers and militia killed, residents lost, buildings and houses destroyed, goods and gold taken; `repelled`, `palace_lost`), `survived()` and `repelled()` for the goals, and the walls' `WallCondition`; the last three wait for their phases. `start` schedules a mission's raids from its start (`GameSession::start_mission`, `start_defence`) or a custom game's random ones (`start_custom_game`, its `raids` setting); only a game with random raids draws from the simulation's RNG, so no other game's draws move. `DefenceRules` (`GameConfigs::sim.defence`): the default warning months and random raids' years and sizes (`random_raid_size`).
- **Units' health** ([unit/mod.rs](../../crates/game/src/unit/mod.rs)): `Unit::health` (saved), full on spawn from the config's `max_health` (`DEFAULT_MAX_HEALTH`, 100, for every unit so far), `health()`, `max_health()`, `set_health()` (clamped).
- **Mission data** ([campaign/config.rs](../../crates/game/src/campaign/config.rs)): `MissionDef::defence`, a `MissionDefenceDef` of `MissionRaidDef`s (id, month, from: `"north"` ... or `[x, y]`, kind, size, warning_months, enemy), checked by `CampaignConfigs::validate` (ids `[a-z0-9_]` and unique, month and size 1 or more, no warning before the start, no negative cell); `campaign::active_mission_defence`. No mission has one yet (M13 writes I-6's and I-8's).
- **Deviation: Custom Game's Raids toggle stays disabled** until Phase 2 brings the raids it promises; its setting already reaches `CityDefence` (a custom game started by automation with `raids` on gets random raids scheduled).
- **Save v20** ([v19_to_v20.py](../../crates/tools/save-migration-scripts/v19_to_v20.py)): `sim.defence` (empty) and every unit's `health` (100); the local saves and `saves/sample_saves.zip` migrated; `--smoke-test-saves` loads all 13.
- **Automation** ([commands/defence.rs](../../crates/game/src/automation/commands/defence.rs)): `defence.state` (now, the random raids and the next, the raids scheduled with `months_left`, under way and logged, `survived`, `repelled`, the walls' count) and `defence.set` (`random_raids`; `raid` and `months` to move a raid; `unit` and `health`); `world.inspect` shows a unit's `health`.
- **Tests** (`tests/defence.rs`, 12): the block's parsing and its problems, scheduling, random raids within their years and deterministic, a mission drawing nothing from the RNG, moving a raid, random raids' sizes, the saved shape against the migration's, units' health, the kinds, handles with wide kinds and an old save's invalid one, the shipped campaigns still validating.
- **Verified:** `cargo test --workspace` (with `defence`), both clippy runs, the 33 CI scenarios on a release build, `--smoke-test-saves` on the migrated saves, and `defence.state` and `defence.set` in the running game. The saved layout grew (an empty `defence` and units' `health`), so `determinism.jsonl` (`--seed 7 --window-size 1280x720`) prints a new checksum, `4866211534a7e2f1` (it was `81a7523ee7abbe68`), the same on two runs with byte-identical saves; the `ui_build` and `determinism` runs, recorded afresh, replay to the same state.

### Phase 1: Walls and gatehouses (medium)

- [x] `RoadKind::Palisade`, `Rampart` and `Wall` and their tile defs (moved from Phase 0). *`RoadKind::CityWall`, its tile `city_wall`.*
- [x] Wall segments with the road tool (the Defence sector), their junctions, flat ground only, the walls' condition synced; the gatehouse (`requires_wall`, its axis variation), its `Road | Gate` node, closing near raiders. *Deviation: closing waits for Phase 2's raiders.*
- [x] Breaches to rubble and their message; builders repairing walls; the cracked overlay.
- [x] Blender art: the three tiers' pieces, the gatehouses, the overlay.
- [x] Tests: walls block searches; the city's walkers pass a gatehouse; a breached cell opens; builders repair. A scenario, `defence.jsonl`, begins.

**Notes (2026-11-28): done.**
- **Deviation: walls are object tiles, not terrain** ([tile/wall.rs](../../crates/game/src/tile/wall.rs)). Terrain is drawn under everything, and a wall stands taller than a dyke, so walkers and buildings behind it would be drawn over it. A wall piece is a plain tile of the objects set's new `walls` category, `TileKind::Wall` (path kind `Wall`, with no game object, as rubble and fields), anchored as a 1 × 1 building so it sorts with what's around it (`calc_object_iso_coords`, the renderer's sort, the minimap's cover and the graph's `OBJECT_KINDS`, which a load rebuilds the search graph from, all take it). Placement wants open land (`placement.rs`: a wall goes where a prop or a field could); `road::can_place_road` takes a wall over grass or another wall, never a ramp.
- **Tiers** (`sim::defence::WallTier`: `palisade`, `rampart`, `city_wall`; strengths 100, 250 and 500, `DefenceRules`): each its own tile (`wall::tile_def`), drawn with the road tool as `RoadKind::Palisade`, `Rampart` and `CityWall` (`RoadKind::is_wall`, `wall_tier`). Its variation is its junction mask, as a road's (16 pieces in mask order, `wall::junction_mask` over `road::mask_of`): the sides with a piece of any tier, a gatehouse or a wall being drawn there (its preview flag), over ground that joins. Drawn over a weaker tier, a segment replaces it (nothing refunded) at full strength; over one as strong or stronger it leaves it, uncharged (`TilePlacement::place_road_segment`). Undoing it puts the weaker pieces back, whole: an undo record keeps the tiles a placement replaced (`undo_redo::Replaced`, `record_placement`), placed back free after what it placed is cleared, and taken away again on redo. No road, dyke or canal is drawn over a wall (`road::can_place_road`): only a gatehouse opens one. Its preview is drawn anchored as the piece will be (`draw_road_placement_overlay`).
- **Gatehouse** (`BuildingKind::Gatehouse`, a service with no workers, `gatehouse` in the Defence grid): `TileDef::requires_wall`; placed in a wall, on a cell with a wall piece on both sides along one axis (`TilePlacementErrReason::RequiresWall`, "must be placed in a wall"): on a piece, which makes way for it (`TilePlacement::open_wall_for_gatehouse`: the placement checked first, the piece taken away unrefunded, put back if the gatehouse can't be placed after all, and by undo), a gap of open land, or a road through a gap (not a dyke). *Changed at the user's request: it first went only on a road through a gap.* A road is laid under it where none runs (dirt, or paved where a paved road meets its passage: `wall::gate_road`; charged as roads are, and undone with it), which runs through its passage both ways whether a road goes on beyond it or not (`wall::gate_passage`, read in `road::junction_mask`), so the roads drawn up to the wall on either side join it; a road segment drawn across the wall passes through it (`road::can_place_road` takes a gatehouse's cell for a dirt or paved road), leaving the road under it as it is. Cleared, it leaves that road through the gap, the wall pieces beside it closing up. It's never its own road link: `pathfind::find_nearest_road_link` looked at a building's own cells too, which only a gatehouse, standing on a road, could take (its road link flag then hid its `Gate` node). Its variations are `<tier>_ns` and `<tier>_ew` (the axis its walls run along), picked by name as it's placed and when the walls beside it change (`wall::update_variations`, `orient_gatehouse`), in the weaker tier's look where its two walls differ. Its node is `Road | Gate | Building`, so the city's walkers pass on the road and nothing passes off it. **Deviation:** closing while raiders are near (Q5) comes with them in Phase 2; raiders' searches will leave `Gate` out.
- **Condition** (`CityDefence::walls`, a `WallCondition` per piece in row order: cell, tier, condition, the month a builder last mended it): synced with the map after every edit (`crate::defence::walls_changed`, from `place_road_segment`, `place_variation` and `clear`, undo and redo included) and each month (`defence::on_new_month`, for pieces the editor or a preset placed). A piece kept keeps its condition; a new one, or one of another tier, starts whole. `WallCondition::tier` came after save v20 without a bump: no v20 save holds a wall.
- **Damage and breaches** ([defence/mod.rs](../../crates/game/src/defence/mod.rs)): `damage_wall` lowers a piece; below `damaged_below` (half) of its strength it's flagged `TileFlags::WallDamaged`, which the renderer draws with the `wall_cracks` overlay; at 0 it breaches (`breach`): the piece goes, rubble takes its cell (`rubble::place_pile`), the pieces beside it close up, the minimap pings, and `DefenceNotice::Breach` becomes a Warning at its cell ("A stretch of the palisade gave way: rubble lies in the gap.", `GameLoop::notify_defence`). The rubble blocks the city's walkers as any rubble does; Phase 2's raiders will cross it (their searches take `Rocks`), so the breach opens the ring to them. *Changed in Phase 2: a breach leaves a gap of dirt, since no walker can stand on rubble (Phase 2's notes).*
- **Deviation: builders mend from beside the wall** (Q4 said standing on it): no one walks a wall. A builders' guild walker's patrol, at each cell, mends each damaged piece beside it (four neighbours, over ground that joins) by `repair_share` (a fifth) of its strength, at most once a month a piece, and none while a raid is under way (`UnitTaskRandomizedPatrol::pass_by_walls`, a deferred update calling `defence::builder_passed`). Patrols keep to roads, so a wall needs a road beside it to be kept up.
- **Early: the palette's Defence sector and the wall's panel** (Phase 5 lists them): `TilePaletteMainButtonDef::Defence` between Trade and Beautification, its grid the walls and the gatehouse, with ui-art glyphs for the sector and the four tiles in each realm's treatment (`palette_glyphs.py`, `palette.py`); the retail inspector's terrain panel for a wall piece (`inspect::tile::read_wall`: Wall · 1×1, The wall: its condition of its strength, a warning when cracked, and when builders last mended it; Clear). The developer editor's palette lists the pieces and the gatehouse in a Defence group of their own, after the houses.
- **Art** (`catalog/defence.json`, `hbgen/recipes/defence.py`, Đại Long's look for every realm, Q11): each tier's 16 pieces (the palisade's stakes on two rails, the rampart's earthen bank with stakes along its crest, the city wall's brick on a stone plinth under a crenellated coping), the gatehouse's 6 (a staked gate under a plank roof, a rampart's gate between its piers, the city wall's gate block with a watch pavilion) and the `wall_cracks` overlay.
- **The minimap** (added after Phase 1 at the user's request; [tile/minimap/](../../crates/game/src/tile/minimap/)): a wall piece is a line, as a road is, not a building's block: the grid keeps a wall layer (`MinimapWall`: the tiers and `Gate`, set by the pieces and gatehouses as they're placed and cleared), and `shapes.rs` draws each tier's straight runs on a dark casing in its own colour (the style's `palisade`, `rampart`, `city_wall`, `wall_casing`, `wall_width_cells`, `wall_casing_cells`). A run's end reaches on to the edge of a neighbouring piece of another tier, whose run reaches back to meet it, and to the centre of a gatehouse beside it, under the gatehouse's block (a feature in the Defence sector's colour), so a wall's line has no gaps. The hover tooltip names a piece's tier. `minimap.state`'s `walls` counts the layer's `pieces` and `gates`. The lines don't show a piece's condition: that's the Defence lens's, Phase 5.
- **Automation:** `world.road kind=palisade|rampart|city_wall`; `defence.state`'s `walls` (`count`, `damaged`, and each piece's `cell`, `tier`, `condition`, `strength`, `damaged`, `repaired`); `defence.set cell=[x,y] condition=N` (0 breaches it); `inspect.at` reports a piece's panel.
- **Tests** (`tests/defence.rs`, 33 with Phase 0's 12): pieces joining, open land only, a ring blocking searches (and its graph as a load rebuilds it, no building access on a wall), a gatehouse letting road walkers through and nothing else off the road (its variation, its walls joining it), the gatehouse's placement rules and its weaker tier's look, a gatehouse on a wall piece (the piece's record going, the road under it, the roads either side joining it, paved where a paved road meets it), in a gap of open land, roads, dykes and canals refused over a wall, a road drawn through a gatehouse, undoing and redoing a gatehouse on a wall, clearing one, a stronger tier replacing a weaker one and undoing it, clearing a piece, undo and redo, cracks and a breach (rubble, the pieces closing up, the notice), a breach opening the ring to what crosses rubble, builders mending once a month, the monthly sync, the records' save round trip. `defence.jsonl` draws a palisade from the Defence grid and a rampart by command, has a road dragged across the wall from the Roads grid refused, places a gatehouse from the grid on a wall piece (the road laid under it), draws a road through it, checks the minimap's wall layer follows them, reads a piece's panel, cracks one, breaches another (its message), has a builders' guild walker mend the cracked one from the road beside it, and checks a save keeps the walls; it runs in CI.
- **Verified:** `cargo test --workspace`, both clippy runs, the Python checks (`sync_tileset.py --check`, `make_ui_art.py --check` and both tools' unit tests), the 34 CI scenarios on a release build (`ui_dev_screens` failed on its known macOS flake, a world map popup's button "covered", and passed on two of three reruns), `--smoke-test-saves`, and `determinism.jsonl` twice (`--seed 7 --window-size 1280x720`): the same lines and saves, and the same checksum as Phase 0, `4866211534a7e2f1` (the saved layout didn't change); the `ui_build` and `determinism` recordings replay to the same state.

### Phase 2: Raids and raiders (large)

- [x] The raid schedule, warnings (message, event popup, minimap ping) and arrival; the weighted search through walls; `UnitTaskRaid`: targets, striking walls and gates, looting goods and gold, fires, retreat; falling and despawning; the raid's end, log and messages.
- [x] Civilians under attack (§3a): raiders strike the city's walkers within reach; a walker under attack stops in place; a death costs a resident (from his household) and his building a worker; a house a raider destroys loses its residents; the deaths in the log, M9's disasters and the messages.
- [x] Blender art: the raider (Vijara pirate) in eight directions with strike and fall; a fallen sprite for the city's walkers.
- [x] Tests: a raid's warning months and arrival; raiders path round walls, break the cheapest way through, loot a store and leave; a runner attacked stops, falls, his house loses a resident and his workshop a worker; a house destroyed loses its residents; the log. `defence.jsonl`: a raid on a walled city.

**Notes (2026-11-29): done.**
- **The schedule** ([defence/raids.rs](../../crates/game/src/defence/raids.rs), `raids::on_new_month`, from `defence::on_new_month`): a custom game's next random raid is drawn into the schedule as its warning comes due (its side from the simulation's RNG, `MapSide::ALL`; its size `random_raid_size` of the population; the next one `random_raid_months` on), so a game without random raids still draws nothing. A raid's first warning comes in its `warn_from` month and again a month before it arrives (when its warning is longer than a month): `DefenceNotice::RaidWarning`, a Warning message at its entry with an event popup (kicker ATTACK, "An attack is coming", "Raiders from the north, about 6 strong, will be here in 2 months.", and three lines: the walls, what they're after, the people), and a minimap ping where it will come in. In its month it arrives (`raids::arrive`): its entry is worked out (`entry_cell`: for a side, out from the map's middle along the side's grid axis to the playable area's edge, then back in to the first open ground, a little to either side; for a cell, the open ground nearest it), and it goes under way (`RaidUnderWay`, now with its enemy, `left`, `secs`, `spawn_timer`, `retreating` and `killing_told`; no v20 save holds one, so no bump), with a Warning, "The attack has come from the west: 3 raiders.", and a ping.
- **Raiders** (`UnitConfigKey::Raider`, `raider` in the unit configs: open land and roads, eight ways, 1.8 cells a second, 100 health, a strike of 25 every second: `UnitConfig::damage` and `strike_secs`, new and defaulting to nothing) come in one at a time at the entry, every `raider_spawn_secs` (1), each with `unit::task::UnitTaskRaid` ([unit/task/raid.rs](../../crates/game/src/unit/task/raid.rs)). The task finds the way and walks it; what a raider does where it stands is `raids::step`'s, run at the end of each world step after its commands (`Simulation::step_world`, so the test harness runs it too) while a raid is under way, with the world unlocked.
- **The weighted search** (`Search::find_path_breaking_through`, `SimContext::find_path_breaking_through`): Dijkstra over the raider's ground eight ways (the corner rule over that ground only, so nothing slips between two pieces touching at a corner), and straight onto a wall piece or closed gate at a step's cost plus its condition × `wall_cost_per_condition` (1), on through it straight; it ends on the first cell the goal accepts. So a raider goes round walls where it can and through the weakest stretch where it can't; its path is cut before the first wall or gate on it (`RaidGoal::Wall`), which it strikes (`raider_wall_damage`, 10 a strike) until it gives way, then it looks again.
- **Targets** (decision Q6): beside the first building the search reaches (one of the four next to it): a store or granary holding goods or a tax office while the treasury holds gold (a war party's palace or citadel too), else a house; not one under construction, burning, a gatehouse, or one it has done. At a store it takes a load (`raider_load`, 8) of what the store holds most of; at a tax office gold (`raider_gold`, 20) from the treasury (`LedgerCategory::Plunder`, a spending line the Finances page lists in a year that has some); either way then it heads home (Q7). Anything else it strikes (`raider_building_strikes`, 6, at `raider_building_damage`, 8, of collapse risk each) and moves on; at 100 collapse risk the building is destroyed through M6 (`destruction::destroy_building`, rubble), a house's residents lost with it (the raid's `houses_destroyed` and `residents_lost`, M9's `Disaster::Deaths`), the palace's loss `palace_lost`. Its torch: each loot and strike sets the building alight with `raider_fire_chance` (5%), from the simulation's RNG (`ignite_now`).
- **Walkers under attack** (§3a, decisions Q14 to Q16): a raider walking or looking for its way turns on the nearest of the city's walkers within `raider_reach_cells` (2; `raids::is_city_walker`: not raiders, the fallen, ships or animals; a caravan's trader is one), closes in next to him (`UnitTaskRaidState::Fighting`; out of reach behind a wall, it leaves him be) and strikes. He stands where he is (`CityDefence::held`, worked out from the raiders' tasks each step and after a load, runtime only: `Unit::update` skips his task and `update_navigation` keeps him idle). At 0 health he falls (`raids::fall`): a resident lost from the house nearest his building among those giving it workers (his task's origin: a patrol, an errand, a harvest, a response), his building losing the worker he was (`remove_workers`, the house's pool given him back, then `HouseBuilding::lose_resident`, and the labour allocation asked for), else from the largest house; a settler or a trader is no resident. He's despawned (his errand's goods lost) and a body lies where he fell for `fallen_secs` (6: `UnitConfigKey::Fallen`, `UnitTaskFallen`). The raid counts `walkers_killed` and `residents_lost`, M9's disasters the death, and the log hears of the raid's first killing only ("Raiders are killing the city's people in the streets."). Buildings forget a walker gone without coming back (`raids::forget_if_gone`, on a service's runner and patrol, a producer's runner and harvester, a store's runner), so they send another.
- **Raiders falling and leaving:** a raider at 0 health (`defence.set unit=... health=0` until Phase 3's arrows and Phase 4's militia) plays its fall once (`UnitAnimSets::FALL`, `looping: false`), lies for `fallen_secs` and is gone, its load with it; its raid counts it. A raid turns back once `retreat_share` (half) of it has fallen or after `raid_secs` (300) on the map (`raids::turn_raid_back`): no more come in, and each raider walks back to its entry. A raider with a load, or with nothing left in reach to raid, goes home too; at its entry it leaves the map (no way out: it leaves where it stands). The raid ends once all its raiders have come in and none is left (`RaidUnderWay::is_over`): its `RaidRecord` goes to the log with a message ("The raiders are gone. The city lost: 1 walker killed, 24 goods carried off." or "The raiders are gone, and they took nothing."), and an event popup when it cost the palace, 10 residents or 3 buildings.
- **Gatehouses shut** (decision Q5): while a raider is within `gate_close_cells` (6) of one, `TileFlags::GateClosed` takes the road out of its node (`Tile::path_kind`; `Graph::tile_flags_affect_node_kind`), so nothing walks through it and raiders strike it as a wall; it opens again once none is near. A gatehouse's condition is kept with the wall pieces' (`defence::walls_changed` syncs `wall::gate_cells` too, its tier by its look: `wall::gate_tier`), its strength its tier's (Q3); at 0 it gives way (`DefenceNotice::GateBroken`): the gatehouse goes, its road running on through the gap, a building lost to the raid. `defence.state` lists the gates apart (`gates`, with `closed`); the walls' `count` and `pieces` are the pieces alone.
- **Deviation: a breach leaves a gap of bare dirt, not rubble** (Phase 1 laid rubble): a walker can't stand on a cell with another object on it (`TileMap::can_move_tile` lets units stack only on units), so raiders could never have come through rubble. The piece goes and dirt takes its cell where it stood on grass (as a dyke's breach lays); the message says "the wall lies open".
- **Art** (`catalog/raids.json`, `hbgen/recipes/raids.py`, Đại Long's look for every realm, Q11): the raider, a Vijara pirate (bare-chested, a red head wrap, an indigo sarong and ochre sash, barefoot, a curved blade), a whole unit from Blender in the walkers' cel look: `walk_<dir>` (8 frames), `idle_<dir>` (2) and `strike_<dir>` (4: the blade raised behind the head and chopped forward) in the five directions rendered, the others mirrored, and `fall` (4, toppling backwards, played once); `UnitAnimSets::STRIKE_*` and `FALL` (`Unit::strike_toward`, `fall_down`). The fallen (Q20): one body under a pale cloth for every walker. The figure is built in its own module rather than with `walkers.person`, so these sprites don't change the walkers' hashes. (`walkers._rot_y`'s note has its sign backwards: a positive angle swings a hanging limb back, -X; the raider's arms take negative angles to reach forward.)
- **Custom Game's Raids and invasions** switch is enabled (decision Q9; its tooltip says what it brings, and the details' Hazards add "raids"); a game started with it on schedules its random raids (Phase 0).
- **Automation:** `defence.raid_now [raid=<scheduled id>] [from=north|[x,y]] [size=N] [kind=raiders|war_party]` brings a raid now, `defence.end_raid [raid=...]` ends raids at once (their raiders leave, their records logged), `defence.set unit=... health=0` makes a unit fall, and `defence.state` reports each raid under way (enemy, entry, size, spawned, fallen, left, secs, retreating, losses, and each raider: cell, health, state, goal, victim, load, gold, retreating), the walkers `held`, and the gates.
- **Tests** (`tests/defence.rs`, 47): Phase 1's breach tests now check the gap of dirt, and a gatehouse's record in its piece's place; new: a raid's warnings and arrival, each side's entry, raiders coming in one at a time, looting a store and leaving, gold through a tax office, going round a wall by its gap, breaking the weakest stretch (only it struck), breaking a closed gate (its road through the gap, a building lost), a gate shutting while a raider is near and opening once the raid is over, a builder attacked standing until he falls (a resident lost from the house giving his guild its worker, the guild a worker, a body for a while, a death among the disasters, the killing told), raiders bringing a house down (its residents lost), a raid turning back after half of it fell, the end's message, and a custom game's random raid drawn and warned of. `defence.jsonl` brings a raid of 3 from beyond the wall: the arrival's message, the gate shut as they come near, through the breach to loot the yard (out/defence/raid.png), a save in the middle of it, and gone, its record in the log, the gate open again.
- **Left for later phases:** defenders (towers and arrows, Phase 3; militia, Phase 4), the raiders' and fallen's inspector panels and the Defence lens (Phase 5: a raider's panel says it's walking, as any walker's), and a raid in `determinism.jsonl`.

### Phase 3: Towers and the watchtower (medium)

- [ ] Projectiles (§4a): arrows in flight in `CityDefence` (saved), their arcs, hits and misses, drawn by the renderer in the objects pass.
- [ ] The tower: staffing, range with the height bonus, shooting arrows; the watchtower's earlier warning and the approach on the minimap.
- [ ] Blender art: tower, watchtower, the arrow.
- [ ] Tests: a tower shoots the nearest raider in range, further from high ground; an arrow hits a raider that stands and misses one that moved on; arrows survive a save and load; a watchtower lengthens the warning.

### Phase 4: Garrison, fortress, militia and weapons (large)

- [ ] `Weapons` and the weapons workshop; weapons delivered to garrisons, fortresses and towers (Q2).
- [ ] Garrison and fortress: training militia (spearmen; archers at the fortress); `UnitTaskDefend`; combat; archers shooting arrows; militia falling (a resident and a worker lost) and being trained again.
- [ ] Blender art: garrison, fortress, weapons workshop, militia (spearmen, archers with their draw-and-loose frames).
- [ ] Tests: militia sally out to raiders within the radius, fight, return; archers shoot from range; a raid repelled by militia and towers.

### Phase 5: Ratings, goals, failure and the UI (medium)

- [ ] Security's and the Mandate's drivers; `SurviveAttacks` and `RaidsRepelled`; `FailureReason::CityFallen`.
- [ ] The Defence lens; the inspector's panels; the palette's Defence sector; the hidden test campaign's defence mission (as `test_goals`); the docs (AGENTS.md, known-issues).
- [ ] Tests and scenarios: the goals, the failure, a custom game's random raids.

### Phase 6: Water defences and bridges (medium to large; with mission 9)

- [ ] Wooden bridges (§7): drawn with the road tool over canals and narrow rivers, land to land along an axis, up to `max_bridge_cells`; their pieces; a `Road` path over water that keeps the water for irrigation and the flood; refused where it would cut every dock off from the sea, with its reason (Q13); raiders cross them and never target them.
- [ ] Moats with the canal tool; river stakes; naval raiders landing from boats.
- [ ] Blender art: the bridge's pieces (each axis: ends and middle), river stakes, the raiders' boat.
- [ ] Tests and scenario: walkers, caravans and raiders cross a bridge; a canal network keeps its water under one; a bridge that would cut a dock off is refused with its reason (`world.road`'s error); a moat stops raiders on land.

## Risks

| Risk | Mitigation |
|---|---|
| Many raiders and militia searching paths every frame cost too much | Searches only when a target changes or a path is blocked; raids are tens of units; time it with `terrain.hills`-sized maps |
| Widening `BuildingKind` breaks saves or code that packs it | It's saved by flag name; Phase 0 checks every cast and runs `--smoke-test-saves` |
| The weighted search finds silly ways through (bashing a wall beside an open gate) | Gates cost more than open ground but less than walls, and an open gate is a road; tests cover it |
| Combat looks like units standing in a heap | Strike animations and a fall; units in a fight face each other; keep raids small at first |
| Raids make the early missions too hard | Only missions with a `defence` block have raids (I-6 on), and M13 balances them |
| Determinism breaks with fights and targets | Every choice from the simulation's RNG or a settled order; `determinism.jsonl` gains a raid |
| The art for eight directions with strike and fall is a lot | The walker recipes exist; a fall is one frame; strike reuses the walk's arms |
| Walkers stopping in place under attack leave tasks stuck | A stopped walker's task resumes when the raider falls or moves on; a fallen one's task ends as a despawned unit's does (its errand's goods lost, as a delivery that fails to spawn) |
| Losing residents and workers by deaths leaves houses and employers inconsistent | Through the existing paths: a house's people leaving (`HouseBuilding`'s population) and `labour`'s next allocation; tests check the counts |
| Arrows in flight make saves or determinism fragile | Saved in `CityDefence`, advanced with the simulation's clock, no RNG in a flight; `determinism.jsonl` gains a volley |
| Bridges cut trade ships off from docks | Q13: refused, with its reason, where a bridge would block every dock's way to the map's edge |
| The player isn't told why a bridge was refused | The game shows no placement errors yet (a refused placement plays the failure sound; its message reaches automation only): the bridge's reason is written for the player, and showing it waits for placement errors to be displayed (`TODO(defence)` at the road tool's failure) |

## Open decisions

**Q1. How detailed is combat?**
*Default: simple.* Units have health; a fight is two units within a cell striking in turn at their configs' damage and interval; no formations, morale or flanking (GDD 5.16's out-of-scope list).

**Q2. Do militia and towers need weapons? (GDD 14's open question)**
*Default: militia need one weapon each to be trained; towers need staff only.* The weapons workshop then matters for the garrison and fortress, and a tower works once it's built and staffed.

**Q3. Do gatehouses come in tiers?**
*Default: yes, one per wall tier,* placed on its tier's wall (a palisade gate, an earthen gate, a stone gatehouse), its strength the tier's.

**Q4. Who repairs walls?**
*Default: the builders' guild's walkers,* standing on a damaged cell as they reset a dyke's wear; no repair during a raid.

**Q5. When does a gatehouse close?**
*Default: while any raider is within 6 cells of it;* the city's walkers wait or path round meanwhile.

**Q6. What do raiders go for?**
*Default: by the raid's kind.* Raiders: the nearest store, granary or tax office holding anything, then houses; war parties also the palace; siege forces (later) the walls first.

**Q7. When do raiders leave?**
*Default: once each carries a full load, or the raid has lost half its number,* walking back to their entry; any still on the map after `raid_secs` leave too.

**Q8. Where do towers stand?**
*Default: on a wall cell (replacing it, joining the wall's pieces) or beside a wall,* never on their own away from walls.

**Q9. Do custom games get raids?**
*Default: yes, with the Raids switch on:* a raid every 2 to 4 years from the RNG, its size from the population, with the usual warning.

**Q10. Can losing the palace lose the mission?**
*Default: only in missions whose `failure` block sets `city_falls`* (GDD 5.16: survival missions).

**Q11. Which realms' art?**
*Default: Đại Long's,* used in every realm until Campaigns II and III bring their own (Kambara's laterite walls and war elephants, Tampadesa's brick walls and horse archers: GDD 6).

**Q12. Do gifts or tribute avert attacks?**
*Default: not in this plan:* they belong with diplomacy (GDD 5.12, 5.14), a later Phase 2 plan.

**Q13. Can trade ships pass under a wooden bridge?**
**Decided (2026-11-28): no.** A low wooden bridge blocks boats (as Pharaoh's and Caesar's low bridges do), so placing one that would cut every working dock off from the map's edge is refused with a clear reason for the player: a `RoadSegmentError` of its own ("Ships can't pass under a wooden bridge: this one would cut the dock off from the sea."), the segment's preview marked invalid. The game doesn't show placement errors to the player yet (a refused placement plays the failure sound, and its message reaches automation only), so the reason reaches the player once placement errors are displayed (`TODO(defence)` at the road tool's failure, and a known issue). A raised ship bridge can come later.

**Q14. Which of the city's walkers do raiders attack?**
**Decided (2026-11-28): any of them,** civilian or militia, within reach (default 2 cells) of a raider on its way; buildings and walls as before.

**Q15. What does a walker do under attack?**
**Decided (2026-11-28): it stops in place** until the raider falls or moves on, or it falls; no fleeing, and raiders don't chase (to keep it simple first).

**Q16. Whose resident is lost when a walker or militiaman dies?**
**Decided (2026-11-28): one resident a death** (all of a house's when a raider destroys it), and a walker from a building with workers costs that building a worker. *Default for which house:* the one supplying the building's workers (nearest first), else the house he came from, else the largest; a settler's whole group is lost.

**Q17. Can an arrow miss?**
*Default: only a target that moved,* by flight time: it hits if its target is still within `hit_radius` of where it aimed, so no RNG and no homing.

**Q18. How is the arrow drawn?**
*Default: eight rendered directions* (as a unit's), picked by its flight's screen direction; one sprite rotated by the renderer would need rotation in the sprite batches, which they don't have.

**Q19. How wide can a bridge be?**
*Default: up to 4 water cells,* land to land in a straight line along a grid axis.

**Q20. How do the city's hand-made walkers fall?**
*Default: one fallen sprite for all of them* (a generic body under a cloth, Blender), not a fall animation per hand-made walker; raiders and militia, made in Blender, fall in their own frames.
