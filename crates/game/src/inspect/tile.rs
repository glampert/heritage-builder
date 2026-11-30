// The inspector's props and terrain (inspector-terrain-<realm>.jpg): a description, what a prop
// holds, and whether it can be cleared (clearing is free; a road or a vacant lot leaves grass).

use engine::ui::text::{self, UiTextCategory};

use super::{
    Action,
    ActionKind,
    InspectIcon,
    InspectReport,
    InspectTarget,
    PanelKind,
    Section,
    ValueRow,
    building,
    t,
    tc,
    tf,
};
use crate::{
    farms::WaterSource,
    menu::TilePlacement,
    prop::Prop,
    sim::SimContext,
    tile::{Tile, TileKind, bridge, rubble},
};

fn description(tile: &Tile) -> Option<Section> {
    let text = text::find_str(UiTextCategory::TileDescription, tile.tile_def().hash).unwrap_or("");
    (!text.is_empty()).then(|| Section::Text { text: text.to_string() })
}

fn size_text(tile: &Tile) -> String {
    let size = tile.tile_def().size_in_cells();
    format!("{}×{}", size.width, size.height)
}

fn clearing(tile: &Tile, leaves_grass: bool) -> Section {
    let mut rows = vec![ValueRow { label: t("clear.cost"), value: t("clear.free"), warn: false }];
    if bridge::is_bridge_def(tile.tile_def()) {
        rows.push(ValueRow { label: t("clear.leaves"), value: t("clear.water"), warn: false });
    } else if leaves_grass {
        rows.push(ValueRow { label: t("clear.leaves"), value: t("clear.grass"), warn: false });
    }
    let is_canal = crate::tile::water::is_canal_def(tile.tile_def());
    if !tile.is(TileKind::Terrain) || tile.tile_def().is_road() || is_canal {
        let blocks = if tile.tile_def().is_road() { t("clear.blocks_building") } else { t("clear.blocks_both") };
        rows.push(ValueRow { label: t("clear.blocks"), value: blocks, warn: false });
    }
    Section::Values { title: t("clear.title"), note: None, rows }
}

pub(super) fn read_prop(_context: &SimContext, prop: &Prop, tile: &Tile) -> InspectReport {
    let mut sections = Vec::new();
    sections.extend(description(tile));
    if prop.is_harvestable() && !prop.harvestable_resource().is_empty() {
        let kind = prop.harvestable_resource();
        sections.push(Section::Values {
            title: t("prop.holds"),
            note: None,
            rows: vec![ValueRow {
                label: building::good_name(kind),
                value: tc("production.units", i64::from(prop.harvestable_amount()), &[(
                    "good",
                    &building::good_name(kind).to_lowercase(),
                )]),
                warn: false,
            }],
        });
    }
    sections.push(clearing(tile, false));
    InspectReport {
        target: InspectTarget::Prop { cell: tile.base_cell() },
        panel: PanelKind::Prop,
        icon: InspectIcon::Sprite,
        name: building::sentence_case(&prop.name().to_lowercase()),
        subtitle: format!("{} · {}", t("kind.woodland"), size_text(tile)),
        status: None,
        sections,
        actions: vec![Action::new(ActionKind::Clear, "action.clear")],
        wide: false,
    }
}

// A rice field (crate::farms): its farmstead, its crop and its land.
pub(super) fn read_field(context: &SimContext, tile: &Tile) -> Option<InspectReport> {
    let field = crate::farms::field_report(context, tile.base_cell())?;
    let month_of = |ordinal: u32| (ordinal % 12 + 1).to_string();
    let crop = match (field.sown, field.reaped_in) {
        _ if field.flooded => match crate::floods::recedes_in(context) {
            Some(month) => tf("field.crop.flooded", &[("month", &month_of(month))]),
            None => t("field.crop.flooded_now"),
        },
        (Some(sown), Some(reaped)) => tf("field.crop.growing", &[("sown", &month_of(sown)), ("reaped", &month_of(reaped))]),
        _ if field.farmstead.is_none() => t("field.crop.no_farmstead"),
        _ if !field.tended => t("field.crop.untended"),
        _ => t("field.crop.fallow"),
    };
    let farmstead = match field.farmstead_cell {
        Some(cell) => tf("field.farmstead.at", &[("cell", &format!("{}, {}", cell.x, cell.y))]),
        None => t("field.farmstead.none"),
    };
    let water = match field.water {
        Some(WaterSource::River) => t("field.water.river"),
        Some(WaterSource::Gate(cell)) => tf("field.water.gate", &[("cell", &format!("{}, {}", cell.x, cell.y))]),
        None => t("field.water.rains"),
    };
    let mut rows = vec![
        ValueRow { label: t("field.farmstead"), value: farmstead, warn: field.farmstead.is_none() },
        ValueRow { label: t("field.stage"), value: t(&format!("field.stage.{}", field.stage.name())), warn: false },
        ValueRow { label: t("field.crop"), value: crop, warn: field.flooded },
        ValueRow { label: t("field.water"), value: water, warn: false },
    ];
    // The land's fertility: a meter of its own while the river floods, else one plain line.
    let land = land_sections(context, tile);
    if land.is_empty() {
        let fertility = context.floods().fertility_at(field.cell);
        rows.push(ValueRow {
            label: t("field.land"),
            value: tf("field.fertility", &[("value", &fertility.to_string())]),
            warn: false,
        });
    }
    let mut sections = vec![Section::Values { title: t("field.title"), note: None, rows }];
    sections.extend(land);
    sections.extend(description(tile));
    Some(InspectReport {
        target: InspectTarget::Terrain { cell: tile.base_cell() },
        panel: PanelKind::Terrain,
        icon: InspectIcon::Sprite,
        name: building::sentence_case(tile.name()),
        subtitle: format!("{} · {}", t("kind.field"), size_text(tile)),
        status: None,
        sections,
        actions: vec![Action::new(ActionKind::Clear, "action.clear")],
        wide: false,
    })
}

