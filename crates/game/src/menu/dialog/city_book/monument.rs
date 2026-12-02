// The Heritage page's Monument tab (docs/plans/monuments.md, §7, Phase 4; no mockup, the City book's
// style): the mission's monument, as one card. Its name and where it stands, its stages as a row of
// steps (built, under way, to come); the stage under way's materials (delivered of needed) and work
// by trade (days done of needed, specialists at work now); what holds it up (monuments::holdups);
// and what it gives (its bonuses, and its points now). Before it's placed, its stages' materials
// and work and how to build it; once finished, how long it took. Without an offer, the tab's empty
// card (heritage.rs).

use std::hash::{DefaultHasher, Hash, Hasher};

use engine::ui::{self, UiTextAnchor, text::UiTextCategory, widgets::*};
use serde_json::json;

use super::{BODY, PageContext, Paint, body_canvas};
use crate::{
    faith::config as faith_config,
    monuments::{self, MonumentConfigs, MonumentDef, config::MonumentPoints},
    ratings::rating_name,
    sim::ratings::RatingKind,
    ui_context::GameUiContext,
};

#[derive(Copy, Clone, PartialEq, Eq)]
enum StepState {
    Built,
    UnderWay,
    ToCome,
}

impl StepState {
    fn id(self) -> &'static str {
        match self {
            Self::Built => "built",
            Self::UnderWay => "under_way",
            Self::ToCome => "to_come",
        }
    }
}

#[derive(Clone)]
struct MaterialRow {
    good: String,
    name: String,
    delivered: u32,
    needed: u32,
}

#[derive(Clone)]
struct WorkRow {
    specialty: String,
    name: String,
    done: u32,
    need: u32,
    at_work: u32,
}

// The tab, read when the book is built.
#[derive(Clone)]
pub(super) struct MonumentTab {
    id: String,
    name: String,
    state: &'static str, // "offered", "under_way" or "finished".
    note: String,
    steps: Vec<(String, String, StepState)>, // (id, name, state).
    // The left column: the stage under way's materials and work, or each stage's needs before it's
    // placed, or how long it took once finished.
    materials_title: String,
    materials: Vec<MaterialRow>,
    work_title: String,
    work: Vec<WorkRow>,
    lines: Vec<String>,
    // The right column: what holds it up (or how to build it), and what it gives.
    holdups_title: String,
    holdups: Vec<String>,
    held_up: bool, // The holdups are what it waits for (drawn as warnings), not a note.
    bonuses: Vec<String>,
    now: String,
    points: (f32, f32), // Culture and Legitimacy now.
}

fn city(key: &str) -> String {
    ui::text::get(UiTextCategory::City, key).to_string()
}

fn city_format(key: &str, args: &[(&str, &str)]) -> String {
    ui::text::format(UiTextCategory::City, key, args)
}

// What the book's rebuild key reads of the monuments: what's offered and placed, and each one's
// stages finished and whether its stage under way has its materials.
pub(super) fn monuments_key(context: &GameUiContext) -> u64 {
    let monuments = context.sim.monuments();
    let configs = MonumentConfigs::get_or_load();
    let mut hasher = DefaultHasher::new();
    monuments.offered().len().hash(&mut hasher);
    for monument in monuments.placed() {
        monument.id.hash(&mut hasher);
        monument.stages_finished().hash(&mut hasher);
        let has_materials = configs.monument(&monument.id).zip(monument.stage_under_way()).is_some_and(|(def, index)| {
            def.stages.get(index).is_some_and(|stage_def| monument.stages[index].has_materials(stage_def))
        });
        has_materials.hash(&mut hasher);
    }
    hasher.finish()
}

