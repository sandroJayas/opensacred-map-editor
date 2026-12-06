//! The map's life in the editor (`opensacred_mapedit::life`): the creatures' types, the items'
//! and the chests' that it may place, read from the game's tables, texts and models as the editor
//! opens ([`Types`]); on the life's layer the brush places what the palette chooses on the cell
//! clicked (a creature, or a group of them about it, an item, a chest and what it gives, or a
//! portal by its two cells, one click each), and the inspect tool chooses the thing on a cell,
//! which Delete or the palette's button takes away. Each is one of the shared operations
//! (`creature_add`, `item_add`, `chest_add`, `portal_add`, `life_delete`), a step to undo.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use clap::ValueEnum;
use opensacred_data::tables::{CREATURES, Creature, Item};
use opensacred_mapedit::coords::GlobalCell;
use opensacred_mapedit::doc::YOU;
use opensacred_mapedit::life::{self, Catalog, Thing};
use serde_json::{Value, json};

use super::agent;
use super::edits::Edits;
use super::pick::Hover;
use super::playtest::Told;
use super::tools::{Layer, Tool, Tools};
use crate::frame::{self, HoldsControl};
use crate::game::{AppState, Data};

/// The types that the map's life may place, once read.
#[derive(Resource, Default)]
pub struct Types {
    pub catalog: Option<Arc<Catalog>>,
    task: Option<Task<Result<Catalog>>>,
    pub failed: Option<String>,
}

/// What the life's tools place.
#[derive(ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    #[default]
    Creature,
    Item,
    Chest,
    Portal,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Creature, Self::Item, Self::Chest, Self::Portal];

    pub fn label(self) -> &'static str {
        match self {
            Self::Creature => "Creatures",
            Self::Item => "Items",
            Self::Chest => "Chests",
            Self::Portal => "Portals",
        }
    }
}

/// The life's tools: what they place and how, the palette's search, and the thing chosen.
#[derive(Resource, Clone, Debug, PartialEq, Eq)]
pub struct Lives {
    pub kind: Kind,
    /// The type chosen of each kind but the portals.
    pub creature: Option<u32>,
    pub item: Option<u32>,
    pub chest: Option<u32>,
    /// A creature's group, level (none for its area's), boss, and hostility (none as its type).
    pub count: u8,
    pub level: Option<u32>,
    pub boss: bool,
    pub hostile: Option<bool>,
    /// A chest's value and random items.
    pub value: i32,
    pub randoms: u32,
    /// A portal's first cell, clicked, and whether it leads back.
    pub from: Option<GlobalCell>,
    pub both_ways: bool,
    /// The palette's search, whether its box takes the keys, and its page.
    pub search: String,
    pub typing: bool,
    pub page: usize,
    /// The thing chosen, by its id.
    pub chosen: Option<u32>,
}

impl Default for Lives {
    fn default() -> Self {
        Self {
            kind: Kind::Creature,
            creature: None,
            item: None,
            chest: None,
            count: 1,
            level: None,
            boss: false,
            hostile: None,
            value: 300,
            randoms: 0,
            from: None,
            both_ways: true,
            search: String::new(),
            typing: false,
            page: 0,
            chosen: None,
        }
    }
}

/// The groups' sizes, the levels and the chests' values that the palette offers.
pub const COUNTS: [u8; 5] = [1, 3, 5, 8, 12];
pub const LEVELS: [Option<u32>; 6] = [None, Some(1), Some(5), Some(10), Some(20), Some(40)];
pub const VALUES: [i32; 5] = [0, 100, 300, 1000, 3000];

/// The catalog of the game's tables, texts and models under `assets`.
fn read(assets: &Path) -> Result<Catalog> {
    let tables = assets.join("tables");
    let text = |name: &str| {
        crate::files::read_to_string(tables.join(name)).map_err(|e| anyhow!("reading {name}: {e}"))
    };
    let creatures: Vec<Creature> =
        ron::from_str(&text(CREATURES)?).map_err(|e| anyhow!("parsing {CREATURES}: {e}"))?;
    let items: Vec<Item> =
        ron::from_str(&text("items.ron")?).map_err(|e| anyhow!("parsing items.ron: {e}"))?;
    let ftl = crate::files::read_to_string(assets.join(opensacred_data::text::GLOBAL))
        .unwrap_or_default();
    let models: HashSet<String> = crate::npcs::model_files(assets)?.into_keys().collect();
    Ok(Catalog::build(
        &creatures,
        &items,
        &life::names(&ftl),
        &models,
        opensacred_rules::minds::hostile_to_heroes,
    ))
}