// The land's fertility (docs/plans/seasons-floods.md, §5), a meter, while the river floods: what
// its harvests are worth, and what takes and gives it (without floods it isn't kept, and every cell
// is the same). For a field, and for land a field could go on.
fn land_sections(context: &SimContext, tile: &Tile) -> Vec<Section> {
    if !context.floods().is_enabled() {
        return Vec::new();
    }
    let cell = tile.base_cell();
    let fertility = context.floods().fertility_at(cell);
    let factor = context.floods().yield_factor_at(cell);
    vec![
        Section::Progress {
            title: t("land.title"),
            note: tf("land.note", &[("factor", &format!("{factor:.1}"))]),
            value: fertility as f32 / crate::sim::floods::MAX_FERTILITY as f32,
        },
        Section::Text { text: t("land.text") },
    ]
}

// The flood's section for a cell under water (crate::floods): when the water goes.
fn flood_section(context: &SimContext, tile: &Tile) -> Option<Section> {
    if !context.floods().is_flooded(tile.base_cell()) {
        return None;
    }
    let month = crate::floods::recedes_in(context)? % 12 + 1;
    Some(Section::Values {
        title: t("flood.title"),
        note: None,
        rows: vec![
            ValueRow {
                label: t("flood.water"),
                value: tf("flood.under_water", &[("month", &month.to_string())]),
                warn: true,
            },
            ValueRow { label: t("flood.refuses"), value: t("flood.refused"), warn: false },
        ],
    })
}

// A dyke's section (crate::floods): its wear and when a builder last walked it, while the river
// floods; without floods a dyke is a road and says nothing more.
fn dyke_section(context: &SimContext, tile: &Tile) -> Option<Section> {
    if !tile.tile_def().blocks_floods || !context.floods().is_enabled() {
        return None;
    }
    let floods = context.floods();
    let cell = tile.base_cell();
    let wear = floods.wear_at(cell).round() as i64;
    let worn = floods.wear_at(cell) >= crate::config::GameConfigs::get().sim.floods.worn_wear;
    let walked = match floods.dyke(cell).and_then(|dyke| dyke.walked) {
        Some(month) => {
            let ago = crate::farms::current_month(context).saturating_sub(month);
            if ago == 0 { t("dyke.walked_this_month") } else { tc("dyke.walked_ago", i64::from(ago), &[]) }
        }
        None => t("dyke.never_walked"),
    };
    Some(Section::Values {
        title: t("dyke.title"),
        note: Some(t("dyke.note")),
        rows: vec![
            ValueRow { label: t("dyke.wear"), value: tf("dyke.wear_value", &[("wear", &wear.to_string())]), warn: worn },
            ValueRow { label: t("dyke.builder"), value: walked, warn: false },
        ],
    })
}

// A canal's section (crate::farms::irrigation): where its water comes from, or that it's dry. A
// moat's and a bridge's over either too.
fn canal_section(context: &SimContext, tile: &Tile) -> Option<Section> {
    if !crate::tile::water::is_canal(context.tile_map(), tile.base_cell()) {
        return None;
    }
    let irrigation = crate::farms::Irrigation::read(context.world(), context.tile_map());
    let source = irrigation.source(tile.base_cell());
    let water = match source {
        Some(WaterSource::River) => t("canal.water.river"),
        Some(WaterSource::Gate(cell)) => tf("canal.water.gate", &[("cell", &format!("{}, {}", cell.x, cell.y))]),
        None => t("canal.water.dry"),
    };
    Some(Section::Values {
        title: t("canal.title"),
        note: Some(t("canal.note")),
        rows: vec![ValueRow { label: t("canal.water"), value: water, warn: source.is_none() }],
    })
}