// The tab for the game's first monument offered (its state if it's placed), else the first placed;
// None in a game without one.
pub(super) fn read(context: &mut GameUiContext) -> Option<MonumentTab> {
    let configs = MonumentConfigs::get_or_load();
    let monuments = context.sim.monuments();
    let id = monuments
        .offered()
        .first()
        .map(|offer| offer.id.clone())
        .or_else(|| monuments.placed().first().map(|monument| monument.id.clone()))?;
    let def = configs.monument(&id)?;
    let realm = context.sim.realm();
    let placed = monuments.get(&id).cloned();
    let bonuses = bonus_lines(def, realm);

    let Some(monument) = placed else {
        return Some(offered(def, bonuses));
    };
    let holdups: Vec<String> = {
        let sim_context = context.new_sim_context();
        monuments::holdups(&sim_context, &monument).iter().map(monuments::Holdup::line).collect()
    };
    let specialists = monuments::specialists_out(context.world, context.sim.task_manager());
    let points = (monument.points(def, MonumentPoints::Culture), monument.points(def, MonumentPoints::Legitimacy));
    let now = now_line(points, realm);
    let count = def.stages.len();
    let steps = def
        .stages
        .iter()
        .enumerate()
        .map(|(index, stage)| {
            let state = match monument.stage_under_way() {
                Some(current) if index == current => StepState::UnderWay,
                Some(current) if index > current => StepState::ToCome,
                _ => StepState::Built,
            };
            (stage.id.clone(), monuments::stage_name(&def.id, &stage.id), state)
        })
        .collect();

    let Some(index) = monument.stage_under_way() else {
        let months = monument.finished_month().unwrap_or(monument.placed).saturating_sub(monument.placed).max(1);
        return Some(MonumentTab {
            id: def.id.clone(),
            name: monuments::monument_name(&def.id),
            state: "finished",
            note: city("book.heritage.monument.finished"),
            steps,
            materials_title: city("book.heritage.monument.built"),
            materials: Vec::new(),
            work_title: String::new(),
            work: Vec::new(),
            lines: vec![
                ui::text::format_count(UiTextCategory::City, "book.heritage.monument.built_over", i64::from(months), &[]),
                ui::text::format_count(UiTextCategory::City, "book.heritage.monument.stages_built", count as i64, &[]),
            ],
            holdups_title: String::new(),
            holdups: Vec::new(),
            held_up: false,
            bonuses,
            now,
            points,
        });
    };

    let stage_def = &def.stages[index];
    let stage = &monument.stages[index];
    let stage_name = monuments::stage_name(&def.id, &stage_def.id);
    let materials = stage_def
        .materials()
        .into_iter()
        .map(|(kind, needed)| MaterialRow {
            good: kind.name().to_string(),
            name: kind.display_name().into_owned(),
            delivered: stage.delivered(kind).min(needed),
            needed,
        })
        .collect();
    let specialty_realm = |specialty: &str| configs.realm_of_specialty(specialty).unwrap_or(realm);
    let work = stage_def
        .work
        .iter()
        .map(|(specialty, need)| WorkRow {
            specialty: specialty.clone(),
            name: monuments::specialty_name(specialty_realm(specialty), specialty),
            done: (stage.work_done(specialty).floor() as u32).min(*need),
            need: *need,
            at_work: specialists
                .iter()
                .filter(|out| out.monument == monument.cell && out.working && out.specialty == *specialty)
                .count() as u32,
        })
        .collect();
    Some(MonumentTab {
        id: def.id.clone(),
        name: monuments::monument_name(&def.id),
        state: "under_way",
        note: city_format("book.heritage.monument.stage_of", &[
            ("stage", &stage_name),
            ("number", &(index + 1).to_string()),
            ("count", &count.to_string()),
        ]),
        steps,
        materials_title: city_format("book.heritage.monument.materials", &[("stage", &stage_name)]),
        materials,
        work_title: city_format("book.heritage.monument.work", &[("stage", &stage_name)]),
        work,
        lines: Vec::new(),
        holdups_title: city("book.heritage.monument.holdups"),
        held_up: !holdups.is_empty(),
        holdups: if holdups.is_empty() { vec![city("book.heritage.monument.no_holdup")] } else { holdups },
        bonuses,
        now,
        points,
    })
}

// A monument the game offers, not placed yet: each stage's needs, and how to build it.
fn offered(def: &MonumentDef, bonuses: Vec<String>) -> MonumentTab {
    let configs = MonumentConfigs::get_or_load();
    let realm = configs.realm_of(&def.id).unwrap_or(crate::realm::Realm::DaiLong);
    let lines = def
        .stages
        .iter()
        .map(|stage| {
            let goods: Vec<String> =
                stage.materials().into_iter().map(|(kind, count)| format!("{} {count}", kind.display_name())).collect();
            let work: Vec<String> = stage
                .work
                .iter()
                .map(|(specialty, days)| {
                    ui::text::format_count(UiTextCategory::City, "book.heritage.monument.trade_days", i64::from(*days), &[(
                        "trade",
                        &monuments::specialty_name(realm, specialty),
                    )])
                })
                .collect();
            city_format("book.heritage.monument.stage_needs", &[
                ("stage", &monuments::stage_name(&def.id, &stage.id)),
                ("goods", &goods.join(", ")),
                ("work", &work.join(", ")),
            ])
        })
        .collect();
    MonumentTab {
        id: def.id.clone(),
        name: monuments::monument_name(&def.id),
        state: "offered",
        note: city("book.heritage.monument.not_placed"),
        steps: def
            .stages
            .iter()
            .map(|stage| (stage.id.clone(), monuments::stage_name(&def.id, &stage.id), StepState::ToCome))
            .collect(),
        materials_title: city("book.heritage.monument.stages"),
        materials: Vec::new(),
        work_title: String::new(),
        work: Vec::new(),
        lines,
        holdups_title: city("book.heritage.monument.to_build"),
        holdups: vec![
            city("book.heritage.monument.place"),
            city_format("book.heritage.monument.fee", &[("gold", &super::number(i64::from(def.fee()), false))]),
        ],
        held_up: false,
        bonuses,
        now: String::new(),
        points: (0.0, 0.0),
    }
}