fn start(mut types: ResMut<Types>, data: Res<Data>) {
    let assets = data.0.assets.clone();
    types.task = Some(AsyncComputeTaskPool::get().spawn(async move { read(&assets) }));
}

fn finish(mut types: ResMut<Types>) {
    let Some(task) = types.task.as_mut() else {
        return;
    };
    let Some(read) = block_on(poll_once(task)) else {
        return;
    };
    types.task = None;
    match read {
        Ok(catalog) => {
            info!(
                "editor: life: {} creatures' types, {} items', {} chests'",
                catalog.creatures.len(),
                catalog.items.len(),
                catalog.chests.len()
            );
            types.catalog = Some(Arc::new(catalog));
        }
        Err(e) => {
            error!("editor: the life's types: {e:#}");
            types.failed = Some(format!("{e:#}"));
        }
    }
}

/// The life's catalog, or why there is none yet.
pub fn catalog(world: &World) -> Result<Arc<Catalog>, String> {
    let types = world.resource::<Types>();
    types.catalog.clone().ok_or_else(|| match &types.failed {
        Some(e) => format!("the life's types did not read: {e}"),
        None => "the editor is still reading the life's types: try again in a moment".into(),
    })
}

/// The types of `kind` that `search` finds, as the palette lists them: a type and its name.
pub fn listed(catalog: &Catalog, kind: Kind, search: &str) -> Vec<(u32, String, Option<bool>)> {
    match kind {
        Kind::Creature => catalog
            .creatures
            .iter()
            .filter(|c| life::matches(&format!("{} {}", c.name, c.kind), search))
            .map(|c| (c.kind, c.name.clone(), Some(c.foe)))
            .collect(),
        Kind::Item | Kind::Chest => {
            let list = if kind == Kind::Item {
                &catalog.items
            } else {
                &catalog.chests
            };
            list.iter()
                .filter(|i| life::matches(&format!("{} {} {}", i.name, i.kind, i.group), search))
                .map(|i| (i.kind, i.name.clone(), None))
                .collect()
        }
        Kind::Portal => Vec::new(),
    }
}

/// A line that tells a thing of the map's life.
pub fn describe(id: u32, thing: &Thing, catalog: Option<&Catalog>) -> String {
    let name = catalog
        .and_then(|c| c.name(thing))
        .map_or_else(|| thing.kind().unwrap_or(0).to_string(), str::to_owned);
    let at = thing.at();
    match thing {
        Thing::Creature(c) => {
            let level = c
                .level
                .map_or_else(|| "its area's level".to_owned(), |l| format!("level {l}"));
            let side = match c.hostile {
                Some(true) => ", hostile",
                Some(false) => ", peaceful",
                None => "",
            };
            let boss = if c.boss { ", a boss" } else { "" };
            format!("#{id} {name} on {},{}: {level}{boss}{side}", at.x, at.y)
        }
        Thing::Item(_) => format!("#{id} {name} lying on {},{}", at.x, at.y),
        Thing::Chest(c) => format!(
            "#{id} {name} on {},{}: value {}, {} random items, {} items named",
            at.x,
            at.y,
            c.value.unwrap_or(0),
            c.randoms,
            c.items.len()
        ),
        Thing::Portal(p) => format!(
            "#{id} portal from {},{} to {},{}{}",
            p.from[0],
            p.from[1],
            p.to[0],
            p.to[1],
            if p.both_ways { " and back" } else { "" }
        ),
    }
}

/// Runs a shared operation as `you`.
fn operation(world: &mut World, request: &Value) -> Result<Value, String> {
    agent::run(world, request, YOU).map(|reply| reply.value)
}

