// UI automation commands: list the game's widgets, click them and set their values by name, open
// or close dialogs, and list the UI sounds played. Widgets come from the engine's widget registry
// (engine::ui::registry), which records what the retained widgets drew each frame. These commands
// turn it on; the first one waits a frame for it to fill.

use common::{Rect, Vec2};
use engine::{
    app::input::MouseButton,
    automation::input::{self as gestures, GestureId},
    ui::{
        UiWidgetInfo,
        sound::{self, UiSoundKey},
    },
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use strum::IntoEnumIterator;

use crate::{
    automation::{
        CommandContext,
        CommandDef,
        CommandError,
        CommandResult,
        ErrorCode,
        ParamDef,
        done,
        parse_params,
        pending,
    },
    menu::{
        GameMenusMode,
        dialog::{self, DialogMenuKind},
        skin,
    },
    realm::{self, Realm},
};

pub(super) const COMMANDS: &[CommandDef] = &[
    CommandDef {
        name: "ui.tree",
        help: "The game's widgets drawn last frame: path, kind, label, rect [x, y, width, height] in window points, \
               enabled, value, and visible: false if scrolled out of view. Use the paths with ui.click and ui.set.",
        params: &[
            ParamDef {
                name: "filter",
                kind: "string",
                required: false,
                help: "Only widgets whose path contains this (any case).",
            },
            ParamDef {
                name: "kind",
                kind: "string",
                required: false,
                help: "Only this kind, e.g. text_button, sprite_button.",
            },
            ParamDef {
                name: "fields",
                kind: "array",
                required: false,
                help: "Only these fields of each widget, e.g. [\"path\", \"kind\", \"value\"]. Fields: path, kind, label, \
                       tooltip, rect, enabled, hovered, visible, value.",
            },
        ],
        run: cmd_tree,
    },
    CommandDef {
        name: "ui.click",
        help: "Click a widget by path, with the simulated mouse: hover, press, release, as a player would. Fails if \
               another widget, menu or window covers it.",
        params: &[
            ParamDef {
                name: "path",
                kind: "string",
                required: true,
                help: "Widget path from ui.tree, the end of one (e.g. \"Custom Game\"), or its tooltip.",
            },
            ParamDef { name: "button", kind: "string", required: false, help: "left (default) or right." },
        ],
        run: cmd_click,
    },
    CommandDef {
        name: "ui.hover",
        help: "Move the simulated mouse onto a widget and leave it there, e.g. to show its tooltip. Fails if another \
               widget, menu or window covers it.",
        params: &[ParamDef {
            name: "path",
            kind: "string",
            required: true,
            help: "Widget path from ui.tree, the end of one (e.g. \"Custom Game\"), or its tooltip.",
        }],
        run: cmd_hover,
    },
    CommandDef {
        name: "ui.drag",
        help: "Drag with the simulated mouse from a widget's middle by an offset: hover it, press, move over some \
               frames, release, as a player would (e.g. to pan the world map). Fails if another widget, menu or window \
               covers it.",
        params: &[
            ParamDef {
                name: "path",
                kind: "string",
                required: true,
                help: "Widget path from ui.tree, the end of one (e.g. \"WorldMap/map\"), or its tooltip.",
            },
            ParamDef { name: "by", kind: "point", required: true, help: "[dx, dy]: how far to drag, in window points." },
            ParamDef { name: "button", kind: "string", required: false, help: "left (default) or right." },
            ParamDef { name: "frames", kind: "int", required: false, help: "Frames to move over. Default 10." },
        ],
        run: cmd_drag,
    },
    CommandDef {
        name: "ui.set",
        help: "Set a checkbox, toggle, slider, number or text input, dropdown, list, tab bar, step selector, or the dev \
               editor's tile palette, through the widget's own update.",
        params: &[
            ParamDef { name: "path", kind: "string", required: true, help: "Widget path from ui.tree, or the end of one." },
            ParamDef {
                name: "value",
                kind: "any",
                required: true,
                help: "Bool, number, text, a list item's, tab's or step's text or index, or a palette tile's label or name.",
            },
        ],
        run: cmd_set,
    },
    CommandDef {
        name: "ui.reload_styles",
        help: "Load the developer UI's style file again (assets/configs/ui/styles/dev.json), e.g. after editing it; \
               the skins' styles stay as loaded (ui.reload_skin reads those). Keeps the current styles if one fails \
               to load. An error on web, which reads each file only once.",
        params: &[],
        run: cmd_reload_styles,
    },
    CommandDef {
        name: "ui.reload_skin",
        help: "Load the UI skin files again (assets/configs/ui/skins/), e.g. after editing one: their styles, \
               sprite paths, borders and sounds, and rebuild the dialogs and HUD with them from the next frame. \
               Keeps the current skins if one fails to load. Loaded images stay cached, so an image changed under \
               the same path needs a restart. The web build can read a file only once, so there it only rebuilds \
               the menus with the skins as loaded at boot.",
        params: &[],
        run: cmd_reload_skin,
    },
    CommandDef {
        name: "ui.realm",
        help: "The realm whose look the UI shows and why (source): override, campaign (in game, the active \
               campaign's), custom_game (in game, the custom game's), profile (in \
               the menus, the latest the profile reached) or default (Đại Long). realm= sets the override, which wins \
               over the game's choice; auto clears it.",
        params: &[ParamDef {
            name: "realm",
            kind: "string",
            required: false,
            help: "dailong, kambara, tampadesa, or auto to follow the game again. Default: leave it as it is.",
        }],
        run: cmd_realm,
    },
    CommandDef {
        name: "ui.sounds",
        help: "The UI sound roles played lately, oldest first, with their frame and file (null for a role mapped to \
               no file): those past their cooldown and exclusivity, recorded with or without an audio device. Keeps \
               the last 64. With an audio device, a sound still playing holds back the next (exclusivity), so the \
               list can vary; CI has none.",
        params: &[
            ParamDef {
                name: "roles",
                kind: "string[]",
                required: false,
                help: "Only these roles, e.g. [\"dialog_opened\", \"dialog_closed\"].",
            },
            ParamDef {
                name: "clear",
                kind: "bool",
                required: false,
                help: "Empty the list, every role's, after reading it.",
            },
            ParamDef {
                name: "mapping",
                kind: "bool",
                required: false,
                help: "Also give each role's file (assets/sounds/sfx/ui/...), or null if it plays nothing.",
            },
        ],
        run: cmd_sounds,
    },
    CommandDef {
        name: "ui.toasts",
        help: "The toasts showing, oldest first: each one's text and the seconds it has left. A failed placement \
               shows why in one (menu::refusals).",
        params: &[ParamDef { name: "clear", kind: "bool", required: false, help: "Take them all away after reading them." }],
        run: cmd_toasts,
    },
    CommandDef {
        name: "ui.layout_issues",
        help: "The widgets drawn last frame that fall outside their menu's content area or overlap a sibling, and their \
               count. For the retail screens: the developer windows have no content area.",
        params: &[],
        run: cmd_layout_issues,
    },
    CommandDef { name: "dialog.list", help: "The game's dialogs, and which are open.", params: &[], run: cmd_dialog_list },
    CommandDef { name: "dialog.current", help: "The dialog on top, or null.", params: &[], run: cmd_dialog_current },
    CommandDef {
        name: "dialog.open",
        help: "Open a dialog, closing the others except the home menu, e.g. CustomGame, LoadGame, MainSettings. A \
           story sequence playing (StoryComic) is dropped, not ended, as story.play drops it. StoryComic opens \
           in the home and in-game menus only.",
        params: &[ParamDef { name: "name", kind: "string", required: true, help: "Dialog name, see dialog.list." }],
        run: cmd_dialog_open,
    },
    CommandDef {
        name: "dialog.close",
        help: "Close a dialog, or the one on top.",
        params: &[ParamDef {
            name: "name",
            kind: "string",
            required: false,
            help: "Dialog name. Default: the current one.",
        }],
        run: cmd_dialog_close,
    },
];

// The fields widget_json can give a widget, for ui.tree's `fields`.
const WIDGET_FIELDS: &[&str] = &["path", "kind", "label", "tooltip", "rect", "enabled", "hovered", "visible", "value"];

const SETTABLE_KINDS: &[&str] = &[
    "checkbox",
    "toggle",
    "slider",
    "int_input",
    "float_input",
    "text_input",
    "dropdown",
    "item_list",
    "tab_bar",
    "step_selector",
    "tile_palette",
];

// How long ui.click and ui.set look for a widget that isn't there (yet), e.g. in a dialog that
// opens on the next frame.
const FIND_WIDGET_TIMEOUT_FRAMES: u64 = 30;

// How long ui.click waits, once the cursor is on a widget, for the widget to report it's hovered.
const HOVER_TIMEOUT_FRAMES: u64 = 3;

// How many times ui.click follows a widget that moves while the cursor goes to it.
const MAX_HOVER_MOVES: u32 = 3;

// How long ui.click waits for a widget scrolled out of view to scroll into it.
const REVEAL_TIMEOUT_FRAMES: u64 = 5;

// ----------------------------------------------
// Registry access
// ----------------------------------------------

// The frame from which the registry holds a full frame of widgets. Turns it on if needed.
fn registry_ready_frame(context: &mut CommandContext) -> u64 {
    let ui_sys = context.engine.ui_system();
    if ui_sys.is_widget_registry_enabled() {
        context.frame()
    } else {
        ui_sys.set_widget_registry_enabled(true);
        context.frame() + 1 // Widgets record during this frame's draw.
    }
}

fn widget_json(widget: &UiWidgetInfo) -> Value {
    let rect = widget.rect;
    let mut json = json!({
        "path": widget.path,
        "kind": widget.kind,
        "rect": [rect.x(), rect.y(), rect.width(), rect.height()],
        "enabled": widget.enabled,
    });

    if !widget.label.is_empty() && !widget.path.ends_with(&widget.label) {
        json["label"] = json!(widget.label);
    }
    if let Some(tooltip) = &widget.tooltip {
        json["tooltip"] = json!(tooltip);
    }
    if widget.hovered {
        json["hovered"] = json!(true);
    }
    if !widget.visible {
        json["visible"] = json!(false);
    }
    if let Some(value) = &widget.value {
        json["value"] = value.clone();
    }

    json
}

// find_widget, giving a missing widget until `deadline_frame` to appear. None: keep waiting.
fn find_widget_by(context: &CommandContext, query: &str, deadline_frame: u64) -> Option<Result<UiWidgetInfo, CommandError>> {
    match find_widget(context, query) {
        Err(err) if err.code == ErrorCode::NotFound && context.frame() < deadline_frame => None,
        result => Some(result),
    }
}

// Finds one widget: by exact path, then by the end of a path, a label or a tooltip (any case).
fn find_widget(context: &CommandContext, query: &str) -> Result<UiWidgetInfo, CommandError> {
    let widgets = context.engine.ui_system().widgets();

    if let Some(widget) = widgets.iter().find(|widget| widget.path == query) {
        return Ok(widget.clone());
    }

    let query_lower = query.to_lowercase();
    let suffix = format!("/{query_lower}");
    let matches: Vec<&UiWidgetInfo> = widgets
        .iter()
        .filter(|widget| widget.kind != "menu_content") // A menu's content area: by its full path only.
        .filter(|widget| {
            let path = widget.path.to_lowercase();
            path == query_lower
                || path.ends_with(&suffix)
                || widget.label.to_lowercase() == query_lower
                || widget.tooltip.as_ref().is_some_and(|tooltip| tooltip.to_lowercase() == query_lower)
        })
        .collect();

    match matches.as_slice() {
        [widget] => Ok((*widget).clone()),
        [] => Err(CommandError::not_found(format!("No widget matches '{query}'. ui.tree lists them."))),
        _ => {
            let paths: Vec<&str> = matches.iter().take(10).map(|widget| widget.path.as_str()).collect();
            Err(CommandError::invalid_params(format!(
                "'{query}' matches several widgets: {}. Give a full path.",
                paths.join(", ")
            )))
        }
    }
}

// ----------------------------------------------
// Commands
// ----------------------------------------------

fn cmd_tree(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        filter: Option<String>,
        kind: Option<String>,
        fields: Option<Vec<String>>,
    }

    let params: Params = parse_params(params)?;
    if let Some(unknown) = params.fields.iter().flatten().find(|field| !WIDGET_FIELDS.contains(&field.as_str())) {
        return Err(CommandError::invalid_params(format!(
            "No widget field '{unknown}'. Fields: {}.",
            WIDGET_FIELDS.join(", ")
        )));
    }

    let ready_frame = registry_ready_frame(context);
    let filter = params.filter.map(|filter| filter.to_lowercase());

    pending(move |context| {
        if context.frame() < ready_frame {
            return None;
        }

        let widgets: Vec<Value> = context
            .engine
            .ui_system()
            .widgets()
            .iter()
            .filter(|widget| filter.as_deref().is_none_or(|filter| widget.path.to_lowercase().contains(filter)))
            .filter(|widget| params.kind.as_deref().is_none_or(|kind| widget.kind == kind))
            .map(widget_json)
            .map(|mut json| {
                if let (Some(fields), Value::Object(object)) = (&params.fields, &mut json) {
                    object.retain(|key, _| fields.contains(key));
                }
                json
            })
            .collect();

        let window_size = context.engine.app().window_size();
        Some(Ok(json!({ "window_size": [window_size.width, window_size.height], "widgets": widgets })))
    })
}

