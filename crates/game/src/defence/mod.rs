// The city's defence (docs/plans/defence.md): its walls and gatehouses, raids (`raids`), towers and
// the watchtower (`towers`), and the garrisons' and fortresses' militia (`militia`). The state is
// sim::defence::CityDefence.
//
// Walls (Phase 1, tile::wall): pieces drawn with the road tool in three tiers, each with a
// condition up to its tier's strength (DefenceRules), kept in CityDefence in step with the map
// (walls_changed, after every edit, and each month). A piece below `damaged_below` of its strength
// shows its cracks (TileFlags::WallDamaged); at 0 it breaches: the piece goes, leaving a gap of bare
// dirt, the pieces beside it close up, and the message log hears of it. A builders' guild walker
// passing beside a damaged piece mends it by `repair_share` of its strength, once a month at most,
// but not while a raid is under way.

use common::{Color, coords::Cell};
use engine::{
    log,
    ui::{
        sound::UiSoundKey,
        text::{self, UiTextCategory},
    },
};

pub mod militia;
pub mod naval;
pub mod raids;
pub mod towers;

use crate::{
    config::GameConfigs,
    farms,
    messages::{EventLine, EventPopup, Message, MessageKind, MessageTarget},
    sim::{
        SimContextMut,
        calendar::CalendarDate,
        defence::{DefenceNotice, MapSide, RaidKind, WallTier},
    },
    tile::{
        TileFlags,
        TileKind,
        TileMap,
        TileMapLayerKind,
        minimap::{MINIMAP_ICON_DEFAULT_LIFETIME, MinimapIcon},
        road,
        sets::{TERRAIN_LAND_CATEGORY, TileSets},
        wall,
    },
    world::object::{Spawner, SpawnerResult},
};

// The minimap's ping over a breach.
pub const BREACH_ALERT_TINT: Color = Color::new(0.85, 0.45, 0.2, 1.0);

// ----------------------------------------------
// Walls
// ----------------------------------------------

// The walls on the map changed (a piece drawn, cleared or breached, a gatehouse placed): their
// records follow, the gatehouses' with the pieces', and their cracks are drawn again.
pub fn walls_changed(context: &SimContextMut) {
    let rules = &GameConfigs::get().sim.defence;
    let mut walls = wall::wall_cells(context.tile_map());
    walls.extend(wall::gate_cells(context.tile_map()));
    context.defence_mut().sync_walls(walls, rules);
    refresh_wall_flags(context);
}

// Sets TileFlags::WallDamaged on each piece below its share of its strength, and clears it on the
// others.
pub fn refresh_wall_flags(context: &SimContextMut) {
    let rules = &GameConfigs::get().sim.defence;
    let walls: Vec<(Cell, bool)> =
        context.defence().walls().iter().map(|wall| (wall.cell, wall.is_damaged(rules))).collect();
    let tile_map = context.tile_map_mut();
    for (cell, damaged) in walls {
        set_damaged_flag(tile_map, cell, damaged);
    }
}

fn set_damaged_flag(tile_map: &mut TileMap, cell: Cell, damaged: bool) {
    let has_flag = tile_map
        .try_tile_from_layer(cell, TileMapLayerKind::Objects)
        .is_some_and(|tile| tile.has_flags(TileFlags::WallDamaged));
    if has_flag != damaged {
        tile_map.set_tile_flags(cell, TileKind::Wall, TileFlags::WallDamaged, damaged);
    }
}

// Each month the records are matched to the map again (a piece placed some other way: the
// developer editor, a preset).
pub fn on_new_month(context: &SimContextMut, date: CalendarDate) {
    if !context.defence().walls().is_empty() || !wall::wall_cells(context.tile_map()).is_empty() {
        walls_changed(context);
    }
    raids::on_new_month(context, date);
}

// Lowers the piece at `cell` by `amount`: Some(true) if it breached, Some(false) if it stands,
// None where there's no wall.
pub fn damage_wall(context: &SimContextMut, cell: Cell, amount: f32) -> Option<bool> {
    let left = context.defence_mut().damage_wall(cell, amount)?;
    if left <= 0.0 {
        breach(context, cell);
        return Some(true);
    }
    let rules = &GameConfigs::get().sim.defence;
    let damaged = context.defence().wall_at(cell).is_some_and(|wall| wall.is_damaged(rules));
    set_damaged_flag(context.tile_map_mut(), cell, damaged);
    Some(false)
}

