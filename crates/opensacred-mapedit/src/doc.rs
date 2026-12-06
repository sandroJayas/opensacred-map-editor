//! The sectors a map's edits changed, and their history: each gesture of a tool, or each
//! operation of an agent, one step to undo and redo, each cell's state before and after it, each
//! sector's liquid materials and the run of its static objects that changed, the areas made or
//! taken away, their entries in the world's index (their music, region and weather) and their
//! buildings, who made it and as what (`history`); which sectors and entries differ from what was
//! saved; the world's index as the map has it; a gesture tried and taken back for a dry run; and
//! writing the sectors, checked, as the game reads them.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use opensacred_data::world::{Building, Cell, Layer, Sector, SectorEntry, StaticObject, World};

use crate::coords::GlobalCell;
use crate::history::{AreaChange, Change, ObjectsChange, SectorChange, Stack, Step};
use crate::life::{self, Change as LifeChange, Life};
use crate::project::write_atomic;
use crate::validate;

/// A sector's place in the world's grid.
pub type At = (u32, u32);

/// The most steps kept to undo.
pub const HISTORY: usize = 200;

/// Who makes the edits in the editor's own window.
pub const YOU: &str = "you";

/// The sectors of a step: of its cells, of its liquids and of its objects.
pub fn sectors_of(step: &Step) -> Vec<At> {
    let mut sectors: Vec<At> = step
        .changes
        .iter()
        .filter_map(|c| c.cell().sector())
        .chain(step.areas.iter().map(|a| (a.x, a.y)))
        .chain(step.objects.iter().map(|o| (o.x, o.y)))
        .chain(step.sectors.iter().map(SectorChange::at))
        .collect();
    sectors.sort_unstable();
    sectors.dedup();
    sectors
}

/// The buildings of a sector and the inside layers of their floors.
type Structures = (Vec<Building>, Vec<Layer>);

/// A gesture under way: its step, where each of its cells and sectors is in it, each sector's
/// objects as they were before it, and what to give back if it is taken back.
#[derive(Debug, Default)]
struct Gesture {
    step: Step,
    index: HashMap<GlobalCell, usize>,
    areas: HashMap<At, usize>,
    statics: HashMap<At, Vec<StaticObject>>,
    /// Each area's entry, its sector whole, and its buildings, as they were before it.
    entries: HashMap<At, Option<SectorEntry>>,
    wholes: HashMap<At, Option<Arc<Sector>>>,
    structures: HashMap<At, Structures>,
    dirty_before: HashSet<At>,
    entries_before: BTreeMap<At, Option<SectorEntry>>,
    changes_before: u64,
    /// The map's life as it was before it, once it changes it.
    life_before: Option<Life>,
}

impl Gesture {
    fn new(
        label: &str,
        author: &str,
        dirty_before: HashSet<At>,
        entries_before: BTreeMap<At, Option<SectorEntry>>,
        changes_before: u64,
    ) -> Self {
        Self {
            step: Step {
                label: label.to_owned(),
                author: author.to_owned(),
                ..Step::default()
            },
            index: HashMap::new(),
            areas: HashMap::new(),
            statics: HashMap::new(),
            entries: HashMap::new(),
            wholes: HashMap::new(),
            structures: HashMap::new(),
            dirty_before,
            entries_before,
            changes_before,
            life_before: None,
        }
    }
}

/// The map's edited sectors and their history.
#[derive(Debug, Default)]
pub struct Doc {
    sectors: HashMap<At, Arc<Sector>>,
    /// The sectors changed since they were saved.
    dirty: HashSet<At>,
    undo: Stack,
    redo: Stack,
    gesture: Option<Gesture>,
    /// Counts the changes made, undone and redone.
    changes: u64,
    /// The world index's entries the map changed, area by area, none where it took an area
    /// away; and those as they were saved, which the index held in memory may lack.
    entries: BTreeMap<At, Option<SectorEntry>>,
    saved_entries: BTreeMap<At, Option<SectorEntry>>,
    /// The areas the map made and saved before.
    made: BTreeSet<At>,
    /// The life the map adds, and as it was saved.
    life: Life,
    saved_life: Life,
}

impl Doc {
    /// A document whose history is kept in `undo` and `redo`, on disk for a project's.
    pub fn with_stacks(undo: Stack, redo: Stack) -> Self {
        Self {
            undo,
            redo,
            ..Self::default()
        }
    }

    /// Sector `at` as edited, if an edit touched it.
    pub fn sector(&self, at: At) -> Option<&Arc<Sector>> {
        self.sectors.get(&at)
    }

    /// The sectors changed since they were saved, in order.
    pub fn dirty(&self) -> Vec<At> {
        let mut dirty: Vec<At> = self.dirty.iter().copied().collect();
        dirty.sort_unstable();
        dirty
    }

    /// Whether some sector, or the world's index, differs from what was saved.
    pub fn unsaved(&self) -> bool {
        !self.dirty.is_empty() || self.entries_unsaved() || self.life_unsaved()
    }

    /// The life the map adds, as edited.
    pub fn life(&self) -> &Life {
        &self.life
    }

    /// Whether the map's life differs from what was saved.
    pub fn life_unsaved(&self) -> bool {
        self.life != self.saved_life
    }

    /// Takes in the life saved, and the life changed after it and not saved, if any.
    pub fn adopt_life(&mut self, saved: Life, unsaved: Option<Life>) {
        self.life = unsaved.unwrap_or_else(|| saved.clone());
        self.saved_life = saved;
        self.changes += 1;
    }

    /// Marks the map's life as saved.
    pub fn life_saved(&mut self) {
        self.saved_life = self.life.clone();
    }