fn cmd_click(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        path: String,
        button: Option<String>,
    }

    let params: Params = parse_params(params)?;
    let button = parse_button(params.button.as_deref())?;
    point_at_widget(context, params.path, PointerAction::Click(button))
}

fn cmd_hover(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        path: String,
    }

    let params: Params = parse_params(params)?;
    point_at_widget(context, params.path, PointerAction::Hover)
}

fn cmd_drag(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        path: String,
        by: [f32; 2],
        button: Option<String>,
        frames: Option<u32>,
    }

    let params: Params = parse_params(params)?;
    let button = parse_button(params.button.as_deref())?;
    let frames = params.frames.unwrap_or(10);
    if !(1..=600).contains(&frames) {
        return Err(CommandError::invalid_params(format!("frames must be from 1 to 600, got {frames}.")));
    }
    if !params.by.iter().all(|value| value.is_finite()) {
        return Err(CommandError::invalid_params("by must be two finite numbers."));
    }
    point_at_widget(context, params.path, PointerAction::Drag { button, by: Vec2::new(params.by[0], params.by[1]), frames })
}

fn parse_button(button: Option<&str>) -> Result<MouseButton, CommandError> {
    match button.unwrap_or("left").parse::<MouseButton>() {
        Ok(button @ (MouseButton::Left | MouseButton::Right)) => Ok(button),
        _ => Err(CommandError::invalid_params("button must be left or right.")),
    }
}