// Sets the piece's condition (automation, the developer tools); 0 breaches it. False where there's
// no wall.
pub fn set_wall_condition(context: &SimContextMut, cell: Cell, condition: f32) -> bool {
    let rules = &GameConfigs::get().sim.defence;
    if !context.defence_mut().set_wall_condition(cell, condition, rules) {
        return false;
    }
    if condition <= 0.0 {
        breach(context, cell);
    } else {
        let damaged = context.defence().wall_at(cell).is_some_and(|wall| wall.is_damaged(rules));
        set_damaged_flag(context.tile_map_mut(), cell, damaged);
    }
    true
}

// A piece gives way: it goes (nothing refunded) and leaves a gap of bare dirt raiders pour through,
// the pieces beside it close up, its record goes with a notice for the log, and the minimap pings.
// A gatehouse gives way the same: it goes, its road running on through the gap. The player draws
// the wall again (or places a gatehouse in the gap).
//
// Deviation (Phase 2): a breach first left rubble, but a walker can't stand on a cell with any other
// object (TileMap::can_move_tile), so raiders couldn't have come through it.
pub fn breach(context: &SimContextMut, cell: Cell) {
    if let Some(tier) = wall::tier_at(context.tile_map(), cell) {
        if let Some(tile) = context.tile_map().try_tile_from_layer(cell, TileMapLayerKind::Objects) {
            Spawner::new(context).despawn_tile(tile);
        }
        lay_dirt(context, cell);
        context.defence_mut().remove_wall(cell);
        wall::update_variations(context.tile_map_mut(), cell);
        context.defence_mut().push_notice(DefenceNotice::Breach { cell, tier });
        log::info!(log::channel!("defence"), "The {} gave way at {cell}.", tier.name());
    } else if let Some(tier) = wall::gate_tier(context.tile_map(), cell) {
        if let Some(gatehouse) = context.find_building_for_cell_mut(cell) {
            Spawner::new(context).despawn_building(gatehouse);
        }
        context.defence_mut().remove_wall(cell);
        wall::update_variations(context.tile_map_mut(), cell);
        road::update_junctions(context.tile_map_mut(), cell);
        context.defence_mut().push_notice(DefenceNotice::GateBroken { cell, tier });
        log::info!(log::channel!("defence"), "The gatehouse in the {} gave way at {cell}.", tier.name());
    } else {
        return;
    }
    context.minimap_mut().push_icon(MinimapIcon::Alert, cell, BREACH_ALERT_TINT, MINIMAP_ICON_DEFAULT_LIFETIME);
}

// Bare dirt where a piece stood on grass, as a dyke's breach lays.
fn lay_dirt(context: &SimContextMut, cell: Cell) {
    let Some(terrain) = context.tile_map().try_tile_from_layer(cell, TileMapLayerKind::Terrain) else {
        return;
    };
    if terrain.tile_def().is_road() || terrain.name() == "dirt" {
        return;
    }
    let Some(dirt) = TileSets::get().find_tile_def_by_name(TileMapLayerKind::Terrain, TERRAIN_LAND_CATEGORY.string, "dirt")
    else {
        return;
    };
    let spawner = Spawner::new(context);
    spawner.despawn_tile(terrain);
    if let SpawnerResult::Err(err) = spawner.try_spawn_tile_with_def(cell, dirt) {
        log::warning!(log::channel!("defence"), "No dirt for the breach at {cell}: {}", err.message);
    }
}