    /// Changes the map's life by `change`, within the gesture under way (one opened if none);
    /// answers whether it changed.
    pub fn set_life(&mut self, change: impl FnOnce(&mut Life) -> bool) -> bool {
        let before = self.life.clone();
        let mut after = before.clone();
        if !change(&mut after) || after == before {
            return false;
        }
        let gesture = self.gesture();
        if gesture.life_before.is_none() {
            gesture.life_before = Some(before);
        }
        self.life = after;
        self.changes += 1;
        true
    }

    /// The changes of the map's life in the gesture under way.
    pub fn pending_life(&self) -> Vec<LifeChange> {
        self.gesture
            .as_ref()
            .and_then(|g| g.life_before.as_ref())
            .map(|before| life::changes(before, &self.life))
            .unwrap_or_default()
    }

    /// Whether the world index's entries differ from what was saved.
    pub fn entries_unsaved(&self) -> bool {
        self.entries != self.saved_entries
    }

    /// The world index's entries the map changed: none where it took an area away.
    pub fn entries(&self) -> &BTreeMap<At, Option<SectorEntry>> {
        &self.entries
    }

    /// Area `at`'s entry in the world's index as the map has it, `base` the index without its
    /// changes.
    pub fn entry(&self, at: At, base: &World) -> Option<SectorEntry> {
        match self.entries.get(&at) {
            Some(entry) => entry.clone(),
            None => base.sectors.iter().find(|e| (e.x, e.y) == at).cloned(),
        }
    }

    /// The world's index as the map has it: `base`'s, each entry it changed in place of `base`'s,
    /// those it took away gone, those it made after the rest in the grid's order.
    pub fn index(&self, base: &World) -> World {
        let mut world = base.clone();
        world
            .sectors
            .retain(|e| !matches!(self.entries.get(&(e.x, e.y)), Some(None)));
        for entry in &mut world.sectors {
            if let Some(Some(changed)) = self.entries.get(&(entry.x, entry.y)) {
                *entry = changed.clone();
            }
        }
        for (at, entry) in &self.entries {
            if let Some(entry) = entry
                && !base.sectors.iter().any(|e| (e.x, e.y) == *at)
            {
                world.sectors.push(entry.clone());
            }
        }
        world
    }

    /// Takes in the entries of the world's index changed before and not saved.
    pub fn adopt_entries(&mut self, entries: BTreeMap<At, Option<SectorEntry>>) {
        self.entries = entries;
        self.changes += 1;
    }

    /// Marks the world index's entries as saved.
    pub fn entries_saved(&mut self) {
        self.saved_entries = self.entries.clone();
    }

    /// Takes in the areas the map made and saved before.
    pub fn adopt_made(&mut self, made: impl IntoIterator<Item = At>) {
        self.made.extend(made);
    }

    /// Whether the map made area `at`, which it may then take away; `base` the index without the
    /// map's changes.
    pub fn made(&self, at: At, base: &World) -> bool {
        let here = matches!(self.entries.get(&at), Some(Some(_)));
        let original = base.sectors.iter().any(|e| (e.x, e.y) == at);
        here && (self.made.contains(&at) || !original)
            || self.made.contains(&at) && !self.entries.contains_key(&at)
    }

    /// The areas the map made that it still has, `base` the index without its changes.
    pub fn made_areas(&self, base: &World) -> Vec<At> {
        let mut made: Vec<At> = self
            .made
            .iter()
            .chain(self.entries.keys())
            .copied()
            .filter(|&at| self.made(at, base))
            .collect();
        made.sort_unstable();
        made.dedup();
        made
    }

    /// A number that changes with every change.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// The steps there are to undo and to redo.
    pub fn depth(&self) -> (usize, usize) {
        (self.undo.len(), self.redo.len())
    }

    /// Starts a gesture of the editor's own, ending one under way.
    pub fn begin(&mut self) -> Result<()> {
        self.begin_as("edit", YOU)
    }

    /// Starts a gesture made by `author` as `label`, ending one under way.
    pub fn begin_as(&mut self, label: &str, author: &str) -> Result<()> {
        self.end()?;
        self.gesture = Some(Gesture::new(
            label,
            author,
            self.dirty.clone(),
            self.entries.clone(),
            self.changes,
        ));
        Ok(())
    }

    /// The areas' changes of the gesture under way: entries, sectors made or taken away, and
    /// buildings, each as it was before and as it is now.
    pub fn pending_sector_changes(&self) -> Vec<SectorChange> {
        let Some(gesture) = &self.gesture else {
            return Vec::new();
        };
        let mut changes = Vec::new();
        for (&at, before) in &gesture.wholes {
            let now = self.sectors.get(&at);
            if before.as_ref().map(|s| &**s) != now.map(|s| &**s) {
                changes.push(SectorChange::Whole {
                    x: at.0,
                    y: at.1,
                    before: before.as_ref().map(|s| Box::new(Sector::clone(s))),
                    after: now.map(|s| Box::new(Sector::clone(s))),
                });
            }
        }
        for (&at, before) in &gesture.entries {
            let now = self.entries.get(&at).cloned().flatten();
            if *before != now {
                changes.push(SectorChange::Entry {
                    x: at.0,
                    y: at.1,
                    before: before.clone(),
                    after: now,
                });
            }
        }
        for (&at, before) in &gesture.structures {
            let Some(sector) = self.sectors.get(&at) else {
                continue;
            };
            let now = (sector.buildings.clone(), sector.layers.clone());
            if *before != now {
                changes.push(SectorChange::Buildings {
                    x: at.0,
                    y: at.1,
                    before: before.clone(),
                    after: now,
                });
            }
        }
        changes.sort_by_key(|c| (c.at(), matches!(c, SectorChange::Whole { .. })));
        changes
    }

    /// The changes of the gesture under way.
    pub fn pending(&self) -> &[Change] {
        self.gesture.as_ref().map_or(&[], |g| &g.step.changes)
    }