// What point_at_widget does once the cursor is on the widget: ui.hover stays there, ui.click
// clicks, ui.drag presses there and drags by an offset.
#[derive(Copy, Clone)]
enum PointerAction {
    Hover,
    Click(MouseButton),
    Drag { button: MouseButton, by: Vec2, frames: u32 },
}

fn point_at_widget(context: &mut CommandContext, path: String, action: PointerAction) -> CommandResult {
    let ready_frame = registry_ready_frame(context);
    let deadline_frame = ready_frame + FIND_WIDGET_TIMEOUT_FRAMES;
    let mut step = ClickStep::Find { reveal_deadline_frame: None };

    pending(move |context| match &mut step {
        ClickStep::Find { reveal_deadline_frame } => {
            if context.frame() < ready_frame {
                return None;
            }

            let widget = match find_widget_by(context, &path, deadline_frame)? {
                Ok(widget) => widget,
                Err(err) => return Some(Err(err)),
            };

            if !widget.enabled && !matches!(action, PointerAction::Hover) {
                return Some(Err(CommandError::failed(format!("'{}' is disabled.", widget.path))));
            }
            if !widget.visible {
                // Ask it to scroll into view, then look again.
                let deadline_frame = *reveal_deadline_frame.get_or_insert_with(|| {
                    context.engine.ui_system().request_widget_reveal(widget.path.clone());
                    context.frame() + REVEAL_TIMEOUT_FRAMES
                });
                if context.frame() < deadline_frame {
                    return None;
                }
                let message =
                    format!("'{}' is scrolled out of view. Scroll its window (input.scroll), or use ui.set.", widget.path);
                return Some(Err(CommandError::failed(message)));
            }

            let center = widget.rect.center();
            let window_size = context.engine.app().window_size().to_vec2();
            if !(center.x >= 0.0 && center.y >= 0.0 && center.x < window_size.x && center.y < window_size.y) {
                return Some(Err(CommandError::failed(format!("'{}' is off the window (scrolled away?).", widget.path))));
            }

            let gesture = context.engine.queue_input_gesture(gestures::move_gesture(center));
            step = ClickStep::Hover { gesture, widget, deadline_frame: None, moves_left: MAX_HOVER_MOVES };
            None
        }
        ClickStep::Hover { gesture, widget, deadline_frame, moves_left } => {
            // Widgets record whether they're hovered on the frame the cursor arrives, and are
            // listed from the next one.
            let Some(deadline_frame) = *deadline_frame else {
                if context.engine.is_input_gesture_done(*gesture) {
                    *deadline_frame = Some(context.frame() + HOVER_TIMEOUT_FRAMES);
                }
                return None;
            };

            let center = widget.rect.center();
            let reply = json!({ "path": widget.path, "kind": widget.kind, "point": [center.x, center.y] });

            let current = context.engine.ui_system().widgets().iter().find(|other| other.path == widget.path);
            let hovered = current.is_some_and(|current| current.hovered);

            // It moved, e.g. its window is still sizing itself to new contents: follow it.
            if !hovered
                && *moves_left > 0
                && let Some(current) = current.filter(|current| (current.rect.center() - center).length() > 0.5)
            {
                let moved = current.clone();
                let gesture = context.engine.queue_input_gesture(gestures::move_gesture(moved.rect.center()));
                let moves_left = *moves_left - 1;
                step = ClickStep::Hover { gesture, widget: moved, deadline_frame: None, moves_left };
                return None;
            }

            // In a menu bar with a menu open, hovering another menu opens it, and a click would
            // close it again. Finish a frame later, as after a click, once the menu has drawn.
            let closed_menu = widget.kind == "menu" && widget.value == Some(Value::Bool(false));
            if closed_menu && current.is_some_and(|current| current.value == Some(Value::Bool(true))) {
                let gesture = *gesture;
                step = ClickStep::Click { gesture, reply, done_frame: Some(context.frame() + 1) };
                return None;
            }

            if (!hovered || closed_menu) && context.frame() < deadline_frame {
                return None;
            }
            if !hovered {
                let layers = context.engine.ui_system().describe_layers_at(center);
                return Some(Err(CommandError::failed(format!(
                    "'{}' is covered at [{}, {}]: something else is under the cursor there, such as an open menu or \
                     another window. Close it first. ({layers})",
                    widget.path, center.x, center.y
                ))));
            }

            let steps = match action {
                PointerAction::Hover => {
                    // ui.hover: stay there. Finish a frame later, once what hovering shows (a tooltip) has drawn.
                    let gesture = *gesture;
                    step = ClickStep::Click { gesture, reply, done_frame: Some(context.frame() + 1) };
                    return None;
                }
                PointerAction::Click(button) => gestures::click_gesture(center, button),
                PointerAction::Drag { button, by, frames } => gestures::drag_gesture(center, center + by, button, frames),
            };
            let gesture = context.engine.queue_input_gesture(steps);
            step = ClickStep::Click { gesture, reply, done_frame: None };
            None
        }
        ClickStep::Click { gesture, reply, done_frame } => {
            // One more frame after the gesture, so whatever the click opened has drawn once and
            // the next ui command finds it.
            if done_frame.is_none() && context.engine.is_input_gesture_done(*gesture) {
                *done_frame = Some(context.frame() + 1);
            }
            done_frame.is_some_and(|frame| context.frame() >= frame).then(|| Ok(reply.clone()))
        }
    })
}