// A builders' guild walker at `cell` mends the damaged pieces beside it (four neighbours), unless a
// raid is under way. Runs as a deferred update (the world step reads the state only).
pub fn builder_passed(context: &SimContextMut, cell: Cell) {
    if !context.defence().under_way().is_empty() {
        return;
    }
    let rules = &GameConfigs::get().sim.defence;
    let now = farms::current_month(context);
    for neighbour in neighbours(cell) {
        let Some(wall) = context.defence().wall_at(neighbour) else {
            continue;
        };
        if !wall.is_damaged(rules) || !context.tile_map().elevation().joins(cell, neighbour) {
            continue;
        }
        if context.defence_mut().repair_wall(neighbour, now, rules) {
            let damaged = context.defence().wall_at(neighbour).is_some_and(|wall| wall.is_damaged(rules));
            set_damaged_flag(context.tile_map_mut(), neighbour, damaged);
        }
    }
}

// Whether a builders' guild walker at `cell` has a damaged piece beside it to mend (read in the
// world step, before queuing builder_passed).
pub fn has_damaged_wall_beside(context: &crate::sim::SimContext, cell: Cell) -> bool {
    let rules = &GameConfigs::get().sim.defence;
    let defence = context.defence();
    if defence.walls().is_empty() || !defence.under_way().is_empty() {
        return false;
    }
    neighbours(cell).into_iter().any(|neighbour| defence.wall_at(neighbour).is_some_and(|wall| wall.is_damaged(rules)))
}

fn neighbours(cell: Cell) -> [Cell; 4] {
    [
        Cell::new(cell.x + 1, cell.y),
        Cell::new(cell.x - 1, cell.y),
        Cell::new(cell.x, cell.y + 1),
        Cell::new(cell.x, cell.y - 1),
    ]
}

// ----------------------------------------------
// Notices
// ----------------------------------------------

fn get(key: &str) -> String {
    text::get(UiTextCategory::Messages, key).to_string()
}

fn format(key: &str, args: &[(&str, &str)]) -> String {
    text::format(UiTextCategory::Messages, key, args)
}

fn format_count(key: &str, count: u32, args: &[(&str, &str)]) -> String {
    text::format_count(UiTextCategory::Messages, key, i64::from(count), args)
}

// The enemy in a raid's messages: its Realm key's words, else its kind's ("Raiders", "A war party").
pub fn enemy_name(enemy: &Option<String>, kind: RaidKind) -> String {
    match enemy {
        Some(key) => text::get(UiTextCategory::Realm, key).to_string(),
        None => match kind {
            RaidKind::Raiders => get("defence.enemy.raiders"),
            RaidKind::WarParty => get("defence.enemy.war_party"),
        },
    }
}

fn side_name(side: MapSide) -> String {
    get(&format!("defence.side.{}", side.name()))
}

