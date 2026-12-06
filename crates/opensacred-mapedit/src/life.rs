//! The life that a map adds to the world, kept as `life/placements.ron` in the project's layer,
//! which the game reads under the assets: creatures, the monsters and the characters, each on a
//! cell, of a level or of their sector's, hostile, peaceful or as their type is made; items lying
//! on the ground; chests and what they give as they open; and portals from a cell to another.
//!
//! The game makes each as the scripts' records make the world's own ([`records`]): a creature a
//! `CreateNPC` (1), an item or a chest a `CreateObj` (8), a chest's contents its `FillChest`s
//! (78), placed after the start script's records and before a save's, so that a save keeps them
//! as it keeps those (a creature killed stays dead, an item taken or a chest emptied stays so); a
//! portal moves the hero from its cell to the other as the hero steps on it.
//!
//! The catalog ([`Catalog`]) is what may be placed: the creatures' types that have a model, by
//! the names the game gives them, with their class and whether they are the heroes' foes as
//! they are made; the items' types that lie on the ground and may be taken, and the chests'.

use std::collections::{BTreeSet, HashMap, HashSet};

use anyhow::{Context, Result};
use opensacred_data::netscript::{Body, Operand, Record, Value};
use opensacred_data::tables::{Creature as CreatureRow, Item};
use opensacred_data::text::sacred_hash;
use opensacred_data::world::Cell;
use serde::{Deserialize, Serialize};

use crate::coords::GlobalCell;
use crate::doc::At;
use crate::inspect;

/// The map's life, relative to the assets and to the project's layer.
pub const FILE: &str = "life/placements.ron";
/// The version of the file's layout.
pub const VERSION: u32 = 1;

/// The scripts' records that the game makes the life by, and their operands' tags.
const CREATE_NPC: u16 = 1;
const CREATE_OBJ: u16 = 8;
const FILL_CHEST: u16 = 78;
const TYPE: u8 = 0x02;
const HEADING: u8 = 0x03;
const POSITION: u8 = 0x04;
const HOSTILE: u8 = 0x08;
const PEACEFUL: u8 = 0x0E;
const LEVEL: u8 = 0x1F;
const VALUE: u8 = 0x53;
const RANDOMS: u8 = 0x57;
/// The level tag that makes a `CreateNPC`'s creature a boss (`fight::BOSS_TAG`).
const BOSS: i32 = 1000;
/// The chests' category of `items.pak`, and the bit of an item's subclass that keeps it from
/// being taken; the categories of the items that lie and may be taken (`npcs::takeable`).
const CHESTS: u8 = 4;
const UNTAKEABLE: u8 = 0x40;
/// The categories of the armour, as the chests' fill takes them.
const ARMOUR: [u8; 10] = [6, 13, 17, 18, 19, 21, 22, 23, 24, 25];
/// The creatures' flags: flying, big.
const FLIES: u8 = 0x01;
const BIG: u8 = 0x02;
/// The most creatures that one placement of a group makes, and how far from its cell they stand.
pub const MOST_GROUP: usize = 30;
const GROUP_REACH: i64 = 6;

/// The map's life.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Life {
    pub version: u32,
    /// The id the next thing placed takes.
    pub next: u32,
    pub placed: Vec<Placed>,
}

impl Default for Life {
    fn default() -> Self {
        Self {
            version: VERSION,
            next: 1,
            placed: Vec::new(),
        }
    }
}

/// A thing placed, and its id, which names it to the tools.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placed {
    pub id: u32,
    pub thing: Thing,
}

/// What may be placed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Thing {
    Creature(Creature),
    Item(Lying),
    Chest(Chest),
    Portal(Portal),
}

/// A creature standing on a cell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Creature {
    /// Its type, of `creatures.ron`.
    pub kind: u32,
    pub at: [i64; 2],
    /// The floor of a building it stands on, 0 the ground.
    #[serde(default)]
    pub floor: u8,
    /// Its level before the difficulty's scaling, held to its sector's levels; none for its
    /// sector's, by the hero's.
    #[serde(default)]
    pub level: Option<u32>,
    /// A boss, of its sector's level and more.
    #[serde(default)]
    pub boss: bool,
    /// Hostile or peaceful to the heroes; none as its type is made.
    #[serde(default)]
    pub hostile: Option<bool>,
    /// The way it faces, in the scripts' degrees.
    #[serde(default)]
    pub heading: u16,
}