/// Places what the life's tools place on the cell `at`; answers its line.
pub fn place(world: &mut World, at: GlobalCell) -> Result<String, String> {
    let lives = world.resource::<Lives>().clone();
    let cell = json!([at.x, at.y]);
    let request = match lives.kind {
        Kind::Creature => {
            let kind = lives
                .creature
                .ok_or("choose a creature's type in the palette first")?;
            let mut request = json!({"op": "creature_add", "type": kind, "at": cell,
                "count": lives.count, "boss": lives.boss, "seed": at.x.unsigned_abs() + at.y.unsigned_abs()});
            if let Some(level) = lives.level {
                request["level"] = json!(level);
            }
            if let Some(hostile) = lives.hostile {
                request["hostile"] = json!(hostile);
            }
            request
        }
        Kind::Item => {
            let kind = lives
                .item
                .ok_or("choose an item's type in the palette first")?;
            json!({"op": "item_add", "type": kind, "at": cell})
        }
        Kind::Chest => {
            let mut request = json!({"op": "chest_add", "at": cell, "randoms": lives.randoms});
            if let Some(kind) = lives.chest {
                request["type"] = json!(kind);
            }
            if lives.value > 0 {
                request["value"] = json!(lives.value);
            }
            request
        }
        Kind::Portal => {
            let Some(from) = lives.from else {
                world.resource_mut::<Lives>().from = Some(at);
                return Ok(format!(
                    "a portal from {},{}: now click the cell it leads to",
                    at.x, at.y
                ));
            };
            world.resource_mut::<Lives>().from = None;
            json!({"op": "portal_add", "from": [from.x, from.y], "to": cell,
                "both_ways": lives.both_ways})
        }
    };
    let reply = operation(world, &request)?;
    if let Some(id) = reply["placed"][0]["id"].as_u64() {
        world.resource_mut::<Lives>().chosen = u32::try_from(id).ok();
    }
    Ok(reply["told"].as_str().unwrap_or("placed").to_owned())
}

/// Chooses the thing of the map's life on the cell `at`, if any; answers its line.
pub fn choose(world: &mut World, at: GlobalCell) -> String {
    let found = world
        .resource::<Edits>()
        .doc
        .life()
        .on(at)
        .first()
        .map(|p| (p.id, p.thing.clone()));
    let catalog = catalog(world).ok();
    let mut lives = world.resource_mut::<Lives>();
    match found {
        Some((id, thing)) => {
            lives.chosen = Some(id);
            describe(id, &thing, catalog.as_deref())
        }
        None => {
            lives.chosen = None;
            format!("nothing of the map's life on {},{}", at.x, at.y)
        }
    }
}

/// Takes the thing chosen away.
pub fn delete(world: &mut World) -> Result<String, String> {
    let id = world
        .resource::<Lives>()
        .chosen
        .ok_or("nothing chosen: click a thing with the inspect tool (V)")?;
    let reply = operation(world, &json!({"op": "life_delete", "ids": [id]}))?;
    world.resource_mut::<Lives>().chosen = None;
    Ok(reply["told"].as_str().unwrap_or("taken away").to_owned())
}

/// Does what `tool` does with the map's life at a click on the cell `at`; answers its line.
pub fn click(world: &mut World, tool: Tool, at: GlobalCell) -> Result<String, String> {
    match tool {
        Tool::Select | Tool::Pick => Ok(choose(world, at)),
        Tool::Brush | Tool::Rectangle | Tool::Fill => place(world, at),
    }
}

/// Types into the palette's search while its box takes the keys.
fn typing(
    mut lives: ResMut<Lives>,
    mut input: MessageReader<KeyboardInput>,
    (buttons, hover): (Res<ButtonInput<MouseButton>>, Res<Hover>),
) {
    if !lives.typing {
        input.clear();
        return;
    }
    if buttons.just_pressed(MouseButton::Left) && hover.0.cell.is_some() {
        lives.typing = false;
        return;
    }
    for event in input.read() {
        if event.state != ButtonState::Pressed {
            continue;
        }
        match &event.logical_key {
            Key::Enter | Key::Escape => lives.typing = false,
            Key::Backspace => {
                if lives.search.pop().is_some() {
                    lives.page = 0;
                }
            }
            _ => {
                if let Some(text) = &event.text
                    && text.chars().all(|c| !c.is_control())
                    && lives.search.chars().count() < 40
                {
                    lives.search.push_str(text);
                    lives.page = 0;
                }
            }
        }
    }
}

/// Whether the search's box leaves the keys to the editor.
fn keys_free(lives: Option<Res<Lives>>) -> bool {
    lives.is_none_or(|lives| !lives.typing)
}

/// Delete or Backspace takes the thing chosen away, on the life's layer.
fn keys(world: &mut World) {
    let keys = world.resource::<ButtonInput<KeyCode>>();
    if !keys.any_just_pressed([KeyCode::Delete, KeyCode::Backspace]) {
        return;
    }
    if world.resource::<Tools>().layer != Layer::Life || world.resource::<Lives>().chosen.is_none()
    {
        return;
    }
    let line = delete(world).unwrap_or_else(|e| e);
    world.resource_mut::<Told>().0 = line;
}

pub struct LifePlugin;

impl Plugin for LifePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Types>()
            .init_resource::<Lives>()
            .hold_control(keys_free)
            .add_systems(Startup, start)
            .add_systems(
                Update,
                (finish, typing, keys.in_set(frame::Menus))
                    .chain()
                    .run_if(in_state(AppState::Editor)),
            );
    }
}