// What a monument gives (decision Q10): its points once finished and for each stage, in `realm`'s
// words for the fourth rating, and its favour.
fn bonus_lines(def: &MonumentDef, realm: crate::realm::Realm) -> Vec<String> {
    let bonuses = &def.bonuses;
    let mut lines = Vec::new();
    let ratings = [
        (RatingKind::Culture, bonuses.culture, bonuses.per_stage.culture),
        (RatingKind::Legitimacy, bonuses.legitimacy, bonuses.per_stage.legitimacy),
    ];
    for (rating, own, per_stage) in ratings {
        let name = rating_name(realm, rating);
        if per_stage > 0.0 {
            lines.push(city_format("book.heritage.monument.points_stage", &[
                ("rating", &name),
                ("points", &per_stage.round().to_string()),
            ]));
        }
        if own > 0.0 {
            lines.push(city_format("book.heritage.monument.points_finished", &[
                ("rating", &name),
                ("points", &own.round().to_string()),
            ]));
        }
    }
    if let Some(favour) = &bonuses.favour {
        let amount = favour.amount.round().to_string();
        lines.push(if favour.patron == faith_config::EVERY_PATRON {
            city_format("book.heritage.monument.favour_all", &[("amount", &amount)])
        } else {
            city_format("book.heritage.monument.favour", &[
                ("patron", &faith_config::patron_name(realm, &favour.patron)),
                ("amount", &amount),
            ])
        });
    }
    lines
}

// "Now: Culture +2 · The Mandate +0".
fn now_line(points: (f32, f32), realm: crate::realm::Realm) -> String {
    let parts = [(RatingKind::Culture, points.0), (RatingKind::Legitimacy, points.1)]
        .iter()
        .map(|(rating, points)| format!("{} +{}", rating_name(realm, *rating), points.round()))
        .collect::<Vec<_>>()
        .join(" · ");
    city_format("book.heritage.monument.now", &[("points", &parts)])
}

// The tab's card, `height` px tall.
pub(super) fn canvas(page: &PageContext, height: f32, tab: MonumentTab) -> UiCanvas {
    let value = json!({
        "monument": tab.id,
        "name": tab.name,
        "state": tab.state,
        "note": tab.note,
        "stages": tab.steps.iter().map(|(id, name, state)| json!({ "id": id, "name": name, "state": state.id() })).collect::<Vec<_>>(),
        "materials": tab.materials.iter().map(|row| json!({ "good": row.good, "delivered": row.delivered, "needed": row.needed })).collect::<Vec<_>>(),
        "work": tab.work.iter().map(|row| json!({ "specialty": row.specialty, "name": row.name, "done": row.done, "need": row.need, "at_work": row.at_work })).collect::<Vec<_>>(),
        "lines": tab.lines,
        "holdups": tab.holdups,
        "held_up": tab.held_up,
        "bonuses": tab.bonuses,
        "points": { "culture": tab.points.0, "legitimacy": tab.points.1 },
    });
    body_canvas(page, BODY.x, height, "monument", value, move |p: &Paint| paint(p, height, &tab))
}