/// An item lying on a cell, which the hero may take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lying {
    /// Its type, an `items.pak` slot.
    pub kind: u32,
    pub at: [i64; 2],
    #[serde(default)]
    pub floor: u8,
}

/// A chest on a cell, and what it gives as it opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chest {
    /// Its type, an `items.pak` slot of the chests.
    pub kind: u32,
    pub at: [i64; 2],
    #[serde(default)]
    pub floor: u8,
    /// Items of these types, each made at about the hero's level.
    #[serde(default)]
    pub items: Vec<u32>,
    /// A value: a run of random items and gold that it pays for (nothing in about one case of
    /// six), as the world's chests give.
    #[serde(default)]
    pub value: Option<i32>,
    /// This many random items.
    #[serde(default)]
    pub randoms: u32,
    /// The way it faces, in the scripts' degrees; none as its type stands.
    #[serde(default)]
    pub heading: Option<u16>,
}

/// A portal: the hero stepping on its cell is put on the other, and back where both ways.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Portal {
    pub from: [i64; 2],
    pub to: [i64; 2],
    #[serde(default)]
    pub from_floor: u8,
    #[serde(default)]
    pub to_floor: u8,
    #[serde(default)]
    pub both_ways: bool,
}

/// A cell of `at`.
fn cell(at: [i64; 2]) -> GlobalCell {
    GlobalCell::new(at[0], at[1])
}

impl Thing {
    /// Its kind's name.
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Creature(_) => "creature",
            Self::Item(_) => "item",
            Self::Chest(_) => "chest",
            Self::Portal(_) => "portal",
        }
    }

    /// The cell it stands on, a portal's first.
    pub fn at(&self) -> GlobalCell {
        match self {
            Self::Creature(c) => cell(c.at),
            Self::Item(i) => cell(i.at),
            Self::Chest(c) => cell(c.at),
            Self::Portal(p) => cell(p.from),
        }
    }

    /// The cells it stands on: a portal's two.
    pub fn cells(&self) -> Vec<GlobalCell> {
        match self {
            Self::Portal(p) => vec![cell(p.from), cell(p.to)],
            other => vec![other.at()],
        }
    }

    /// Its type, none for a portal.
    pub fn kind(&self) -> Option<u32> {
        match self {
            Self::Creature(c) => Some(c.kind),
            Self::Item(i) => Some(i.kind),
            Self::Chest(c) => Some(c.kind),
            Self::Portal(_) => None,
        }
    }

    /// It moved by `(dx, dy)` cells, a portal's both ends.
    #[must_use]
    pub fn moved(&self, (dx, dy): (i64, i64)) -> Self {
        let by = |at: [i64; 2]| [at[0] + dx, at[1] + dy];
        let mut moved = self.clone();
        match &mut moved {
            Self::Creature(c) => c.at = by(c.at),
            Self::Item(i) => i.at = by(i.at),
            Self::Chest(c) => c.at = by(c.at),
            Self::Portal(p) => {
                p.from = by(p.from);
                p.to = by(p.to);
            }
        }
        moved
    }
}

impl Life {
    /// The life of the RON text `text`.
    pub fn parse(text: &str) -> Result<Self> {
        let life: Self = ron::from_str(text).context("parsing the map's life")?;
        anyhow::ensure!(
            life.version <= VERSION,
            "the map's life is of a later layout ({}) than this program reads ({VERSION})",
            life.version
        );
        Ok(life)
    }

    /// Its RON text, LF line ends.
    pub fn text(&self) -> Result<String> {
        let config = ron::ser::PrettyConfig::new().new_line("\n".to_owned());
        let mut text =
            ron::ser::to_string_pretty(self, config).context("writing the map's life")?;
        text.push('\n');
        Ok(text)
    }

    /// Places `thing`; answers its id.
    pub fn add(&mut self, thing: Thing) -> u32 {
        let id = self
            .next
            .max(self.placed.iter().map(|p| p.id + 1).max().unwrap_or(1));
        self.next = id + 1;
        self.placed.push(Placed { id, thing });
        id
    }

    /// The thing of id `id`.
    pub fn get(&self, id: u32) -> Option<&Thing> {
        self.placed.iter().find(|p| p.id == id).map(|p| &p.thing)
    }

    /// Puts `thing` as the thing of id `id`, none taking it away, the things in their ids' order.
    pub fn set(&mut self, id: u32, thing: Option<Thing>) {
        match (self.placed.iter().position(|p| p.id == id), thing) {
            (Some(index), Some(thing)) => self.placed[index].thing = thing,
            (Some(index), None) => {
                self.placed.remove(index);
            }
            (None, Some(thing)) => {
                let index = self.placed.partition_point(|p| p.id < id);
                self.placed.insert(index, Placed { id, thing });
                self.next = self.next.max(id + 1);
            }
            (None, None) => {}
        }
    }