    /// The sectors' liquid materials that the gesture under way changed.
    pub fn pending_areas(&self) -> &[AreaChange] {
        self.gesture.as_ref().map_or(&[], |g| &g.step.areas)
    }

    /// The runs of the sectors' objects that the gesture under way changed, by sector.
    pub fn pending_objects(&self) -> Vec<ObjectsChange> {
        let Some(gesture) = &self.gesture else {
            return Vec::new();
        };
        let mut changes: Vec<ObjectsChange> = gesture
            .statics
            .iter()
            .filter_map(|(&at, before)| {
                let now = &self.sectors.get(&at)?.statics;
                (now != before).then(|| ObjectsChange::between(at.0, at.1, before, now))
            })
            .collect();
        changes.sort_unstable_by_key(|c| (c.x, c.y));
        changes
    }

    /// The sectors that the gesture under way changed, in order.
    pub fn pending_sectors(&self) -> Vec<At> {
        let mut sectors: Vec<At> = self
            .pending()
            .iter()
            .filter(|c| c.before != c.after)
            .filter_map(|c| c.cell().sector())
            .chain(
                self.pending_areas()
                    .iter()
                    .filter(|a| a.before != a.after)
                    .map(|a| (a.x, a.y)),
            )
            .chain(self.pending_objects().iter().map(|o| (o.x, o.y)))
            .chain(self.pending_sector_changes().iter().map(SectorChange::at))
            .collect();
        sectors.sort_unstable();
        sectors.dedup();
        sectors
    }

    /// The cell `cell` as it was when the gesture under way began, if it changed it.
    pub fn before_gesture(&self, cell: GlobalCell) -> Option<&Cell> {
        let gesture = self.gesture.as_ref()?;
        let &i = gesture.index.get(&cell)?;
        gesture.step.changes.get(i).map(|c| &c.before)
    }

    /// The sector `at` held, taken from `base` the first time.
    fn held(
        &mut self,
        at: At,
        base: impl FnOnce(At) -> Option<Arc<Sector>>,
    ) -> Option<&mut Arc<Sector>> {
        match self.sectors.entry(at) {
            std::collections::hash_map::Entry::Occupied(held) => Some(held.into_mut()),
            std::collections::hash_map::Entry::Vacant(free) => Some(free.insert(base(at)?)),
        }
    }

    /// The gesture under way, one opened if none is.
    fn gesture(&mut self) -> &mut Gesture {
        let (dirty, entries, changes) = (&self.dirty, &self.entries, self.changes);
        self.gesture.get_or_insert_with(|| {
            Gesture::new("edit", YOU, dirty.clone(), entries.clone(), changes)
        })
    }

    /// Changes the cell `cell` by `change`, its sector taken from `base` the first time; answers
    /// whether it changed. A change outside a gesture opens one, which [`Doc::end`] closes.
    pub fn paint(
        &mut self,
        cell: GlobalCell,
        base: impl FnOnce(At) -> Option<Arc<Sector>>,
        change: impl FnOnce(&mut Cell) -> bool,
    ) -> bool {
        let Some(at) = cell.sector() else {
            return false;
        };
        let Some(sector) = self.held(at, base) else {
            return false;
        };
        let Some(before) = sector.cells.get(cell.index()).cloned() else {
            return false;
        };
        let mut after = before.clone();
        if !change(&mut after) {
            return false;
        }
        if let Some(slot) = Arc::make_mut(sector).cells.get_mut(cell.index()) {
            slot.clone_from(&after);
        }
        let gesture = self.gesture();
        match gesture.index.get(&cell) {
            Some(&i) => gesture.step.changes[i].after = after,
            None => {
                gesture.index.insert(cell, gesture.step.changes.len());
                gesture.step.changes.push(Change {
                    x: cell.x,
                    y: cell.y,
                    before,
                    after,
                });
            }
        }
        self.dirty.insert(at);
        self.changes += 1;
        true
    }

    /// Changes the liquid materials of sector `at` by `change`, the sector taken from `base` the
    /// first time; answers whether they changed. A change outside a gesture opens one.
    pub fn set_liquids(
        &mut self,
        at: At,
        base: impl FnOnce(At) -> Option<Arc<Sector>>,
        change: impl FnOnce(&mut [u8; 2]) -> bool,
    ) -> bool {
        let Some(sector) = self.held(at, base) else {
            return false;
        };
        let before = sector.liquids;
        let mut after = before;
        if !change(&mut after) || after == before {
            return false;
        }
        Arc::make_mut(sector).liquids = after;
        let gesture = self.gesture();
        match gesture.areas.get(&at) {
            Some(&i) => gesture.step.areas[i].after = after,
            None => {
                gesture.areas.insert(at, gesture.step.areas.len());
                gesture.step.areas.push(AreaChange {
                    x: at.0,
                    y: at.1,
                    before,
                    after,
                });
            }
        }
        self.dirty.insert(at);
        self.changes += 1;
        true
    }

    /// Changes the static objects of sector `at` by `change`, the sector taken from `base` the
    /// first time; answers whether they changed. A change outside a gesture opens one.
    pub fn set_statics(
        &mut self,
        at: At,
        base: impl FnOnce(At) -> Option<Arc<Sector>>,
        change: impl FnOnce(&mut Vec<StaticObject>) -> bool,
    ) -> bool {
        let Some(sector) = self.held(at, base) else {
            return false;
        };
        let mut after = sector.statics.clone();
        if !change(&mut after) || after == sector.statics {
            return false;
        }
        let before = std::mem::replace(&mut Arc::make_mut(sector).statics, after);
        self.gesture().statics.entry(at).or_insert(before);
        self.dirty.insert(at);
        self.changes += 1;
        true
    }

