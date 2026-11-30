// Minimap commands (docs/plans/minimap.md): read and set its state, reload its style, export its
// baked base.

use std::str::FromStr;

use common::{Color, Vec2, coords::Cell};
use engine::{cli, render::capture::CapturedImage, screenshot};
use serde::Deserialize;
use serde_json::{Value, json};
use strum::IntoEnumIterator;

use super::{CellParam, cell_json};
use crate::{
    automation::{CommandContext, CommandDef, CommandError, CommandResult, ParamDef, done, parse_params},
    menu::GameMenusMode,
    realm::{self, Realm},
    tile::minimap::{
        MINIMAP_ICON_DEFAULT_LIFETIME,
        MinimapIcon,
        MinimapLens,
        lens::{LensData, LensOffer},
        model::{LandmarkKind, MinimapWall},
        style,
    },
};

pub(super) const COMMANDS: &[CommandDef] = &[
    CommandDef {
        name: "minimap.state",
        help: "The minimap: open, lens and the lenses on offer, what the open lens shows (its legend, how many \
               buildings it colours, how many cells its heat field covers), zoom, visible cells, the cell at the \
               centre of its view, alerts, features and landmarks, the wall layer's pieces and gates, the baked texture's size and pixels per cell, the last bake's time, the widget's and the map area's sizes in points, and the style's realm.",
        params: &[],
        run: cmd_state,
    },
    CommandDef {
        name: "minimap.set",
        help: "Open or close the minimap, pick a lens, show or hide the building icons, set its zoom (stops the auto zoom) or centre its view on a cell.",
        params: &[
            ParamDef { name: "open", kind: "bool", required: false, help: "Show the minimap, or only its open button." },
            ParamDef { name: "lens", kind: "string", required: false, help: "city, sectors, water or risk." },
            ParamDef {
                name: "show_landmarks",
                kind: "bool",
                required: false,
                help: "Show the building icons in the City view, as the toggle does.",
            },
            ParamDef {
                name: "zoom",
                kind: "number",
                required: false,
                help: "1 shows the whole playable area; more zooms in.",
            },
            ParamDef {
                name: "auto_zoom",
                kind: "bool",
                required: false,
                help: "Zoom to about 95 visible cells, as on opening.",
            },
            ParamDef {
                name: "center",
                kind: "cell",
                required: false,
                help: "[x, y]: centre the view there (when zoomed in).",
            },
        ],
        run: cmd_set,
    },
    CommandDef {
        name: "minimap.alert",
        help: "Raise an alert at a cell, as the game's events do: a ping on the minimap, and an entry the alerts tool \
               goes to (kept 60 seconds).",
        params: &[ParamDef { name: "cell", kind: "cell", required: true, help: "[x, y]." }],
        run: cmd_alert,
    },
    CommandDef {
        name: "minimap.reload_style",
        help: "Load the minimap's style files again (assets/configs/ui/minimap/<realm>.json), e.g. after editing one. \
               The style follows the UI realm: realm= sets the UI realm override first, as ui.realm does. If a file \
               fails to load, nothing changes: the style, the realm and the override stay as they were.",
        params: &[ParamDef {
            name: "realm",
            kind: "string",
            required: false,
            help: "dailong, kambara, tampadesa, or auto to clear the override. Default: the UI realm now.",
        }],
        run: cmd_reload_style,
    },
    CommandDef {
        name: "minimap.export",
        help: "Save the minimap's baked base texture as a PNG, to compare with the mockups.",
        params: &[
            ParamDef {
                name: "path",
                kind: "string",
                required: false,
                help: "PNG file, relative to the directory the game was started from. Default: out/minimap.png.",
            },
            ParamDef {
                name: "inline",
                kind: "bool",
                required: false,
                help: "True returns the PNG as base64 (png_base64) instead of writing a file.",
            },
        ],
        run: cmd_export,
    },
];

fn cmd_state(context: &mut CommandContext, _params: Value) -> CommandResult {
    context.require_map()?;
    style::follow(realm::ui_realm_for(false).realm); // So "realm" reports the UI realm's style, after a ui.realm.
    done(minimap_state(context))
}

fn minimap_state(context: &CommandContext) -> Value {
    let minimap = context.session.tile_map().minimap();
    let view = minimap.view();
    let center = crate::tile::minimap::widget::world_to_cell(view.center);
    let size = minimap.size_in_cells();
    let texture = minimap.texture_size();
    let offer = LensOffer::new(context.session.sim().floods(), context.session.sim().defence());

    let landmarks: Vec<Value> = LandmarkKind::iter()
        .flat_map(|kind| {
            minimap
                .features()
                .iter()
                .filter(move |feature| feature.landmark == Some(kind))
                .map(move |feature| json!({ "kind": kind.to_string(), "cell": cell_json(feature.base_cell) }))
        })
        .collect();

    // The wall layer: the pieces drawn as lines and the gatehouses they run into.
    let (mut wall_pieces, mut gates) = (0, 0);
    for y in 0..size.height {
        for x in 0..size.width {
            match minimap.grid().wall(Cell::new(x, y)) {
                MinimapWall::Gate => gates += 1,
                MinimapWall::None => {}
                _ => wall_pieces += 1,
            }
        }
    }

    json!({
        "open": minimap.is_open(),
        "pointer_blocked": minimap.is_pointer_blocked(),
        "lens": minimap.lens().to_string(),
        "show_landmarks": minimap.shows_landmarks(),
        "lenses": MinimapLens::offered(offer).iter().map(|lens| lens.to_string()).collect::<Vec<_>>(),
        "lens_data": lens_data_json(minimap.lens_data()),
        "zoom": view.zoom,
        "auto_zoom": view.auto_zoom,
        "visible_cells": view.visible_cells(),
        "center_cell": [center.x.round() as i32, center.y.round() as i32],
        "alerts": minimap.alert_count(),
        "features": minimap.features().len(),
        "landmarks": landmarks,
        "walls": { "pieces": wall_pieces, "gates": gates },
        "map_size": [size.width, size.height],
        "texture_size": [texture.width, texture.height],
        "px_per_cell": minimap.px_per_cell(),
        "window_size": [minimap.layout().window.width(), minimap.layout().window.height()],
        "map_rect_size": [minimap.layout().map.width(), minimap.layout().map.height()],
        "last_bake_ms": minimap.last_bake_secs() * 1000.0,
        "realm": style::current_realm().to_string(),
    })
}