    /// The things with a cell from `a` to `b`, both in.
    pub fn within(&self, a: GlobalCell, b: GlobalCell) -> Vec<&Placed> {
        let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
        let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
        self.placed
            .iter()
            .filter(|p| {
                p.thing
                    .cells()
                    .iter()
                    .any(|c| (x0..=x1).contains(&c.x) && (y0..=y1).contains(&c.y))
            })
            .collect()
    }

    /// The things on the cell `at`.
    pub fn on(&self, at: GlobalCell) -> Vec<&Placed> {
        self.within(at, at)
    }
}

/// A portal's way: from a cell and floor to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Way {
    pub from: (i32, i32, u8),
    pub to: (i32, i32, u8),
}

/// What the game makes the life by: the records it places, in the order of the things; each
/// chest's `FillChest`s by the place of its record among them; and the portals' ways.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Made {
    pub records: Vec<Record>,
    pub fills: Vec<(usize, Vec<Record>)>,
    pub ways: Vec<Way>,
    /// The id of the thing of each record.
    pub ids: Vec<u32>,
}

/// An operand.
fn op(tag: u8, value: Value) -> Operand {
    Operand { tag, value }
}

/// A cell's coordinate as the records take it.
fn coordinate(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(i32::MAX)
}

/// The operand of a cell and a floor.
fn position(at: [i64; 2], floor: u8) -> Operand {
    op(
        POSITION,
        Value::I32x3([coordinate(at[0]), coordinate(at[1]), i32::from(floor)]),
    )
}

/// The records that make `life`, as the scripts make the world's own.
pub fn records(life: &Life) -> Made {
    let mut made = Made::default();
    let record = |kind: u16, ops: Vec<Operand>, id: u32, made: &mut Made| {
        made.records.push(Record {
            kind,
            body: Body::Operands(ops),
        });
        made.ids.push(id);
        made.records.len() - 1
    };
    let int = |n: u32| i32::try_from(n).unwrap_or(i32::MAX);
    for placed in &life.placed {
        match &placed.thing {
            Thing::Creature(c) => {
                let mut ops = vec![
                    op(TYPE, Value::I32(int(c.kind))),
                    position(c.at, c.floor),
                    op(HEADING, Value::U16(c.heading)),
                ];
                match c.hostile {
                    Some(true) => ops.push(op(HOSTILE, Value::Marker)),
                    Some(false) => ops.push(op(PEACEFUL, Value::Marker)),
                    None => {}
                }
                if c.boss {
                    ops.push(op(LEVEL, Value::I32(BOSS)));
                } else if let Some(level) = c.level.filter(|&l| l > 0) {
                    ops.push(op(LEVEL, Value::I32(int(level.min(999)))));
                }
                record(CREATE_NPC, ops, placed.id, &mut made);
            }
            Thing::Item(i) => {
                let ops = vec![op(TYPE, Value::I32(int(i.kind))), position(i.at, i.floor)];
                record(CREATE_OBJ, ops, placed.id, &mut made);
            }
            Thing::Chest(c) => {
                let mut ops = vec![op(TYPE, Value::I32(int(c.kind))), position(c.at, c.floor)];
                if let Some(heading) = c.heading {
                    ops.push(op(HEADING, Value::U16(heading)));
                }
                let at = record(CREATE_OBJ, ops, placed.id, &mut made);
                let fill = |ops: Vec<Operand>| Record {
                    kind: FILL_CHEST,
                    body: Body::Operands(ops),
                };
                let mut fills: Vec<Record> = Vec::new();
                if let Some(value) = c.value.filter(|&v| v > 0) {
                    fills.push(fill(vec![op(VALUE, Value::I32(value))]));
                }
                for &item in &c.items {
                    fills.push(fill(vec![op(TYPE, Value::I32(int(item)))]));
                }
                if c.randoms > 0 {
                    fills.push(fill(vec![op(RANDOMS, Value::I32(int(c.randoms)))]));
                }
                made.fills.push((at, fills));
            }
            Thing::Portal(p) => {
                let end = |at: [i64; 2], floor: u8| (coordinate(at[0]), coordinate(at[1]), floor);
                let (from, to) = (end(p.from, p.from_floor), end(p.to, p.to_floor));
                made.ways.push(Way { from, to });
                if p.both_ways {
                    made.ways.push(Way { from: to, to: from });
                }
            }
        }
    }
    made
}