// ui.click's steps: find the widget (scrolling it into view if it's out of view), move the cursor
// onto it and check that it's the widget under the cursor, so a menu or window over it doesn't take
// the click, then click. ui.hover stops before the click.
enum ClickStep {
    Find { reveal_deadline_frame: Option<u64> },
    Hover { gesture: GestureId, widget: UiWidgetInfo, deadline_frame: Option<u64>, moves_left: u32 },
    Click { gesture: GestureId, reply: Value, done_frame: Option<u64> },
}

fn cmd_set(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        path: String,
        value: Value,
    }

    let params: Params = parse_params(params)?;
    let ready_frame = registry_ready_frame(context);
    let deadline_frame = ready_frame + FIND_WIDGET_TIMEOUT_FRAMES;
    let mut queued: Option<(String, u64)> = None; // Path and the frame its new value shows from.

    pending(move |context| {
        if let Some((path, shown_frame)) = &queued {
            if context.frame() < *shown_frame {
                return None;
            }
            // Read the value back: the widget records it on the frame after applying it.
            let value = context
                .engine
                .ui_system()
                .widgets()
                .iter()
                .find(|widget| widget.path == *path)
                .and_then(|widget| widget.value.clone());
            return Some(Ok(json!({ "path": path, "value": value })));
        }
        if context.frame() < ready_frame {
            return None;
        }

        let widget = match find_widget_by(context, &params.path, deadline_frame)? {
            Ok(widget) => widget,
            Err(err) => return Some(Err(err)),
        };

        if !widget.enabled {
            return Some(Err(CommandError::failed(format!("'{}' is read-only.", widget.path))));
        }
        if let Err(err) = check_value(&widget, &params.value) {
            return Some(Err(err));
        }

        context.engine.ui_system().queue_widget_value(widget.path.clone(), params.value.clone());
        queued = Some((widget.path, context.frame() + 2));
        None
    })
}

