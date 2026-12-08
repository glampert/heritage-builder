// The map design rule (GDD 5.1.1; docs/plans/missions-1-5.md, Phase 1): every mission can bootstrap
// itself. Each construction material a building it offers needs must be made by a producer it
// offers that costs gold only, whose inputs are come by the same way; sold by a trade partner open
// from the start; or held in its map's starting stock, enough for that building. Checked for the
// missions that list unlocks (a campaign without them offers every tile, whatever its map holds).
//
// It doesn't look at the map's land: a lumberyard needs trees, a clay pit water, a quarry rocks, and
// the map's author sees to those.

use super::config::{CampaignConfigs, CampaignDef, MissionDef, MissionMap};
use crate::{building::config::BuildingConfigs, sim::resources::ResourceKind, tile::sets::TileSets};

// What's wrong with each mission's bootstrap, worded for the log.
pub fn problems(configs: &CampaignConfigs) -> Vec<String> {
    let mut problems = Vec::new();
    for campaign in &configs.campaigns {
        for (index, mission) in campaign.missions.iter().enumerate() {
            let Some(offered) = campaign.offered_tiles(index) else {
                continue;
            };
            for problem in mission_problems(campaign, mission, &offered) {
                problems.push(format!("campaign '{}', mission {}: {problem}", campaign.id, index + 1));
            }
        }
    }
    problems
}

fn mission_problems(campaign: &CampaignDef, mission: &MissionDef, offered: &[&str]) -> Vec<String> {
    let stock = starting_stock(mission);
    let imported = imports(campaign, mission);
    let available = stock.iter().fold(imported, |all, (kind, _)| all | *kind);

    // What the producers it offers make, from what's to hand, until nothing more comes.
    let producers: Vec<_> = BuildingConfigs::get()
        .producer_configs()
        .iter()
        .filter(|config| offered.contains(&config.tile_def_name.as_str()))
        .filter(|config| tile_materials(&config.tile_def_name).is_empty())
        .collect();
    let mut made = ResourceKind::empty();
    loop {
        let before = made;
        for config in &producers {
            let inputs_to_hand = config.resources_required.iter().all(|input| input.intersects(available | made));
            if inputs_to_hand && !config.production_output.is_empty() {
                made |= config.production_output;
            }
        }
        if made == before {
            break;
        }
    }

    let mut problems = Vec::new();
    for tile in offered {
        for (kind, needed) in tile_materials(tile) {
            let in_stock = stock.iter().find(|(stocked, _)| *stocked == kind).map_or(0, |(_, count)| *count);
            if !made.intersects(kind) && !imported.intersects(kind) && in_stock < needed {
                problems.push(format!(
                    "'{tile}' needs {needed} {}, which no producer it offers makes, no partner open from the start sells and its starting stock holds {in_stock} of.",
                    kind.name()
                ));
            }
        }
    }
    problems
}

// The construction materials the tile named `tile` needs.
fn tile_materials(tile: &str) -> Vec<(ResourceKind, u32)> {
    TileSets::get()
        .find_tile_def_in_any_layer(tile)
        .map(|tile_def| tile_def.materials.iter().map(|item| (item.kind, item.count)).collect())
        .unwrap_or_default()
}

// The goods the mission's map's stores start with, summed.
fn starting_stock(mission: &MissionDef) -> Vec<(ResourceKind, u32)> {
    let mut stock: Vec<(ResourceKind, u32)> = Vec::new();
    if let MissionMap::Map { map } = &mission.map
        && let Ok(file) = crate::map::load(map)
    {
        for store in &file.stock {
            for (name, count) in &store.goods {
                if let Some(kind) = ResourceKind::from_name(name) {
                    match stock.iter_mut().find(|(stocked, _)| *stocked == kind) {
                        Some((_, total)) => *total += count,
                        None => stock.push((kind, *count)),
                    }
                }
            }
        }
    }
    stock
}

// The goods the partners open from the mission's start sell.
fn imports(campaign: &CampaignDef, mission: &MissionDef) -> ResourceKind {
    let Some(trade) = &mission.trade else {
        return ResourceKind::empty();
    };
    let map_name = campaign.world_map.clone().unwrap_or_else(|| campaign.id.clone());
    let Some(world_map) = crate::trade::world_map(&map_name) else {
        return ResourceKind::empty();
    };
    let mut goods = ResourceKind::empty();
    for partner in trade.partners.iter().filter(|partner| partner.open) {
        if let Some(terms) = crate::trade::terms_on(world_map, partner) {
            for good in &terms.sells {
                goods |= good.good;
            }
        }
    }
    goods
}
