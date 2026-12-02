// The city's monuments (docs/plans/monuments.md). Saved in `Simulation` and read through
// `SimContext::monuments()`.
//
// The state keeps the monuments the mission offers (campaign::config::MissionMonumentDef, each with
// the site it must stand in, if any) and, for each one placed, where it stands, when it was placed
// and each stage's progress: the materials delivered to the site, the work done by specialty and the
// month it was finished. The stages are built in order, so the stages finished are the first ones
// with a month. A monument's building is a plain service on the map; its progress is kept here, by
// the monument's id, as the garrisons' militia are kept in CityDefence by their building's cell.

use std::collections::BTreeMap;

use common::coords::Cell;
use serde::{Deserialize, Serialize};

use crate::{
    campaign::config::{MissionMonumentDef, MonumentSiteDef},
    monuments::{MonumentConfigs, MonumentDef},
    sim::resources::{RESOURCE_KIND_COUNT, ResourceKind, per_kind_map},
    world::stats::{MonumentProgress, WorldStats},
};

// ----------------------------------------------
// MonumentStage
// ----------------------------------------------

// A stage's progress: what's been delivered of its materials, the work done of each specialty's, in
// specialist-days, and the ordinal month it was finished in.
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
pub struct MonumentStage {
    #[serde(with = "per_kind_map")]
    pub delivered: [u32; RESOURCE_KIND_COUNT],
    pub work: BTreeMap<String, f32>,
    pub finished: Option<u32>,
}

impl MonumentStage {
    #[inline]
    pub fn delivered(&self, kind: ResourceKind) -> u32 {
        self.delivered[kind.index()]
    }

    #[inline]
    pub fn work_done(&self, specialty: &str) -> f32 {
        self.work.get(specialty).copied().unwrap_or(0.0)
    }

    // Whether every material its def asks for is on site.
    pub fn has_materials(&self, def: &crate::monuments::MonumentStageDef) -> bool {
        def.materials().iter().all(|(kind, count)| self.delivered(*kind) >= *count)
    }

    // Whether every specialty's work its def asks for is done.
    pub fn has_work(&self, def: &crate::monuments::MonumentStageDef) -> bool {
        def.work.iter().all(|(specialty, days)| self.work_done(specialty) >= *days as f32)
    }
}

// ----------------------------------------------
// MonumentState
// ----------------------------------------------

// A monument placed on the map.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct MonumentState {
    pub id: String,
    // Its building's base cell.
    pub cell: Cell,
    // The ordinal month it was placed in.
    pub placed: u32,
    // A stage's progress per stage of its def, in its order.
    pub stages: Vec<MonumentStage>,
}

impl MonumentState {
    pub fn new(id: &str, cell: Cell, placed: u32, stage_count: usize) -> Self {
        Self { id: id.to_string(), cell, placed, stages: vec![MonumentStage::default(); stage_count] }
    }

    // The stages finished: the first ones with a month.
    pub fn stages_finished(&self) -> u32 {
        self.stages.iter().take_while(|stage| stage.finished.is_some()).count() as u32
    }

    // The index of the stage under way, None once every stage is finished.
    pub fn stage_under_way(&self) -> Option<usize> {
        let finished = self.stages_finished() as usize;
        (finished < self.stages.len()).then_some(finished)
    }

    pub fn is_finished(&self) -> bool {
        self.stage_under_way().is_none()
    }

    // The ordinal month its last stage was finished in, once it's finished.
    pub fn finished_month(&self) -> Option<u32> {
        if self.is_finished() { self.stages.last().and_then(|stage| stage.finished) } else { None }
    }

    // The stages whose materials are delivered now (decision Q2): the stage under way, and the next
    // one while it's built (so the two overlap), as indices.
    pub fn stages_taking_materials(&self) -> impl Iterator<Item = usize> + use<> {
        let first = self.stages_finished() as usize;
        let last = (first + 2).min(self.stages.len());
        first..last
    }

    // What of `kind` the stages taking materials still need, the first first.
    pub fn still_needed(&self, def: &MonumentDef, kind: ResourceKind) -> u32 {
        self.stages_taking_materials()
            .filter_map(|index| Some((def.stages.get(index)?, &self.stages[index])))
            .map(|(stage_def, stage)| stage_def.material(kind).saturating_sub(stage.delivered(kind)))
            .sum()
    }