fn check_value(widget: &UiWidgetInfo, value: &Value) -> Result<(), CommandError> {
    if !SETTABLE_KINDS.contains(&widget.kind) {
        return Err(CommandError::invalid_params(format!(
            "'{}' is a {}; ui.set takes {}. Click buttons with ui.click.",
            widget.path,
            widget.kind,
            SETTABLE_KINDS.join(", ")
        )));
    }

    let fits = match widget.kind {
        "checkbox" | "toggle" => value.is_boolean(),
        "slider" | "int_input" | "float_input" => value.is_number(),
        "text_input" | "tile_palette" => value.is_string(),
        _ => value.is_string() || value.is_u64(), // Dropdowns, lists, tab bars and step selectors: item text or index.
    };

    if fits {
        Ok(())
    } else {
        Err(CommandError::invalid_params(format!("{value} doesn't fit '{}', a {}.", widget.path, widget.kind)))
    }
}

// ----------------------------------------------
// Styles
// ----------------------------------------------

fn cmd_reload_styles(context: &mut CommandContext, _params: Value) -> CommandResult {
    context.engine.ui_system_mut().reload_styles().map_err(CommandError::failed)?;
    done(json!({ "reloaded": true }))
}

fn cmd_reload_skin(context: &mut CommandContext, _params: Value) -> CommandResult {
    skin::reload(context.engine.ui_system_mut()).map_err(CommandError::failed)?;
    skin::apply_sounds(context.engine.sound_system_mut());
    done(json!({ "reloaded": true, "realm": skin::current_realm().to_string(), "version": skin::version() }))
}

// ----------------------------------------------
// Realm
// ----------------------------------------------

fn cmd_realm(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        realm: Option<String>,
    }

    let params: Params = parse_params(params)?;
    match params.realm.as_deref() {
        Some("auto") => realm::set_override(None),
        Some(name) => realm::set_override(Some(Realm::parse(name).map_err(CommandError::invalid_params)?)),
        None => {}
    }

    done(ui_realm_json(context))
}

// The realm the UI shows now, why, and the override: ui.realm's result and profile.state's ui_realm.
pub(super) fn ui_realm_json(context: &CommandContext) -> Value {
    let in_home_menu = context.session.current_menus_mode() == Some(GameMenusMode::Home);
    let choice = realm::ui_realm_for(in_home_menu);
    json!({
        "realm": choice.realm.to_string(),
        "name": choice.realm.display_name(),
        "source": choice.source.to_string(),
        "override": realm::override_realm().map(|realm| realm.to_string()),
    })
}

// ----------------------------------------------
// Dialogs
// ----------------------------------------------