    /// Changes area `at`'s entry in the world's index by `change`, `base` the index without the
    /// map's changes; answers whether it changed. A change outside a gesture opens one.
    pub fn set_entry(
        &mut self,
        at: At,
        base: &World,
        change: impl FnOnce(&mut Option<SectorEntry>) -> bool,
    ) -> bool {
        let before = self.entry(at, base);
        let mut after = before.clone();
        if !change(&mut after) || after == before {
            return false;
        }
        self.gesture().entries.entry(at).or_insert(before);
        self.entries.insert(at, after);
        self.changes += 1;
        true
    }

    /// Makes `sector` an area of the map where the map has none; answers whether it did.
    pub fn create_sector(&mut self, sector: Sector) -> bool {
        let at = (sector.x, sector.y);
        if self.sectors.contains_key(&at) {
            return false;
        }
        self.gesture().wholes.entry(at).or_insert(None);
        self.sectors.insert(at, Arc::new(sector));
        self.dirty.insert(at);
        self.changes += 1;
        true
    }

    /// Takes area `at`'s sector away, taken from `base` the first time; answers whether it did.
    pub fn remove_sector(&mut self, at: At, base: impl FnOnce(At) -> Option<Arc<Sector>>) -> bool {
        let Some(sector) = self.held(at, base).map(|s| Arc::clone(s)) else {
            return false;
        };
        self.gesture().wholes.entry(at).or_insert(Some(sector));
        self.sectors.remove(&at);
        self.dirty.insert(at);
        self.changes += 1;
        true
    }

    /// Changes the buildings of sector `at` and their floors' inside layers by `change`, the
    /// sector taken from `base` the first time; answers whether they changed.
    pub fn set_buildings(
        &mut self,
        at: At,
        base: impl FnOnce(At) -> Option<Arc<Sector>>,
        change: impl FnOnce(&mut Vec<Building>, &mut Vec<Layer>) -> bool,
    ) -> bool {
        let Some(sector) = self.held(at, base) else {
            return false;
        };
        let before = (sector.buildings.clone(), sector.layers.clone());
        let (mut buildings, mut layers) = before.clone();
        if !change(&mut buildings, &mut layers) || (&buildings, &layers) == (&before.0, &before.1) {
            return false;
        }
        let held = Arc::make_mut(sector);
        held.buildings = buildings;
        held.layers = layers;
        self.gesture().structures.entry(at).or_insert(before);
        self.dirty.insert(at);
        self.changes += 1;
        true
    }

    /// Ends the gesture under way, a step to undo if it changed anything; answers whether it did.
    pub fn end(&mut self) -> Result<bool> {
        let objects = self.pending_objects();
        let sectors = self.pending_sector_changes();
        let life = self.pending_life();
        let Some(mut gesture) = self.gesture.take() else {
            return Ok(false);
        };
        gesture.step.changes.retain(|c| c.before != c.after);
        gesture.step.areas.retain(|a| a.before != a.after);
        gesture.step.objects = objects;
        gesture.step.sectors = sectors;
        gesture.step.life = life;
        if gesture.step.changes.is_empty()
            && gesture.step.areas.is_empty()
            && gesture.step.objects.is_empty()
            && gesture.step.sectors.is_empty()
            && gesture.step.life.is_empty()
        {
            return Ok(false);
        }
        self.undo.push(gesture.step)?;
        while self.undo.len() > HISTORY {
            self.undo.drop_oldest()?;
        }
        self.redo.clear()?;
        Ok(true)
    }

    /// Takes the gesture under way back, its cells and sectors as they were, and answers what it
    /// changed.
    pub fn abort(&mut self) -> Step {
        let objects = self.pending_objects();
        let sectors = self.pending_sector_changes();
        let life = self.pending_life();
        let Some(gesture) = self.gesture.take() else {
            return Step::default();
        };
        for change in gesture.step.changes.iter().rev() {
            self.set_cell(change.cell(), &change.before);
        }
        for area in &gesture.step.areas {
            self.set_area(area, false);
        }
        for (at, before) in gesture.statics {
            if let Some(sector) = self.sectors.get_mut(&at) {
                Arc::make_mut(sector).statics = before;
            }
        }
        for (at, (buildings, layers)) in gesture.structures {
            if let Some(sector) = self.sectors.get_mut(&at) {
                let sector = Arc::make_mut(sector);
                sector.buildings = buildings;
                sector.layers = layers;
            }
        }
        for (at, before) in gesture.wholes {
            match before {
                Some(sector) => {
                    self.sectors.insert(at, sector);
                }
                None => {
                    self.sectors.remove(&at);
                }
            }
        }
        self.entries = gesture.entries_before;
        if let Some(before) = gesture.life_before {
            self.life = before;
        }
        self.dirty = gesture.dirty_before;
        self.changes = gesture.changes_before;
        let mut step = gesture.step;
        step.changes.retain(|c| c.before != c.after);
        step.areas.retain(|a| a.before != a.after);
        step.objects = objects;
        step.sectors = sectors;
        step.life = life;
        step
    }

    /// Sets the liquid materials of `area`'s sector to those before or after it, if it is in.
    fn set_area(&mut self, area: &AreaChange, after: bool) {
        if let Some(sector) = self.sectors.get_mut(&(area.x, area.y)) {
            Arc::make_mut(sector).liquids = if after { area.after } else { area.before };
        }
    }

    /// Sets the cell `cell`, if its sector is in.
    fn set_cell(&mut self, cell: GlobalCell, to: &Cell) {
        let Some(sector) = cell.sector().and_then(|at| self.sectors.get_mut(&at)) else {
            return;
        };
        if let Some(slot) = Arc::make_mut(sector).cells.get_mut(cell.index()) {
            slot.clone_from(to);
        }
    }