// What the open lens last computed (it refreshes while the minimap draws): its legend, how many
// buildings it colours, how many cells its heat field covers and how many single cells it marks
// (the Flood lens's dykes). Empty for City.
fn lens_data_json(data: &LensData) -> Value {
    json!({
        "lens": data.lens.to_string(),
        "legend": data.legend.iter().map(|(_, label)| label.as_str()).collect::<Vec<_>>(),
        "buildings": data.building_colors.len(),
        "heat_cells": data.values.iter().filter(|value| **value > 0).count(),
        "marks": data.cell_colors.len(),
    })
}

fn cmd_set(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        open: Option<bool>,
        lens: Option<String>,
        show_landmarks: Option<bool>,
        zoom: Option<f32>,
        auto_zoom: Option<bool>,
        center: Option<CellParam>,
    }

    let params: Params = parse_params(params)?;
    context.require_map()?;

    let lens = match &params.lens {
        Some(name) => {
            let offer = LensOffer::new(context.session.sim().floods(), context.session.sim().defence());
            let lens = MinimapLens::from_str(name).ok().filter(|lens| lens.is_offered(offer));
            Some(lens.ok_or_else(|| {
                let names: Vec<String> = MinimapLens::offered(offer).iter().map(|lens| lens.to_string()).collect();
                CommandError::invalid_params(format!(
                    "Unknown lens '{name}', or one this game doesn't offer. Lenses: {}.",
                    names.join(", ")
                ))
            })?)
        }
        None => None,
    };
    if let Some(zoom) = params.zoom
        && !(zoom.is_finite() && zoom >= 1.0)
    {
        return Err(CommandError::invalid_params(format!("Zoom must be 1 or more, got {zoom}.")));
    }
    if let Some(center) = params.center {
        context.require_cell_in_map(center.0)?;
    }

    let minimap = context.session.tile_map_mut().minimap_mut();
    if let Some(open) = params.open {
        minimap.set_open(open);
    }
    if let Some(lens) = lens {
        minimap.set_lens(lens);
    }
    if let Some(show) = params.show_landmarks {
        minimap.set_show_landmarks(show);
    }
    if let Some(auto_zoom) = params.auto_zoom {
        minimap.view_mut().auto_zoom = auto_zoom;
    }
    if let Some(zoom) = params.zoom {
        let view = minimap.view_mut();
        view.auto_zoom = false;
        view.set_zoom(zoom);
    }
    if let Some(center) = params.center {
        let view = minimap.view_mut();
        view.auto_scroll = false; // Or it scrolls back to the camera.
        view.center_on_cell(Vec2::new(center.0.x as f32, center.0.y as f32));
    }

    done(minimap_state(context))
}

fn cmd_alert(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        cell: CellParam,
    }

    let params: Params = parse_params(params)?;
    context.require_map()?;
    context.require_cell_in_map(params.cell.0)?;

    let minimap = context.session.tile_map_mut().minimap_mut();
    minimap.push_icon(MinimapIcon::Alert, params.cell.0, Color::white(), MINIMAP_ICON_DEFAULT_LIFETIME);
    done(json!({ "alerts": minimap.alert_count() }))
}

fn cmd_reload_style(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        realm: Option<String>,
    }

    let params: Params = parse_params(params)?;

    // The override the realm= asks for goes in first, so the UI realm is the one to reload, and
    // comes out again if the reload fails: a failure changes nothing.
    let previous_override = realm::override_realm();
    match params.realm.as_deref() {
        Some("auto") => realm::set_override(None),
        Some(name) => realm::set_override(Some(Realm::parse(name).map_err(CommandError::invalid_params)?)),
        None => {}
    }

    let in_home_menu = context.session.current_menus_mode() == Some(GameMenusMode::Home);
    match style::reload(realm::ui_realm_for(in_home_menu).realm) {
        Ok(realm) => done(json!({ "realm": realm.to_string() })),
        Err(err) => {
            realm::set_override(previous_override);
            Err(CommandError::failed(err))
        }
    }
}

fn cmd_export(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        path: Option<String>,
        #[serde(default)]
        inline: bool,
    }

    let params: Params = parse_params(params)?;
    context.require_map()?;

    let (pixels, size) = context.session.tile_map_mut().minimap_mut().baked_pixels();
    let image = CapturedImage { size, scale: Vec2::one(), pixels: pixels.to_vec() };
    let png = screenshot::encode_png(&image).map_err(CommandError::failed)?;

    let mut reply = json!({ "size": [size.width, size.height] });
    if params.inline {
        reply["png_base64"] = json!(screenshot::base64_encode(&png));
    } else {
        let path = cli::resolve_launch_path(std::path::Path::new(params.path.as_deref().unwrap_or("out/minimap.png")));
        let write = || -> std::io::Result<()> {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&path, &png)
        };
        write().map_err(|err| CommandError::failed(format!("Can't write {}: {err}", path.display())))?;
        reply["path"] = json!(path.display().to_string());
    }
    done(reply)
}