fn require_dialogs() -> Result<(), CommandError> {
    if dialog::is_initialized() {
        Ok(())
    } else {
        Err(CommandError::new(ErrorCode::NotInGame, "No dialogs here: they come with the home and in-game menus."))
    }
}

// Dialogs that only the home and in-game menus draw (the comic viewer): the developer editor keeps
// the dialogs but draws none, so one opened there would pause the game unseen and take no keys.
pub(super) fn require_retail_menus(context: &CommandContext) -> Result<(), CommandError> {
    require_dialogs()?;
    match context.session.current_menus_mode() {
        Some(GameMenusMode::Home | GameMenusMode::InGame) => Ok(()),
        _ => Err(CommandError::new(
            ErrorCode::NotInGame,
            "The developer editor draws no dialogs: switch to the in-game menus first (menus.mode mode=InGame).",
        )),
    }
}

fn dialog_kind(name: &str) -> Result<DialogMenuKind, CommandError> {
    DialogMenuKind::iter().find(|kind| kind.to_string().eq_ignore_ascii_case(name)).ok_or_else(|| {
        let names: Vec<String> = DialogMenuKind::iter().map(|kind| kind.to_string()).collect();
        CommandError::invalid_params(format!("No dialog '{name}'. Dialogs: {}.", names.join(", ")))
    })
}

// ----------------------------------------------
// Layout check
// ----------------------------------------------

// How far, in points, a widget may stick out of its menu or into a sibling before it's an issue:
// rects are rounded to pixels, and frames round their margins to points.
const LAYOUT_TOLERANCE: f32 = 1.0;

// Widgets that hold other widgets: they're checked against their menu, not against siblings.
const LAYOUT_CONTAINER_KINDS: &[&str] = &["menu_content", "window", "item_list"];

fn cmd_toasts(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        #[serde(default)]
        clear: bool,
    }

    let params: Params = parse_params(params)?;
    let ui_sys = context.engine.ui_system();
    let toasts = ui_sys.toasts();
    if params.clear {
        ui_sys.clear_toasts();
    }

    let items: Vec<Value> = toasts.iter().map(|(text, time_left)| json!({ "text": text, "time_left": time_left })).collect();
    done(json!({ "count": items.len(), "texts": toasts.iter().map(|(text, _)| text).collect::<Vec<_>>(), "items": items }))
}

fn cmd_sounds(_context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        roles: Option<Vec<String>>,
        #[serde(default)]
        clear: bool,
        #[serde(default)]
        mapping: bool,
    }

    let params: Params = parse_params(params)?;
    let roles = match &params.roles {
        Some(names) => Some(
            names
                .iter()
                .map(|name| {
                    UiSoundKey::parse(name)
                        .ok_or_else(|| CommandError::invalid_params(format!("Unknown UI sound role '{name}'.")))
                })
                .collect::<Result<Vec<_>, _>>()?,
        ),
        None => None,
    };

    let played: Vec<_> = sound::recent()
        .into_iter()
        .filter(|played| roles.as_ref().is_none_or(|roles| roles.contains(&played.role)))
        .collect();
    if params.clear {
        sound::clear_recent();
    }

    let mut result = json!({
        "count": played.len(),
        "roles": played.iter().map(|played| played.role.name()).collect::<Vec<_>>(),
        "sounds": played,
    });
    if params.mapping {
        let mapping: Map<String, Value> =
            UiSoundKey::iter().map(|role| (role.name().to_string(), json!(sound::file(role)))).collect();
        result["mapping"] = Value::Object(mapping);
    }

    done(result)
}

fn cmd_layout_issues(context: &mut CommandContext, _params: Value) -> CommandResult {
    let ready_frame = registry_ready_frame(context);

    pending(move |context| {
        if context.frame() < ready_frame {
            return None;
        }

        let issues = layout_issues(context.engine.ui_system().widgets());
        Some(Ok(json!({ "count": issues.len(), "issues": issues })))
    })
}