// A wall piece (crate::defence, tile::wall): its condition against its tier's strength, and when a
// builder last mended it.
pub(super) fn read_wall(context: &SimContext, tile: &Tile) -> InspectReport {
    let cell = tile.base_cell();
    let rules = &crate::config::GameConfigs::get().sim.defence;
    let mut sections = Vec::new();
    if let Some(wall) = context.defence().wall_at(cell) {
        let mended = match wall.repaired {
            Some(month) => {
                let ago = crate::farms::current_month(context).saturating_sub(month);
                if ago == 0 { t("wall.mended_this_month") } else { tc("wall.mended_ago", i64::from(ago), &[]) }
            }
            None => t("wall.never_mended"),
        };
        sections.push(Section::Values {
            title: t("wall.title"),
            note: Some(t("wall.note")),
            rows: vec![
                ValueRow {
                    label: t("wall.condition"),
                    value: tf("wall.condition_value", &[
                        ("condition", &(wall.condition.round() as i64).to_string()),
                        ("strength", &(wall.strength(rules).round() as i64).to_string()),
                    ]),
                    warn: wall.is_damaged(rules),
                },
                ValueRow { label: t("wall.builders"), value: mended, warn: false },
            ],
        });
    }
    sections.extend(description(tile));
    sections.push(clearing(tile, false));
    InspectReport {
        target: InspectTarget::Terrain { cell },
        panel: PanelKind::Terrain,
        icon: InspectIcon::Sprite,
        name: building::sentence_case(&tile.name().replace('_', " ")),
        subtitle: format!("{} · {}", t("kind.wall"), size_text(tile)),
        status: None,
        sections,
        actions: vec![Action::new(ActionKind::Clear, "action.clear")],
        wide: false,
    }
}

// A bridge's section (tile::bridge): what it crosses, its span, and that no ship passes under it.
fn bridge_section(context: &SimContext, tile: &Tile) -> Option<Section> {
    let under = bridge::Under::of_bridge(tile.tile_def())?;
    let crosses = match under {
        bridge::Under::River => t("bridge.crosses.river"),
        bridge::Under::Canal => t("bridge.crosses.canal"),
        bridge::Under::Moat => t("bridge.crosses.moat"),
    };
    let span = bridge::span_at(context.tile_map(), tile.base_cell()).len();
    Some(Section::Values {
        title: t("bridge.title"),
        note: Some(t("bridge.note")),
        rows: vec![ValueRow { label: t("bridge.crosses"), value: crosses, warn: false }, ValueRow {
            label: t("bridge.span"),
            value: tc("bridge.span_value", span as i64, &[]),
            warn: false,
        }],
    })
}

pub(super) fn read_terrain(context: &SimContext, tile: &Tile) -> InspectReport {
    let def = tile.tile_def();
    let is_canal = crate::tile::water::is_canal_def(def);
    let kind_key = if rubble::is_rubble_def(def) {
        "kind.rubble"
    } else if bridge::is_bridge_def(def) {
        "kind.bridge"
    } else if crate::tile::water::is_moat_def(def) {
        "kind.moat"
    } else if is_canal {
        "kind.canal"
    } else if def.blocks_floods {
        "kind.dyke"
    } else if def.is_road() {
        "kind.road"
    } else if def.is_vacant_lot() {
        "kind.vacant_lot"
    } else if tile.is(TileKind::Vegetation) {
        "kind.woodland"
    } else if tile.is(TileKind::Rocks) {
        "kind.rocks"
    } else if tile.path_kind().intersects(crate::pathfind::NodeKind::Water) {
        "kind.water"
    } else {
        "kind.land"
    };
    let can_clear = TilePlacement::can_clear(tile);
    let mut sections = Vec::new();
    sections.extend(description(tile));
    sections.extend(bridge_section(context, tile));
    sections.extend(canal_section(context, tile));
    sections.extend(dyke_section(context, tile));
    sections.extend(flood_section(context, tile));
    if kind_key == "kind.land" || kind_key == "kind.vacant_lot" {
        sections.extend(land_sections(context, tile));
    }
    if can_clear {
        sections.push(clearing(tile, def.is_road() || def.is_vacant_lot() || is_canal));
    }
    InspectReport {
        target: InspectTarget::Terrain { cell: tile.base_cell() },
        panel: PanelKind::Terrain,
        icon: InspectIcon::Sprite,
        name: building::sentence_case(tile.name()),
        subtitle: format!("{} · {}", t(kind_key), size_text(tile)),
        status: None,
        sections,
        actions: if can_clear { vec![Action::new(ActionKind::Clear, "action.clear")] } else { Vec::new() },
        wide: false,
    }
}