    /// Sets every cell of `step` to its state before or after it, its sectors taken from
    /// `base` where they are not in.
    fn set(&mut self, step: &Step, after: bool, base: &mut impl FnMut(At) -> Option<Arc<Sector>>) {
        for at in sectors_of(step) {
            if !self.sectors.contains_key(&at)
                && let Some(sector) = base(at)
            {
                self.sectors.insert(at, sector);
            }
            if self.sectors.contains_key(&at) {
                self.dirty.insert(at);
            }
        }
        for change in &step.changes {
            self.set_cell(
                change.cell(),
                if after { &change.after } else { &change.before },
            );
        }
        for area in &step.areas {
            self.set_area(area, after);
        }
        for objects in &step.objects {
            if let Some(sector) = self.sectors.get_mut(&(objects.x, objects.y)) {
                objects.apply(&mut Arc::make_mut(sector).statics, after);
            }
        }
        for change in &step.sectors {
            match change {
                SectorChange::Entry {
                    x,
                    y,
                    before,
                    after: now,
                } => {
                    let to = if after { now } else { before };
                    self.entries.insert((*x, *y), to.clone());
                }
                SectorChange::Whole {
                    x,
                    y,
                    before,
                    after: now,
                } => {
                    let to = if after { now } else { before };
                    match to {
                        Some(sector) => {
                            self.sectors
                                .insert((*x, *y), Arc::new(Sector::clone(sector)));
                        }
                        None => {
                            self.sectors.remove(&(*x, *y));
                        }
                    }
                    self.dirty.insert((*x, *y));
                }
                SectorChange::Buildings {
                    x,
                    y,
                    before,
                    after: now,
                } => {
                    let (buildings, layers) = if after { now } else { before };
                    if let Some(sector) = self.sectors.get_mut(&(*x, *y)) {
                        let sector = Arc::make_mut(sector);
                        sector.buildings.clone_from(buildings);
                        sector.layers.clone_from(layers);
                    }
                }
            }
        }
        for change in &step.life {
            let to = if after { &change.after } else { &change.before };
            self.life.set(change.id, to.clone());
        }
        self.changes += 1;
    }

    /// Undoes the last step, its sectors taken from `base` where they are not in; answers the
    /// step, none with nothing to undo.
    pub fn undo(
        &mut self,
        mut base: impl FnMut(At) -> Option<Arc<Sector>>,
    ) -> Result<Option<Step>> {
        self.end()?;
        let Some(step) = self.undo.pop()? else {
            return Ok(None);
        };
        self.set(&step, false, &mut base);
        self.redo.push(step.clone())?;
        Ok(Some(step))
    }

    /// Redoes the last step undone, its sectors taken from `base` where they are not in; answers
    /// the step, none with nothing to redo.
    pub fn redo(
        &mut self,
        mut base: impl FnMut(At) -> Option<Arc<Sector>>,
    ) -> Result<Option<Step>> {
        self.end()?;
        let Some(step) = self.redo.pop()? else {
            return Ok(None);
        };
        self.set(&step, true, &mut base);
        self.undo.push(step.clone())?;
        Ok(Some(step))
    }

    /// Marks sector `at` as saved and lets its copy go, where it is as saved: `saved` tells
    /// whether it is. Answers whether it did.
    pub fn settle(&mut self, at: At, saved: impl FnOnce(&Sector) -> bool) -> bool {
        let Some(sector) = self.sectors.get(&at) else {
            return false;
        };
        if self.gesture.is_some() || !self.dirty.contains(&at) || !saved(sector) {
            return false;
        }
        self.dirty.remove(&at);
        self.sectors.remove(&at);
        true
    }

    /// Takes in a sector edited before and not saved: one of the project's unsaved changes.
    pub fn adopt(&mut self, sector: Sector) {
        let at = (sector.x, sector.y);
        self.sectors.insert(at, Arc::new(sector));
        self.dirty.insert(at);
        self.changes += 1;
    }

    /// Drops every edit not saved and the history, answering the sectors that change back.
    pub fn revert(&mut self) -> Result<Vec<At>> {
        self.gesture = None;
        let mut reverted = self.dirty();
        for at in &reverted {
            self.sectors.remove(at);
        }
        for (at, entry) in &self.entries {
            if self.saved_entries.get(at) != Some(entry) && !reverted.contains(at) {
                reverted.push(*at);
            }
        }
        reverted.sort_unstable();
        self.entries = self.saved_entries.clone();
        self.life = self.saved_life.clone();
        self.dirty.clear();
        self.undo.clear()?;
        self.redo.clear()?;
        self.changes += 1;
        Ok(reverted)
    }