/// A creature's type that may be placed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CreatureType {
    pub kind: u32,
    pub name: String,
    pub class: u8,
    /// Whether it is the heroes' foe as it is made.
    pub foe: bool,
    pub flies: bool,
    pub big: bool,
}

/// An item's or a chest's type that may be placed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ItemType {
    pub kind: u32,
    pub name: String,
    pub category: u8,
    /// What it is: a weapon, armour, a ring, a potion, an amulet, a rune, another item, a chest.
    pub group: &'static str,
}

/// What may be placed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    pub creatures: Vec<CreatureType>,
    pub items: Vec<ItemType>,
    pub chests: Vec<ItemType>,
}

/// What an item of `category` is.
fn group_of(category: u8) -> &'static str {
    match category {
        CHESTS => "chest",
        5 => "weapon",
        8 => "ring",
        9 => "potion",
        20 => "amulet",
        28 => "rune",
        c if ARMOUR.contains(&c) => "armour",
        _ => "item",
    }
}

/// Whether an item lies on the ground and may be taken (`npcs::takeable`).
fn takeable(item: &Item) -> bool {
    matches!(item.category(), 5..=9 | 13..=25 | 28 | 29 | 33) && item.subclass & UNTAKEABLE == 0
}

/// The names of the game's texts `ftl` (`text/en-US/global.ftl`), by their hashes: each message
/// `id-N = text` of one line.
pub fn names(ftl: &str) -> HashMap<u32, String> {
    ftl.lines()
        .filter_map(|line| {
            let (id, text) = line.split_once(" = ")?;
            let id: u32 = id.strip_prefix("id-")?.trim().parse().ok()?;
            let text = text.trim();
            (!text.is_empty()).then(|| (id, text.trim_matches('"').to_owned()))
        })
        .collect()
}

/// The name that `names` give the type `kind`: the text named by its number; else its model's
/// name made plain, `stone_chest_01.grn` as `stone chest 01`, and its number.
fn name_of(names: &HashMap<u32, String>, kind: u32, model: &str) -> String {
    names
        .get(&sacred_hash(kind.to_string().as_bytes()))
        .cloned()
        .unwrap_or_else(|| {
            let stem = model
                .rsplit_once('.')
                .map_or(model, |(stem, _)| stem)
                .replace('_', " ")
                .to_lowercase();
            format!("{} ({kind})", stem.trim())
        })
}

impl Catalog {
    /// The catalog of the creatures' types `creatures` and the items' types `items`, of those
    /// whose models `models` (their `.GRN` names, upper-cased) has, named by `names` ([`names`]),
    /// whether a type is the heroes' foe told by `foe(class, type)`.
    pub fn build(
        creatures: &[CreatureRow],
        items: &[Item],
        names: &HashMap<u32, String>,
        models: &HashSet<String>,
        foe: impl Fn(u8, u32) -> bool,
    ) -> Self {
        let by_slot: HashMap<u32, &Item> = items.iter().map(|i| (i.slot, i)).collect();
        let modelled = |item: &Item| models.contains(&item.name.to_ascii_uppercase());
        let mut catalog = Self::default();
        let mut seen = BTreeSet::new();
        for row in creatures {
            let Some(item) = by_slot.get(&row.id).filter(|i| modelled(i)) else {
                continue;
            };
            if !seen.insert(row.id) {
                continue;
            }
            catalog.creatures.push(CreatureType {
                kind: row.id,
                name: name_of(names, row.id, &item.name),
                class: row.class,
                foe: foe(row.class, row.id),
                flies: row.flags & FLIES != 0,
                big: row.flags & BIG != 0,
            });
        }
        for item in items.iter().filter(|i| modelled(i)) {
            let category = item.category();
            let typed = |item: &Item| ItemType {
                kind: item.slot,
                name: name_of(names, item.slot, &item.name),
                category,
                group: group_of(category),
            };
            if category == CHESTS {
                catalog.chests.push(typed(item));
            } else if takeable(item) {
                catalog.items.push(typed(item));
            }
        }
        catalog
    }

    pub fn creature(&self, kind: u32) -> Option<&CreatureType> {
        self.creatures.iter().find(|c| c.kind == kind)
    }

    pub fn item(&self, kind: u32) -> Option<&ItemType> {
        self.items.iter().find(|i| i.kind == kind)
    }