// A notice's message and sound (GameLoop::notify_defence): a breach and a gate broken, a raid's
// warnings (with an event popup), its arrival, its first killing and its end (a popup when it cost
// the palace or a lot).
pub fn notice_message(notice: &DefenceNotice) -> (Message, UiSoundKey) {
    match notice {
        DefenceNotice::Breach { cell, tier } => {
            let text = match tier {
                WallTier::Palisade => get("defence.breach.palisade"),
                WallTier::Rampart => get("defence.breach.rampart"),
                WallTier::CityWall => get("defence.breach.city_wall"),
            };
            (Message::new(MessageKind::Warning, text).with_target(Some(MessageTarget::Cell(*cell))), UiSoundKey::Alert)
        }
        DefenceNotice::GateBroken { cell, .. } => (
            Message::new(MessageKind::Warning, get("defence.gate_broken")).with_target(Some(MessageTarget::Cell(*cell))),
            UiSoundKey::Alert,
        ),
        DefenceNotice::RaidWarning { enemy, kind, by_water, side, size, months_left, entry, watched, .. } => {
            let enemy = enemy_name(enemy, *kind);
            let months = format_count("failure.months", *months_left, &[]);
            let size = size.to_string();
            let water = if *by_water { ".water" } else { "" };
            let text = match side {
                Some(side) => format(&format!("defence.warning{water}"), &[
                    ("enemy", &enemy),
                    ("side", &side_name(*side)),
                    ("size", &size),
                    ("months", &months),
                ]),
                None => format(&format!("defence.warning.cell{water}"), &[
                    ("enemy", &enemy),
                    ("size", &size),
                    ("months", &months),
                ]),
            };
            let popup = EventPopup {
                kicker: get("defence.kicker"),
                title: get("defence.warning.title"),
                text: text.clone(),
                icon: "warn".to_string(),
                // Seen early from a watchtower: that first, in place of the people's line.
                lines: if *watched {
                    vec![
                        EventLine { icon: "warn".to_string(), text: get("defence.warning.watched") },
                        EventLine { icon: "warn".to_string(), text: get("defence.warning.walls") },
                        EventLine { icon: "house".to_string(), text: get("defence.warning.loot") },
                    ]
                } else {
                    vec![
                        EventLine { icon: "warn".to_string(), text: get("defence.warning.walls") },
                        EventLine { icon: "house".to_string(), text: get("defence.warning.loot") },
                        EventLine { icon: "population".to_string(), text: get("defence.warning.people") },
                    ]
                },
            };
            let message =
                Message::new(MessageKind::Warning, text).with_target(entry.map(MessageTarget::Cell)).with_popup(Some(popup));
            (message, UiSoundKey::Alert)
        }
        DefenceNotice::RaidArrived { by_water, side, size, entry, .. } => {
            let water = if *by_water { ".water" } else { "" };
            let text = match side {
                Some(side) => format_count(&format!("defence.arrived{water}"), *size, &[("side", &side_name(*side))]),
                None => format_count(&format!("defence.arrived.cell{water}"), *size, &[]),
            };
            (Message::new(MessageKind::Warning, text).with_target(Some(MessageTarget::Cell(*entry))), UiSoundKey::Alert)
        }
        DefenceNotice::BoatSunk { cell, drowned, .. } => {
            let text = if *drowned == 0 {
                get("defence.boat_sunk.empty")
            } else {
                format_count("defence.boat_sunk", *drowned, &[])
            };
            (
                Message::new(MessageKind::Construction, text).with_target(Some(MessageTarget::Cell(*cell))),
                UiSoundKey::Notification,
            )
        }
        DefenceNotice::Killing { cell, .. } => (
            Message::new(MessageKind::Warning, get("defence.killing")).with_target(Some(MessageTarget::Cell(*cell))),
            UiSoundKey::Alert,
        ),
        DefenceNotice::RaidEnded { record, .. } => {
            let losses = &record.losses;
            let mut parts: Vec<String> = Vec::new();
            if losses.walkers_killed + losses.militia_killed != 0 {
                parts.push(format_count("defence.ended.killed", losses.walkers_killed + losses.militia_killed, &[]));
            }
            if losses.residents_lost != 0 {
                parts.push(format_count("defence.ended.residents", losses.residents_lost, &[]));
            }
            if losses.buildings_destroyed != 0 {
                parts.push(format_count("defence.ended.buildings", losses.buildings_destroyed, &[]));
            }
            let goods: u32 = losses.goods_taken.iter().sum();
            if goods != 0 {
                parts.push(format_count("defence.ended.goods", goods, &[]));
            }
            if losses.gold_taken != 0 {
                parts.push(format_count("defence.ended.gold", losses.gold_taken, &[]));
            }
            if record.palace_lost {
                parts.push(get("defence.ended.palace"));
            }
            let repelled = record.repelled() && parts.is_empty();
            let text = if repelled && record.fallen == 0 {
                get("defence.ended.untouched")
            } else if repelled {
                format_count("defence.ended.repelled", record.fallen, &[])
            } else {
                format("defence.ended", &[("losses", &parts.join(", "))])
            };
            let big = record.palace_lost || losses.residents_lost >= 10 || losses.buildings_destroyed >= 3;
            let popup = big.then(|| EventPopup {
                kicker: get("defence.kicker"),
                title: get("defence.ended.title"),
                text: text.clone(),
                icon: "warn".to_string(),
                lines: parts
                    .iter()
                    .take(crate::messages::MAX_EVENT_LINES)
                    .map(|part| EventLine { icon: "warn".to_string(), text: crate::floods::sentence_start(part) })
                    .collect(),
            });
            let kind = if repelled { MessageKind::Construction } else { MessageKind::Warning };
            (Message::new(kind, text).with_popup(popup), if repelled { UiSoundKey::Notification } else { UiSoundKey::Alert })
        }
    }
}