    /// Writes the sectors changed since they were saved into the directory `world` of a layer
    /// over the assets, each at its file `file_of` names, checked first against `sheets` tile
    /// sheets ([`validate::sector`]); marks them saved if `saved`. Answers the sectors written; a
    /// sector that fails its checks stops the writing, those before it written.
    pub fn write(
        &mut self,
        world: &Path,
        file_of: impl Fn(At) -> Option<String>,
        sheets: usize,
        saved: bool,
    ) -> Result<Vec<At>> {
        let mut written = Vec::new();
        for at in self.dirty() {
            let Some(sector) = self.sectors.get(&at) else {
                // An area taken away: the index the save writes leaves it out.
                if saved {
                    self.dirty.remove(&at);
                }
                continue;
            };
            let problems = validate::sector(sector, sheets);
            if !problems.is_empty() {
                bail!("sector {},{}: {}", at.0, at.1, problems.join("; "));
            }
            let bytes =
                validate::encoded(sector).with_context(|| format!("sector {},{}", at.0, at.1))?;
            let file = file_of(at)
                .with_context(|| format!("the world has no sector {},{}", at.0, at.1))?;
            let path = world.join(file);
            write_atomic(&path, &bytes).with_context(|| format!("writing {}", path.display()))?;
            if saved {
                self.dirty.remove(&at);
            }
            written.push(at);
        }
        Ok(written)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::catalog::tests::cell;

    pub(crate) fn sector(x: u32, y: u32) -> Sector {
        Sector {
            x,
            y,
            id: 7,
            liquids: [0; 2],
            cells: (0..4096).map(|i| cell(i % 18, 0x40)).collect(),
            statics: Vec::new(),
            layers: Vec::new(),
            buildings: Vec::new(),
        }
    }

    fn base(at: At) -> Option<Arc<Sector>> {
        (at.0 < 3 && at.1 < 3).then(|| Arc::new(sector(at.0, at.1)))
    }

    fn tile(doc: &Doc, cell: GlobalCell) -> Option<u32> {
        Some(doc.sector(cell.sector()?)?.cells[cell.index()].tile)
    }

    #[test]
    fn a_gesture_is_one_step_that_undoes_and_redoes_whole() {
        let mut doc = Doc::default();
        doc.begin().unwrap();
        for x in 60..70 {
            assert!(doc.paint(GlobalCell::new(x, 3), base, |c| {
                c.tile = 999;
                true
            }));
        }
        // Painted twice, a cell keeps its first state as the one before.
        doc.paint(GlobalCell::new(61, 3), base, |c| {
            c.tile = 1000;
            true
        });
        assert!(doc.end().unwrap());
        assert_eq!(doc.depth(), (1, 0));
        assert_eq!(doc.dirty(), vec![(0, 0), (1, 0)]);
        assert_eq!(tile(&doc, GlobalCell::new(61, 3)), Some(1000));
        assert_eq!(
            sectors_of(&doc.undo(base).unwrap().unwrap()),
            vec![(0, 0), (1, 0)]
        );
        assert_eq!(tile(&doc, GlobalCell::new(61, 3)), Some((3 * 64 + 61) % 18));
        assert_eq!(tile(&doc, GlobalCell::new(64, 3)), Some(3 * 64 % 18));
        doc.redo(base).unwrap();
        assert_eq!(tile(&doc, GlobalCell::new(61, 3)), Some(1000));
        // A new step drops what there was to redo.
        doc.undo(base).unwrap();
        doc.paint(GlobalCell::new(0, 0), base, |c| {
            c.tile = 5;
            true
        });
        doc.end().unwrap();
        assert_eq!(doc.depth(), (1, 0));
    }

    #[test]
    fn nothing_changed_makes_no_step_and_no_sector_outside_the_world() {
        let mut doc = Doc::default();
        doc.begin().unwrap();
        assert!(!doc.paint(GlobalCell::new(1, 1), base, |_| false));
        // A sector the world does not have.
        assert!(!doc.paint(GlobalCell::new(64 * 5, 0), base, |c| {
            c.tile = 1;
            true
        }));
        assert!(!doc.end().unwrap());
        assert!(!doc.unsaved());
        // A change undone within the gesture leaves no step either.
        doc.begin().unwrap();
        let first = tile(&doc, GlobalCell::new(2, 2));
        doc.paint(GlobalCell::new(2, 2), base, |c| {
            c.tile = 77;
            true
        });
        doc.paint(GlobalCell::new(2, 2), base, |c| {
            c.tile = 2 * 64 % 18 + 2;
            true
        });
        // The sector taken in for the first try, unchanged.
        assert_eq!(first, Some(4));
        assert!(!doc.end().unwrap());
    }

    #[test]
    fn random_edits_undone_give_the_sectors_back() {
        let mut doc = Doc::default();
        let originals: HashMap<At, Arc<Sector>> = (0..3)
            .flat_map(|x| (0..3).map(move |y| (x, y)))
            .filter_map(|at| Some((at, base(at)?)))
            .collect();
        // A small generator of its own, the same every run.
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let mut next = move |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % n
        };
        let mut steps = 0;
        for _ in 0..60 {
            doc.begin().unwrap();
            for _ in 0..next(30) {
                let cell = GlobalCell::new(
                    i64::try_from(next(192)).unwrap(),
                    i64::try_from(next(192)).unwrap(),
                );
                let value = u32::try_from(next(5000)).unwrap();
                let flags = u8::try_from(next(16)).unwrap();
                doc.paint(
                    cell,
                    |at| originals.get(&at).cloned(),
                    |c| {
                        c.tile = value;
                        c.flags = flags;
                        true
                    },
                );
            }
            if doc.end().unwrap() {
                steps += 1;
            }
        }
        assert!(steps > 40);
        assert_eq!(doc.depth().0, steps);
        let back = |at: At| originals.get(&at).cloned();
        while doc.undo(back).unwrap().is_some() {}
        for (at, sector) in &doc.sectors {
            assert_eq!(sector.cells, originals[at].cells, "sector {at:?}");
        }
        while doc.redo(back).unwrap().is_some() {}
        while doc.undo(back).unwrap().is_some() {}
        for (at, sector) in &doc.sectors {
            assert_eq!(sector.cells, originals[at].cells, "sector {at:?}");
        }
    }