    pub fn chest(&self, kind: u32) -> Option<&ItemType> {
        self.chests.iter().find(|i| i.kind == kind)
    }

    /// The name of the type of `thing`.
    pub fn name(&self, thing: &Thing) -> Option<&str> {
        match thing {
            Thing::Creature(c) => self.creature(c.kind).map(|t| t.name.as_str()),
            Thing::Item(i) => self.item(i.kind).map(|t| t.name.as_str()),
            Thing::Chest(c) => self.chest(c.kind).map(|t| t.name.as_str()),
            Thing::Portal(_) => Some("portal"),
        }
    }
}

/// Whether `text` matches every word of `query`, case aside.
pub fn matches(text: &str, query: &str) -> bool {
    let text = text.to_lowercase();
    query
        .split_whitespace()
        .all(|word| text.contains(&word.to_lowercase()))
}

/// Whether a thing may stand on the cell `data`: walkable, of no building's wall.
pub fn stands_on(data: &Cell) -> bool {
    inspect::walkable(data)
}

/// `count` cells about `at` that `free` lets a creature stand on, `at` first, the nearer first,
/// taken among those of a ring by `seed`; none of `taken`.
pub fn spread(
    at: GlobalCell,
    count: usize,
    seed: u64,
    taken: &HashSet<GlobalCell>,
    free: impl Fn(GlobalCell) -> bool,
) -> Vec<GlobalCell> {
    let count = count.clamp(1, MOST_GROUP);
    let mut chosen = Vec::new();
    let mut state = seed | 1;
    let mut next = || {
        // A small xorshift: the same cells for the same seed.
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for reach in 0..=GROUP_REACH {
        let mut ring: Vec<GlobalCell> = (-reach..=reach)
            .flat_map(|dy| (-reach..=reach).map(move |dx| (dx, dy)))
            .filter(|&(dx, dy)| dx.abs().max(dy.abs()) == reach)
            .map(|(dx, dy)| GlobalCell::new(at.x + dx, at.y + dy))
            .filter(|c| !taken.contains(c) && free(*c))
            .collect();
        while !ring.is_empty() && chosen.len() < count {
            let index = usize::try_from(next() % ring.len() as u64).unwrap_or(0);
            chosen.push(ring.swap_remove(index));
        }
        if chosen.len() >= count {
            break;
        }
    }
    chosen
}

/// What is wrong with the things of `life`: a type that `catalog` lacks, a cell that no area of
/// the map has (`exists`) or that nothing may stand on (`cell`); by id.
pub fn check(
    life: &Life,
    catalog: Option<&Catalog>,
    exists: impl Fn(At) -> bool,
    cell: impl Fn(GlobalCell) -> Option<Cell>,
) -> Vec<(u32, String)> {
    let mut problems = Vec::new();
    for placed in &life.placed {
        let thing = &placed.thing;
        if let Some(catalog) = catalog
            && thing.kind().is_some()
            && catalog.name(thing).is_none()
        {
            problems.push((
                placed.id,
                format!(
                    "no {} type {} that the game can place",
                    thing.kind_name(),
                    thing.kind().unwrap_or(0)
                ),
            ));
        }
        for at in thing.cells() {
            if !at.sector().is_some_and(&exists) {
                problems.push((placed.id, format!("cell {},{} lies in no area", at.x, at.y)));
                continue;
            }
            match cell(at) {
                Some(data) if stands_on(&data) => {}
                Some(_) => problems.push((
                    placed.id,
                    format!("cell {},{} cannot be walked on", at.x, at.y),
                )),
                None => {}
            }
        }
    }
    problems
}

/// A change of the life within a step: the thing of an id before and after, none where there was
/// or is none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub id: u32,
    pub before: Option<Thing>,
    pub after: Option<Thing>,
}

/// The changes from `before` to `after`, by id.
pub fn changes(before: &Life, after: &Life) -> Vec<Change> {
    let old: HashMap<u32, &Thing> = before.placed.iter().map(|p| (p.id, &p.thing)).collect();
    let new: HashMap<u32, &Thing> = after.placed.iter().map(|p| (p.id, &p.thing)).collect();
    let ids: BTreeSet<u32> = old.keys().chain(new.keys()).copied().collect();
    ids.into_iter()
        .filter_map(|id| {
            let (b, a) = (old.get(&id).copied(), new.get(&id).copied());
            (b != a).then(|| Change {
                id,
                before: b.cloned(),
                after: a.cloned(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