// The widgets outside their menu's content area (the innermost `menu_content` whose path is a
// prefix of theirs), and the pairs of siblings (same parent path, same menu) that overlap without
// one holding the other, within LAYOUT_TOLERANCE (a tab its tab bar holds may end a fraction of a
// point past it, by rounding), but two markers on a map, which may sit close (kind map_marker). A
// dropdown's popup may leave the menu, so list items aren't held to it,
// and a widget scrolled out of view (`visible: false`) is clipped, so it isn't checked; in a menu
// whose contents scroll (its value's `scrolls`), neither is one its top or bottom edge cuts, as
// long as it fits the menu's width.
fn layout_issues(widgets: &[UiWidgetInfo]) -> Vec<Value> {
    let menus: Vec<&UiWidgetInfo> = widgets.iter().filter(|widget| widget.kind == "menu_content").collect();

    let menu_of = |widget: &UiWidgetInfo| -> Option<&UiWidgetInfo> {
        menus
            .iter()
            .copied()
            .filter(|menu| {
                widget.path.len() > menu.path.len()
                    && widget.path.starts_with(&menu.path)
                    && widget.path.as_bytes()[menu.path.len()] == b'/'
            })
            .max_by_key(|menu| menu.path.len())
    };

    let checked: Vec<(&UiWidgetInfo, &UiWidgetInfo)> = widgets
        .iter()
        .filter(|widget| widget.kind != "menu_content" && widget.visible)
        .filter_map(|widget| menu_of(widget).map(|menu| (widget, menu)))
        .collect();

    let rect_json = |rect: &Rect| json!([rect.x(), rect.y(), rect.width(), rect.height()]);
    let mut issues = Vec::new();

    for &(widget, menu) in &checked {
        if widget.kind == "list_item" {
            continue;
        }
        let area = menu.rect.expanded(Vec2::new(LAYOUT_TOLERANCE, LAYOUT_TOLERANCE));
        let scrolls = menu.value.as_ref().is_some_and(|value| value["scrolls"] == Value::Bool(true));
        let fits_across = widget.rect.min.x >= area.min.x && widget.rect.max.x <= area.max.x;
        if !area.contains_rect(&widget.rect) && !(scrolls && fits_across) {
            issues.push(json!({
                "problem": "outside",
                "path": widget.path,
                "kind": widget.kind,
                "rect": rect_json(&widget.rect),
                "menu": menu.path,
                "menu_rect": rect_json(&menu.rect),
            }));
        }
    }

    let holds =
        |holder: &Rect, held: &Rect| holder.expanded(Vec2::new(LAYOUT_TOLERANCE, LAYOUT_TOLERANCE)).contains_rect(held);
    for (index, &(widget, menu)) in checked.iter().enumerate() {
        if LAYOUT_CONTAINER_KINDS.contains(&widget.kind) {
            continue;
        }
        for &(other, other_menu) in &checked[index + 1..] {
            if LAYOUT_CONTAINER_KINDS.contains(&other.kind)
                || (widget.kind == "map_marker" && other.kind == "map_marker")
                || menu.path != other_menu.path
                || parent_path(&widget.path) != parent_path(&other.path)
                || holds(&widget.rect, &other.rect)
                || holds(&other.rect, &widget.rect)
            {
                continue;
            }
            let shrunk = widget.rect.expanded(Vec2::new(-LAYOUT_TOLERANCE, -LAYOUT_TOLERANCE));
            if shrunk.is_valid() && shrunk.intersects(&other.rect.expanded(Vec2::new(-LAYOUT_TOLERANCE, -LAYOUT_TOLERANCE)))
            {
                issues.push(json!({
                    "problem": "overlap",
                    "path": widget.path,
                    "kind": widget.kind,
                    "rect": rect_json(&widget.rect),
                    "other": other.path,
                    "other_kind": other.kind,
                    "other_rect": rect_json(&other.rect),
                    "menu": menu.path,
                }));
            }
        }
    }

    issues
}

fn parent_path(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn cmd_dialog_list(_context: &mut CommandContext, _params: Value) -> CommandResult {
    require_dialogs()?;
    // Only the kind on top of the stack is open: LoadGame and SaveGame open LoadOrSaveGame, so
    // they're never listed as open themselves (dialog::is_open would count them).
    let current = dialog::current();
    let dialogs: Map<String, Value> =
        DialogMenuKind::iter().map(|kind| (kind.to_string(), Value::Bool(current == Some(kind)))).collect();
    done(json!({ "dialogs": dialogs }))
}

fn cmd_dialog_current(_context: &mut CommandContext, _params: Value) -> CommandResult {
    require_dialogs()?;
    done(json!({ "current": dialog::current().map(|kind| kind.to_string()) }))
}

fn cmd_dialog_open(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        name: String,
    }

    let params: Params = parse_params(params)?;
    require_dialogs()?;
    let kind = dialog_kind(&params.name)?;
    if kind == DialogMenuKind::StoryComic {
        require_retail_menus(context)?;
    }

    // Close the others, but not the home menu's own dialog: the home menu would reopen it over
    // this one. Its buttons open dialogs over it too. Nor an open Settings dialog that `kind` opens
    // on one of its tabs: it switches to that tab, its pending edits kept.
    let opened = context.session.with_ui_context(context.engine, |ui_context| {
        // A sequence playing is dropped, not ended, as story.play drops it.
        if kind != DialogMenuKind::StoryComic {
            dialog::stop_story(ui_context);
        }
        for other in DialogMenuKind::iter()
            .filter(|other| *other != kind && *other != DialogMenuKind::Home && !dialog::switches_in_place(kind, *other))
        {
            if dialog::is_in_stack(other) {
                dialog::close(other, ui_context);
            }
        }
        dialog::open(kind, false, ui_context)
    });
    if !opened && !dialog::is_open(kind) {
        return Err(CommandError::failed(format!("{kind} didn't open.")));
    }

    done(json!({ "current": dialog::current().map(|kind| kind.to_string()) }))
}