    #[test]
    fn written_sectors_read_back_and_are_saved() {
        let root = std::env::temp_dir().join(format!("opensacred-doc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut doc = Doc::default();
        doc.paint(GlobalCell::new(70, 5), base, |c| {
            c.tile = 40;
            true
        });
        let file_of = |at: At| Some(format!("sectors/{}-{}.sector", at.0, at.1));
        // A preview's copy leaves it unsaved.
        assert_eq!(doc.write(&root, file_of, 10, false).unwrap(), vec![(1, 0)]);
        assert!(doc.unsaved());
        assert_eq!(doc.write(&root, file_of, 10, true).unwrap(), vec![(1, 0)]);
        assert!(!doc.unsaved());
        let read =
            Sector::decode(&std::fs::read(root.join("sectors/1-0.sector")).unwrap()).unwrap();
        assert_eq!(read.cells[5 * 64 + 6].tile, 40);
        // A tile of a sheet the world lacks is refused.
        doc.paint(GlobalCell::new(70, 5), base, |c| {
            c.tile = 18 * 10;
            true
        });
        let error = doc.write(&root, file_of, 10, true).unwrap_err();
        assert!(error.to_string().contains("sheet 10"), "{error}");
        assert!(doc.unsaved());
        // Reverting drops the edits.
        assert_eq!(doc.revert().unwrap(), vec![(1, 0)]);
        assert!(doc.sector((1, 0)).is_none() && doc.depth() == (0, 0));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_gesture_taken_back_leaves_no_trace_and_tells_its_changes() {
        let mut doc = Doc::default();
        doc.paint(GlobalCell::new(1, 1), base, |c| {
            c.tile = 3;
            true
        });
        doc.end().unwrap();
        let changes = doc.changes();
        doc.begin_as("paint", "agent").unwrap();
        for x in 60..68 {
            doc.paint(GlobalCell::new(x, 1), base, |c| {
                c.tile = 9;
                true
            });
        }
        assert_eq!(doc.pending().len(), 8);
        let tried = doc.abort();
        assert_eq!(tried.changes.len(), 8);
        assert_eq!(doc.dirty(), vec![(0, 0)]);
        assert_eq!(doc.changes(), changes);
        assert_eq!(tile(&doc, GlobalCell::new(65, 1)), Some((64 + 1) % 18));
        assert_eq!(doc.depth(), (1, 0));
    }

    #[test]
    fn a_sectors_liquids_change_in_steps_with_its_cells() {
        let liquids = |doc: &Doc, at: At| doc.sector(at).map(|s| s.liquids);
        let mut doc = Doc::default();
        doc.begin_as("water", "agent").unwrap();
        doc.paint(GlobalCell::new(70, 2), base, |c| {
            c.ground = 0x92;
            true
        });
        assert!(doc.set_liquids((1, 0), base, |l| {
            l[0] = 4;
            true
        }));
        // The same materials again change nothing.
        assert!(!doc.set_liquids((1, 0), base, |l| {
            l[0] = 4;
            true
        }));
        assert_eq!(doc.pending_sectors(), vec![(1, 0)]);
        assert!(doc.end().unwrap());
        assert_eq!(liquids(&doc, (1, 0)), Some([4, 0]));
        let undone = doc.undo(base).unwrap().unwrap();
        assert_eq!(sectors_of(&undone), vec![(1, 0)]);
        assert_eq!(liquids(&doc, (1, 0)), Some([0, 0]));
        doc.redo(base).unwrap();
        assert_eq!(liquids(&doc, (1, 0)), Some([4, 0]));
        // A dry run takes a sector's liquids back.
        doc.begin_as("water", "agent").unwrap();
        doc.set_liquids((2, 2), base, |l| {
            l[1] = 9;
            true
        });
        let tried = doc.abort();
        assert_eq!((tried.changes.len(), tried.areas.len()), (0, 1));
        assert_eq!(liquids(&doc, (2, 2)), Some([0, 0]));
        assert_eq!(doc.dirty(), vec![(1, 0)]);
        // A gesture that changes only liquids is a step.
        doc.begin_as("liquid", YOU).unwrap();
        doc.set_liquids((0, 1), base, |l| {
            l[0] = 7;
            true
        });
        assert!(doc.end().unwrap());
        assert_eq!(doc.depth(), (2, 0));
        assert!(!doc.set_liquids((9, 9), base, |_| true));
    }

    #[test]
    fn a_sectors_objects_change_in_steps_undone_and_taken_back() {
        let object = |cell: u16| StaticObject {
            cell,
            kind: 9,
            flags: 0,
            x: 0,
            y: 0,
            record: 0,
            type_flags: 0,
            mask: 1,
            sprite: 1,
            miniature: None,
            shadow: None,
            floor: None,
            children: Vec::new(),
        };
        let statics = |doc: &Doc, at: At| doc.sector(at).map(|s| s.statics.len());
        let mut doc = Doc::default();
        doc.begin_as("object_place", "agent").unwrap();
        assert!(doc.set_statics((1, 1), base, |list| {
            list.push(object(3));
            true
        }));
        assert!(doc.set_statics((1, 1), base, |list| {
            list.push(object(7));
            true
        }));
        // A change that leaves the list as it is changes nothing.
        assert!(!doc.set_statics((1, 1), base, |_| true));
        assert_eq!(doc.pending_sectors(), vec![(1, 1)]);
        assert_eq!(doc.pending_objects()[0].after.len(), 2);
        assert!(doc.end().unwrap());
        assert_eq!(statics(&doc, (1, 1)), Some(2));
        let undone = doc.undo(base).unwrap().unwrap();
        assert_eq!(sectors_of(&undone), vec![(1, 1)]);
        assert_eq!(statics(&doc, (1, 1)), Some(0));
        doc.redo(base).unwrap();
        assert_eq!(statics(&doc, (1, 1)), Some(2));
        // A dry run gives the objects back.
        doc.begin_as("object_delete", "agent").unwrap();
        doc.set_statics((1, 1), base, |list| {
            list.clear();
            true
        });
        let tried = doc.abort();
        assert_eq!(tried.objects.len(), 1);
        assert_eq!(statics(&doc, (1, 1)), Some(2));
        assert_eq!(doc.depth(), (1, 0));
    }

    #[test]
    fn an_area_is_made_named_in_the_index_undone_and_taken_away() {
        let world = World {
            sectors: vec![opensacred_data::world::SectorEntry {
                x: 0,
                y: 0,
                id: 1,
                file: "sectors/0-0.sector".into(),
                music: 6560,
                area: 3,
                dungeon: false,
                weather: Vec::new(),
                nature: 0,
                reach: None,
            }],
            sheets: Vec::new(),
            atlases: Vec::new(),
            assembled_from: Vec::new(),
        };
        let mut entry = world.sectors[0].clone();
        entry.x = 5;
        entry.id = 2;
        entry.file = "sectors/5-0.sector".into();
        let none = |_: At| None;
        let mut doc = Doc::default();
        doc.begin_as("area_create", "agent").unwrap();
        assert!(doc.create_sector(sector(5, 0)));
        assert!(!doc.create_sector(sector(5, 0)));
        assert!(doc.set_entry((5, 0), &world, |e| {
            *e = Some(entry.clone());
            true
        }));
        assert!(doc.end().unwrap());
        assert!(doc.unsaved() && doc.entries_unsaved());
        assert!(doc.made((5, 0), &world) && !doc.made((0, 0), &world));
        assert_eq!(doc.index(&world).sectors.len(), 2);
        assert_eq!(doc.entry((5, 0), &world).map(|e| e.id), Some(2));
        // The music of the world's own area changed, in its place in the index.
        doc.begin_as("area_set", "agent").unwrap();
        doc.set_entry((0, 0), &world, |e| {
            if let Some(e) = e {
                e.music = 6510;
            }
            true
        });
        doc.end().unwrap();
        assert_eq!(doc.index(&world).sectors[0].music, 6510);
        // Undone, both go; redone, both come back.
        doc.undo(none).unwrap();
        assert_eq!(doc.index(&world).sectors[0].music, 6560);
        let undone = doc.undo(none).unwrap().unwrap();
        assert_eq!(sectors_of(&undone), vec![(5, 0)]);
        assert!(doc.sector((5, 0)).is_none());
        assert_eq!(doc.index(&world).sectors.len(), 1);
        doc.redo(none).unwrap();
        assert!(doc.sector((5, 0)).is_some());
        assert_eq!(doc.index(&world).sectors.len(), 2);
        // Saved, then taken away: the index drops it.
        doc.entries_saved();
        assert!(!doc.entries_unsaved());
        doc.begin_as("area_delete", "agent").unwrap();
        assert!(doc.remove_sector((5, 0), none));
        doc.set_entry((5, 0), &world, |e| {
            *e = None;
            true
        });
        doc.end().unwrap();
        assert!(
            doc.index(&world)
                .sectors
                .iter()
                .all(|e| (e.x, e.y) != (5, 0))
        );
        // A revert puts back what was saved.
        let reverted = doc.revert().unwrap();
        assert!(reverted.contains(&(5, 0)));
        assert_eq!(doc.index(&world).sectors.len(), 2);
    }

    #[test]
    fn a_sectors_buildings_change_in_steps_and_a_dry_run_gives_them_back() {
        let floor = opensacred_data::world::Layer {
            x: 10,
            y: 10,
            width: 2,
            height: 1,
            cells: vec![
                opensacred_data::world::LayerCell {
                    heights2: [0; 4],
                    offsets: [0; 2],
                    flags: 0,
                    ground: 0,
                };
                2
            ],
        };
        let building = Building {
            cell: 650,
            floors: vec![1],
            heights: vec![0],
            open: false,
        };
        let mut doc = Doc::default();
        doc.begin_as("region_copy", "agent").unwrap();
        assert!(doc.set_buildings((0, 0), base, |buildings, layers| {
            layers.push(floor.clone());
            buildings.push(building.clone());
            true
        }));
        doc.end().unwrap();
        assert_eq!(doc.sector((0, 0)).unwrap().buildings.len(), 1);
        doc.undo(base).unwrap();
        assert!(doc.sector((0, 0)).unwrap().layers.is_empty());
        doc.redo(base).unwrap();
        assert_eq!(doc.sector((0, 0)).unwrap().layers.len(), 1);
        doc.begin_as("region_copy", "agent").unwrap();
        doc.set_buildings((0, 0), base, |buildings, _| {
            buildings.clear();
            true
        });
        let tried = doc.abort();
        assert_eq!(tried.sectors.len(), 1);
        assert_eq!(doc.sector((0, 0)).unwrap().buildings.len(), 1);
    }

    #[test]
    fn a_history_on_disk_undoes_in_another_document() {
        let dir = std::env::temp_dir().join(format!("opensacred-doc-disk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let stacks = || {
            (
                Stack::on_disk(&dir.join("undo")).unwrap(),
                Stack::on_disk(&dir.join("redo")).unwrap(),
            )
        };
        let (undo, redo) = stacks();
        let mut doc = Doc::with_stacks(undo, redo);
        doc.begin_as("paint", "agent").unwrap();
        doc.paint(GlobalCell::new(5, 5), base, |c| {
            c.tile = 33;
            true
        });
        doc.end().unwrap();
        // Another process: the sector as the first left it, the history from disk.
        let edited = Sector::clone(doc.sector((0, 0)).unwrap());
        let (undo, redo) = stacks();
        let mut next = Doc::with_stacks(undo, redo);
        next.adopt(edited);
        assert_eq!(next.depth(), (1, 0));
        let step = next.undo(base).unwrap().unwrap();
        assert_eq!(
            (step.label.as_str(), step.author.as_str()),
            ("paint", "agent")
        );
        assert_eq!(tile(&next, GlobalCell::new(5, 5)), Some((5 * 64 + 5) % 18));
        assert_eq!(next.depth(), (0, 1));
        let _ = std::fs::remove_dir_all(dir);
    }
}