fn paint(p: &Paint, height: f32, tab: &MonumentTab) {
    p.card(0.0, 0.0, BODY.x, height, Some(&tab.name), Some(&tab.note));

    // The stages as steps: a disc each, joined, its name and state under it.
    let (left, right) = (110.0, BODY.x - 110.0);
    let count = tab.steps.len().max(1);
    let step = if count > 1 { (right - left) / (count - 1) as f32 } else { 0.0 };
    let x_of = |index: usize| if count > 1 { left + index as f32 * step } else { BODY.x * 0.5 };
    let y = 104.0;
    for index in 1..tab.steps.len() {
        let built = tab.steps[index - 1].2 == StepState::Built;
        let color = if built { p.c.accent } else { p.c.rule };
        p.painter.line(p.at(x_of(index - 1) + 18.0, y), p.at(x_of(index) - 18.0, y), 3.0 * p.k, color);
    }
    for (index, (_, name, state)) in tab.steps.iter().enumerate() {
        let x = x_of(index);
        match state {
            StepState::Built => p.check(x, y, true),
            StepState::UnderWay => {
                p.painter.circle_filled(p.at(x, y), 13.0 * p.k, p.c.field);
                p.painter.circle_stroke(p.at(x, y), 13.0 * p.k, 3.0 * p.k, p.c.accent);
            }
            StepState::ToCome => p.painter.circle_stroke(p.at(x, y), 11.0 * p.k, 2.0 * p.k, p.c.rule),
        }
        let color = if *state == StepState::ToCome { p.c.sub } else { p.c.text };
        p.text(x, y + 44.0, name, 18.0, color, UiTextAnchor::Middle, true);
        let word = city(&format!("book.heritage.monument.step.{}", state.id()));
        p.text(x, y + 68.0, &word, 15.0, p.c.sub, UiTextAnchor::Middle, false);
    }
    p.rule(24.0, BODY.x - 24.0, 196.0);

    // Left: the stage under way's materials and work, or the stages' needs, or the time it took.
    let (lx, lw) = (24.0, BODY.x * 0.5 - 48.0);
    let mut ly = 236.0;
    let bottom = height - 24.0;
    p.section(lx, ly, &tab.materials_title);
    ly += 38.0;
    for row in &tab.materials {
        if ly + 20.0 > bottom {
            break;
        }
        p.text(lx, ly, &row.name, 17.0, p.c.text, UiTextAnchor::Start, false);
        let figures = city_format("book.heritage.monument.of", &[
            ("have", &row.delivered.to_string()),
            ("need", &row.needed.to_string()),
        ]);
        let short = row.delivered < row.needed;
        p.text(lx + lw, ly, &figures, 17.0, if short { p.c.sub } else { p.c.good }, UiTextAnchor::End, false);
        p.bar(lx, ly + 10.0, lw, 7.0, row.delivered as f32 / row.needed.max(1) as f32);
        ly += 42.0;
    }
    for line in &tab.lines {
        if ly + 20.0 > bottom {
            break;
        }
        p.text(lx, ly, line, 16.0, p.c.text, UiTextAnchor::Start, false);
        ly += 30.0;
    }
    if !tab.work.is_empty() && ly + 60.0 <= bottom {
        ly += 10.0;
        p.section(lx, ly, &tab.work_title);
        ly += 38.0;
        for row in &tab.work {
            if ly + 20.0 > bottom {
                break;
            }
            p.text(lx, ly, &row.name, 17.0, p.c.text, UiTextAnchor::Start, false);
            let figures =
                ui::text::format_count(UiTextCategory::City, "book.heritage.monument.days", i64::from(row.at_work), &[
                    ("done", &row.done.to_string()),
                    ("need", &row.need.to_string()),
                ]);
            p.text(lx + lw, ly, &figures, 17.0, p.c.sub, UiTextAnchor::End, false);
            p.bar(lx, ly + 10.0, lw, 7.0, row.done as f32 / row.need.max(1) as f32);
            ly += 42.0;
        }
    }

    // Right: what holds it up (or how to build it), then what it gives.
    let rx = BODY.x * 0.5 + 24.0;
    let mut ry = 236.0;
    if !tab.holdups.is_empty() {
        p.section(rx, ry, &tab.holdups_title);
        ry += 38.0;
        let warn = tab.held_up;
        for line in &tab.holdups {
            if ry + 20.0 > bottom {
                break;
            }
            p.text(rx, ry, line, 16.0, if warn { p.c.bad } else { p.c.text }, UiTextAnchor::Start, false);
            ry += 30.0;
        }
        ry += 16.0;
    }
    if ry + 60.0 <= bottom {
        p.section(rx, ry, &city("book.heritage.monument.bonuses"));
        ry += 38.0;
        for line in &tab.bonuses {
            if ry + 20.0 > bottom {
                break;
            }
            p.text(rx, ry, line, 16.0, p.c.text, UiTextAnchor::Start, false);
            ry += 30.0;
        }
        if !tab.now.is_empty() && ry + 20.0 <= bottom {
            p.text(rx, ry + 6.0, &tab.now, 16.0, p.c.accent, UiTextAnchor::Start, true);
        }
    }
}