fn cmd_dialog_close(context: &mut CommandContext, params: Value) -> CommandResult {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Params {
        name: Option<String>,
    }

    let params: Params = parse_params(params)?;
    require_dialogs()?;

    let closed = match params.name {
        Some(name) => {
            let kind = dialog_kind(&name)?;
            context.session.with_ui_context(context.engine, |ui_context| dialog::close(kind, ui_context))
        }
        None => context.session.with_ui_context(context.engine, dialog::close_current),
    };

    done(json!({ "closed": closed, "current": dialog::current().map(|kind| kind.to_string()) }))
}

#[cfg(test)]
mod tests {
    use common::{Rect, Vec2};

    use super::*;

    fn widget(kind: &'static str) -> UiWidgetInfo {
        UiWidgetInfo {
            path: "Settings/Thing".into(),
            kind,
            label: String::new(),
            tooltip: None,
            rect: Rect::from_pos_and_size(Vec2::zero(), Vec2::new(1.0, 1.0)),
            enabled: true,
            hovered: false,
            visible: true,
            value: None,
        }
    }

    fn widget_at(kind: &'static str, path: &str, x: f32, y: f32, w: f32, h: f32) -> UiWidgetInfo {
        UiWidgetInfo { path: path.into(), rect: Rect::from_pos_and_size(Vec2::new(x, y), Vec2::new(w, h)), ..widget(kind) }
    }

    #[test]
    fn test_layout_issues() {
        let widgets = [
            widget_at("menu_content", "Home", 0.0, 0.0, 100.0, 100.0),
            widget_at("heading", "Home/Title", 10.0, 0.5, 80.0, 20.0), // Within tolerance.
            widget_at("text_button", "Home/Ok", 10.0, 90.0, 40.0, 20.0), // Past the bottom.
            widget_at("checkbox", "Home/A", 10.0, 30.0, 20.0, 20.0),
            widget_at("checkbox", "Home/B", 25.0, 40.0, 20.0, 20.0), // Over A.
            widget_at("item_list", "Home/item_list", 10.0, 60.0, 80.0, 20.0),
            widget_at("list_item", "Home/autosave", 10.0, 60.0, 80.0, 10.0), // Held by the list.
            widget_at("dropdown", "Home/Kind", 50.0, 30.0, 40.0, 20.0),
            widget_at("list_item", "Home/Kind/Grass", 50.0, 50.0, 40.0, 60.0), // A popup: may leave the menu.
            UiWidgetInfo { visible: false, ..widget_at("list_item", "Home/scrolled", 10.0, 85.0, 80.0, 30.0) }, // Clipped.
            widget_at("window", "Debug", 200.0, 200.0, 50.0, 50.0),            // No menu: not checked.
            UiWidgetInfo {
                value: Some(json!({ "scrolls": true })),
                ..widget_at("menu_content", "Gallery", 0.0, 0.0, 100.0, 100.0)
            },
            widget_at("image", "Gallery/cut", 10.0, 90.0, 80.0, 20.0), // Cut by its edge as it scrolls.
            widget_at("image", "Gallery/wide", 10.0, 50.0, 120.0, 20.0), // Too wide all the same.
            widget_at("button", "Debug/Close", 300.0, 300.0, 10.0, 10.0),
            widget_at("tab_bar", "Gallery/tab_bar", 10.0, 20.0, 30.0, 15.0),
            widget_at("tab", "Gallery/First", 10.0, 20.0, 30.0, 15.0001), // Held by its bar, but for rounding.
        ];

        let issues = layout_issues(&widgets);
        let problems: Vec<(&str, &str)> =
            issues.iter().map(|issue| (issue["problem"].as_str().unwrap(), issue["path"].as_str().unwrap())).collect();
        assert_eq!(problems, [("outside", "Home/Ok"), ("outside", "Gallery/wide"), ("overlap", "Home/A")]);
        assert_eq!(issues[2]["other"], "Home/B");
    }

    #[test]
    fn test_check_value() {
        assert!(check_value(&widget("checkbox"), &json!(true)).is_ok());
        assert!(check_value(&widget("checkbox"), &json!(1)).is_err());
        assert!(check_value(&widget("slider"), &json!(0.5)).is_ok());
        assert!(check_value(&widget("text_input"), &json!("hi")).is_ok());
        assert!(check_value(&widget("dropdown"), &json!(2)).is_ok());
        assert!(check_value(&widget("dropdown"), &json!("Dirt")).is_ok());
        assert!(check_value(&widget("float_input"), &json!(1.5)).is_ok());
        assert!(check_value(&widget("tile_palette"), &json!("Small Well")).is_ok());
        assert!(check_value(&widget("tile_palette"), &json!(3)).is_err());
        assert!(check_value(&widget("text_button"), &json!(true)).is_err());
        assert!(check_value(&widget("toggle"), &json!(false)).is_ok());
        assert!(check_value(&widget("toggle"), &json!("on")).is_err());
        assert!(check_value(&widget("tab_bar"), &json!("Sound")).is_ok());
        assert!(check_value(&widget("step_selector"), &json!(3)).is_ok());
        assert!(check_value(&widget("menu_entry"), &json!(true)).is_err());
    }
}