    // Takes up to `count` of `kind` delivered to its site: the stage under way's need first, then
    // the next stage's. Returns how many it took.
    pub fn receive(&mut self, def: &MonumentDef, kind: ResourceKind, count: u32) -> u32 {
        let mut left = count;
        let stages: Vec<usize> = self.stages_taking_materials().collect();
        for index in stages {
            let Some(stage_def) = def.stages.get(index) else {
                continue;
            };
            let stage = &mut self.stages[index];
            let take = stage_def.material(kind).saturating_sub(stage.delivered(kind)).min(left);
            stage.delivered[kind.index()] += take;
            left -= take;
        }
        count - left
    }

    // Marks its first `count` stages finished in `now` (those finished before keep their month) and
    // the others not, keeping what was delivered and done (automation's monuments.set).
    pub fn set_stages_finished(&mut self, count: usize, now: u32) {
        for (index, stage) in self.stages.iter_mut().enumerate() {
            if index < count {
                stage.finished.get_or_insert(now);
            } else {
                stage.finished = None;
            }
        }
    }
}

// ----------------------------------------------
// CityMonuments
// ----------------------------------------------

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct CityMonuments {
    // The monuments the game offers, in the mission's order (decision Q12: a custom game none).
    offered: Vec<MissionMonumentDef>,
    // Those placed, in the order they were.
    placed: Vec<MonumentState>,
}

impl CityMonuments {
    pub fn new() -> Self {
        Self::default()
    }

    // A new game's offer: the mission's monuments (none outside one). Monuments already standing
    // on its map keep their progress.
    pub fn start(&mut self, offered: &[MissionMonumentDef]) {
        self.offered = offered.to_vec();
    }

    pub fn offered(&self) -> &[MissionMonumentDef] {
        &self.offered
    }

    pub fn offer(&self, id: &str) -> Option<&MissionMonumentDef> {
        self.offered.iter().find(|offer| offer.id == id)
    }

    // The site a monument must stand in, if its offer marks one.
    pub fn site(&self, id: &str) -> Option<MonumentSiteDef> {
        self.offer(id).and_then(|offer| offer.site)
    }

    pub fn placed(&self) -> &[MonumentState] {
        &self.placed
    }

    pub fn get(&self, id: &str) -> Option<&MonumentState> {
        self.placed.iter().find(|monument| monument.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut MonumentState> {
        self.placed.iter_mut().find(|monument| monument.id == id)
    }

    // The monument whose building stands at `cell` (its base cell).
    pub fn at(&self, cell: Cell) -> Option<&MonumentState> {
        self.placed.iter().find(|monument| monument.cell == cell)
    }

    // Whether the game lets the player place it now: offered, and not standing already.
    pub fn can_place(&self, id: &str) -> bool {
        self.offer(id).is_some() && self.get(id).is_none()
    }

    // Records a monument placed at `cell` in `now`, its stages from its def; replaces a record of
    // the same id. Returns it.
    pub fn place(&mut self, def: &MonumentDef, cell: Cell, now: u32) -> &mut MonumentState {
        self.placed.retain(|monument| monument.id != def.id);
        self.placed.push(MonumentState::new(&def.id, cell, now, def.stages.len()));
        self.placed.last_mut().unwrap()
    }

    // Forgets a monument whose building is gone (demolished, or undone). Returns its record.
    pub fn remove(&mut self, id: &str) -> Option<MonumentState> {
        let index = self.placed.iter().position(|monument| monument.id == id)?;
        Some(self.placed.remove(index))
    }

    // The stages finished of a monument, 0 for one not placed.
    pub fn stages_finished(&self, id: &str) -> u32 {
        self.get(id).map_or(0, MonumentState::stages_finished)
    }

    // A load's state follows the configs: each monument's stages as many as its def's now (progress
    // kept by position). A monument no file has any more keeps its record as it was.
    pub fn sync_on_load(&mut self, configs: &MonumentConfigs) {
        for monument in &mut self.placed {
            if let Some(def) = configs.monument(&monument.id) {
                monument.stages.resize(def.stages.len(), MonumentStage::default());
            }
        }
    }

    // What the world stats count of the monuments: each placed one's stages finished, for the
    // MonumentComplete goal.
    pub fn tally(&self, stats: &mut WorldStats) {
        stats.monuments.placed = self
            .placed
            .iter()
            .map(|monument| MonumentProgress {
                id: monument.id.clone(),
                stages_finished: monument.stages_finished(),
                stages: monument.stages.len() as u32,
            })
            .collect();
    }
}
