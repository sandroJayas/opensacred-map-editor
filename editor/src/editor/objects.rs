//! The objects in the editor (`opensacred_mapedit::objects`): their types, mined from the world's
//! sectors off the main thread the first time, some three seconds, and kept in the project's
//! cache, where the agents' tools find them too ([`Kinds`]); the objects chosen ([`Chosen`]); and
//! what the tools do on the objects' layer. The inspect tool chooses objects — a click one, Shift
//! more, a drag over the ground a box of them — and drags the chosen to move them by whole cells;
//! the brush places the type chosen in the palette on the cell clicked and on each cell it crosses,
//! or scatters the types chosen over its square when larger; the rectangle and the fill scatter
//! them; the eyedropper takes an object's type; with the palette's "Take away" on, they take
//! objects away instead. Delete or Backspace takes the chosen away, Command-D copies them a cell
//! down, Esc lets them go. The palette's search of the types takes the keys while its box is open
//! ([`Search`]).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use opensacred_data::texture;
use opensacred_data::world::{StaticObject, sprite_image};
use opensacred_mapedit::coords::GlobalCell;
use opensacred_mapedit::doc::{At, Doc};
use opensacred_mapedit::objects::{
    self, Done, Group, ObjectCatalog, ObjectMiner, ObjectType, Picture, Slot,
};
use opensacred_mapedit::paint;

use super::Editor;
use super::edits::{self, Edits};
use super::pick::{Hover, ObjectRef};
use super::playtest::Told;
use super::tools::{Layer, Tool, Tools};
use super::view::View;
use crate::frame::{self, HoldsControl};
use crate::game::{AppState, Data};
use crate::sectors::Shared;
use crate::terrain;

/// The objects' types, once mined.
#[derive(Resource, Default)]
pub struct Kinds {
    pub catalog: Option<Arc<ObjectCatalog>>,
    task: Option<Task<Result<ObjectCatalog>>>,
    pub failed: Option<String>,
}

/// The catalog cached in `cache` for assets of `version`, else mined from the world's sectors and
/// cached there.
fn load_or_mine(cache: &Path, shared: &Shared, version: &str) -> Result<ObjectCatalog> {
    if let Some(catalog) = objects::cached(cache, version) {
        return Ok(catalog);
    }
    let names: HashMap<u32, String> = shared
        .tables
        .items()
        .map(|items| {
            items
                .iter()
                .map(|item| (item.slot, item.name.clone()))
                .collect()
        })
        .unwrap_or_default();
    let mut miner = ObjectMiner::default();
    for entry in &shared.world.sectors {
        let sector = terrain::read_sector(&shared.assets, &shared.world, (entry.x, entry.y))?
            .ok_or_else(|| anyhow!("no sector {},{}", entry.x, entry.y))?;
        miner.add(&sector);
    }
    let catalog = miner.finish(version, |kind| names.get(&kind).cloned(), &shared.sprites);
    if let Err(e) = objects::keep(cache, &catalog) {
        warn!(
            "editor: caching the objects' types in {}: {e:#}",
            cache.display()
        );
    }
    Ok(catalog)
}

fn start(mut kinds: ResMut<Kinds>, editor: Res<Editor>, data: Res<Data>) {
    let cache = editor.project.cache();
    let version = editor.version.clone();
    let shared = Arc::clone(&data.0);
    kinds.task = Some(
        AsyncComputeTaskPool::get().spawn(async move { load_or_mine(&cache, &shared, &version) }),
    );
}

fn finish(mut kinds: ResMut<Kinds>) {
    let Some(task) = kinds.task.as_mut() else {
        return;
    };
    let Some(mined) = block_on(poll_once(task)) else {
        return;
    };
    kinds.task = None;
    match mined {
        Ok(catalog) => {
            info!("editor: {} types of objects", catalog.types.len());
            kinds.catalog = Some(Arc::new(catalog));
        }
        Err(e) => {
            error!("editor: the objects' types: {e:#}");
            kinds.failed = Some(format!("{e:#}"));
        }
    }
}

/// The objects' types, or why there are none yet.
pub fn catalog(world: &World) -> Result<Arc<ObjectCatalog>, String> {
    let kinds = world.resource::<Kinds>();
    kinds.catalog.clone().ok_or_else(|| match &kinds.failed {
        Some(e) => format!("the objects' types did not read: {e}"),
        None => "the editor is still reading the objects' types: try again in a few seconds".into(),
    })
}

/// The objects chosen, in order.
#[derive(Resource, Default, Debug, Clone, PartialEq, Eq)]
pub struct Chosen(pub Vec<Slot>);

/// The palette's search of the types, and whether its box takes the keys.
#[derive(Resource, Default, Debug, Clone, PartialEq, Eq)]
pub struct Search {
    pub text: String,
    pub typing: bool,
}

/// A drag of the inspect tool on the objects' layer under way: a box chosen from a cell, or the
/// chosen objects moved from one; the cell the pointer is over now.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drag {
    #[default]
    None,
    Box {
        from: GlobalCell,
        to: GlobalCell,
        add: bool,
    },
    Move {
        from: GlobalCell,
        to: GlobalCell,
    },
}

/// Counts the scatters, so that each lays its own pattern.
#[derive(Resource, Default)]
struct Scatters(u64);

/// The place of `object` among its sector's objects, its parent's for an attached one.
pub fn slot_of(view: &View, object: &ObjectRef) -> Option<Slot> {
    let sector = view.sector(object.sector)?;
    let &index = object.path.first()?;
    let target = sector.statics.get(index)?;
    let first = sector.statics.partition_point(|o| o.cell < target.cell);
    Some(Slot {
        cell: cell_in(object.sector, target.cell),
        slot: index - first,
    })
}

/// The global cell of cell `index` of sector `at`.
fn cell_in(at: At, index: u16) -> GlobalCell {
    GlobalCell::new(
        i64::from(at.0) * 64 + i64::from(index % 64),
        i64::from(at.1) * 64 + i64::from(index / 64),
    )
}

/// The object at `slot` among the sectors shown.
pub fn object_at(view: &View, slot: Slot) -> Option<&StaticObject> {
    let sector = view.sector(slot.cell.sector()?)?;
    let index = objects::index_of(
        &sector.statics,
        u16::try_from(slot.cell.index()).ok()?,
        slot.slot,
    )?;
    sector.statics.get(index)
}

/// The objects of `cells` among the sectors shown that the tools may take, of `kinds` if any are
/// given.
fn in_cells(view: &View, cells: &[GlobalCell], kinds: &[(u32, u16)]) -> Vec<Slot> {
    let mut found = Vec::new();
    for &cell in cells {
        let Some(sector) = cell.sector().and_then(|at| view.sector(at)) else {
            continue;
        };
        let index = u16::try_from(cell.index()).unwrap_or(0);
        for (slot, object) in objects::in_cell(&sector.statics, index).iter().enumerate() {
            if !objects::locked(object)
                && (kinds.is_empty() || kinds.iter().any(|k| k.0 == object.kind))
            {
                found.push(Slot { cell, slot });
            }
        }
    }
    found
}

/// The types chosen in the palette, or what to do to choose one.
fn chosen_types<'a>(
    tools: &Tools,
    catalog: &'a ObjectCatalog,
) -> Result<Vec<&'a ObjectType>, String> {
    let types: Vec<&ObjectType> = tools
        .kinds
        .iter()
        .filter_map(|&(kind, variant)| catalog.get(kind, variant))
        .collect();
    if types.is_empty() {
        Err("choose a type of object in the palette, or take one with the eyedropper".into())
    } else {
        Ok(types)
    }
}

/// Runs `edit` within the gesture under way among the sectors shown, the view showing the
/// sectors the gesture changed; answers what it did.
fn within(
    world: &mut World,
    edit: impl FnOnce(&mut Doc, objects::Base, &ObjectCatalog, &mut Done) -> Result<(), String>,
) -> Result<Done, String> {
    let catalog = catalog(world)?;
    world.resource_scope(|world, mut edits: Mut<Edits>| {
        let mut done = Done::default();
        let outcome = {
            let view = world.resource::<View>();
            let base = |at: At| view.sector(at).cloned();
            edit(&mut edits.doc, &base, &catalog, &mut done)
        };
        let mut view = world.resource_mut::<View>();
        for at in edits.doc.pending_sectors() {
            if let Some(sector) = edits.doc.sector(at) {
                view.replace(at, Arc::clone(sector));
            }
        }
        outcome.map(|()| done)
    })
}

/// Runs `edit` as one step of its own named `label`, taken back whole if it is refused.
fn step(
    world: &mut World,
    label: &str,
    edit: impl FnOnce(&mut Doc, objects::Base, &ObjectCatalog, &mut Done) -> Result<(), String>,
) -> Result<Done, String> {
    catalog(world)?;
    edits::begin(world, label);
    let done = within(world, edit);
    if done.is_err() {
        world.resource_scope(|world, mut edits: Mut<Edits>| {
            let tried = edits.doc.abort();
            let mut view = world.resource_mut::<View>();
            for at in opensacred_mapedit::doc::sectors_of(&tried) {
                if let Some(sector) = edits.doc.sector(at) {
                    view.replace(at, Arc::clone(sector));
                }
            }
        });
    }
    edits::finish(world);
    done
}

/// Places, scatters or takes away objects over `cells` within the stroke under way, as the tools
/// say: `one` places one object on the first cell unless one of its type stands there; answers
/// the objects it placed or took away.
pub fn apply(world: &mut World, cells: &[GlobalCell], one: bool) -> Result<usize, String> {
    let tools = world.resource::<Tools>().clone();
    if tools.remove {
        let slots = in_cells(world.resource::<View>(), cells, &tools.kinds);
        if slots.is_empty() {
            return Ok(0);
        }
        let count = slots.len();
        within(world, |doc, base, catalog, done| {
            objects::remove(doc, base, catalog, &slots, tools.block, done)
        })?;
        return Ok(count);
    }
    let seed = {
        let mut scatters = world.resource_mut::<Scatters>();
        scatters.0 += 1;
        scatters.0
    };
    let catalog = catalog(world)?;
    let types = chosen_types(&tools, &catalog)?;
    if one {
        let Some(&at) = cells.first() else {
            return Ok(0);
        };
        let first = types[0];
        let there = in_cells(world.resource::<View>(), &[at], &[(first.kind, 0)]);
        if !there.is_empty() {
            return Ok(0);
        }
        let done = within(world, |doc, base, _, done| {
            objects::place(doc, base, first, at, (0, 0), tools.block, done)
        })?;
        return Ok(done.objects.len());
    }
    let density = f32::from(tools.density) / 100.0;
    let done = within(world, |doc, base, _, done| {
        objects::scatter(doc, base, &types, cells, density, seed, tools.block, done);
        Ok(())
    })?;
    Ok(done.objects.len())
}

/// Takes the chosen objects away, as a step; answers its line.
pub fn take_away(world: &mut World) -> Result<String, String> {
    let chosen = world.resource::<Chosen>().0.clone();
    if chosen.is_empty() {
        return Err("no object chosen".into());
    }
    let block = world.resource::<Tools>().block;
    let done = step(world, "object_delete", |doc, base, catalog, done| {
        objects::remove(doc, base, catalog, &chosen, block, done)
    })?;
    world.resource_mut::<Chosen>().0.clear();
    Ok(told("took away", chosen.len(), &done))
}

/// Moves the chosen objects by `by` cells, or copies them there, as a step, the moved or the
/// copies chosen after; answers its line.
pub fn carry(world: &mut World, by: (i64, i64), copy: bool) -> Result<String, String> {
    let chosen = world.resource::<Chosen>().0.clone();
    if chosen.is_empty() {
        return Err("no object chosen".into());
    }
    if by == (0, 0) {
        return Ok(String::new());
    }
    let block = world.resource::<Tools>().block;
    let label = if copy { "object_copy" } else { "object_move" };
    let done = step(world, label, |doc, base, catalog, done| {
        objects::carry(doc, base, catalog, &chosen, by, copy, block, done)
    })?;
    world.resource_mut::<Chosen>().0.clone_from(&done.objects);
    Ok(told(
        if copy { "copied" } else { "moved" },
        done.objects.len(),
        &done,
    ))
}

/// What an edit of `count` objects told.
fn told(verb: &str, count: usize, done: &Done) -> String {
    let mut line = format!("{verb} {count} objects");
    if done.blocked > 0 {
        line.push_str(&format!(", blocked {} cells", done.blocked));
    }
    if done.freed > 0 {
        line.push_str(&format!(", freed {} cells", done.freed));
    }
    if done.painted > 0 {
        line.push_str(&format!(", changed the decals of {} cells", done.painted));
    }
    line
}

/// Chooses the objects of the cells from `a` to `b`, or adds them to the chosen if `add`.
pub fn choose_box(world: &mut World, a: GlobalCell, b: GlobalCell, add: bool) -> usize {
    let found = in_cells(world.resource::<View>(), &paint::rectangle(a, b), &[]);
    let mut chosen = world.resource_mut::<Chosen>();
    if !add {
        chosen.0.clear();
    }
    for slot in found {
        if !chosen.0.contains(&slot) {
            chosen.0.push(slot);
        }
    }
    chosen.0.len()
}

/// Chooses the object at `slot`, adds it to the chosen or takes it out of them if `toggle`.
pub fn choose(world: &mut World, slot: Slot, toggle: bool) {
    let mut chosen = world.resource_mut::<Chosen>();
    if toggle {
        if let Some(i) = chosen.0.iter().position(|s| *s == slot) {
            chosen.0.remove(i);
        } else {
            chosen.0.push(slot);
        }
    } else if !chosen.0.contains(&slot) {
        chosen.0 = vec![slot];
    }
}

/// Takes the type of the object at `slot` for the tools to place; answers its line.
pub fn take_type(world: &mut World, slot: Slot) -> Result<String, String> {
    let catalog = catalog(world)?;
    let object = object_at(world.resource::<View>(), slot)
        .cloned()
        .ok_or("no object there")?;
    let ty = catalog
        .of_object(&object)
        .ok_or("the tools do not place this object's type: a building's own")?;
    let mut tools = world.resource_mut::<Tools>();
    tools.kinds = vec![(ty.kind, ty.variant)];
    tools.remove = false;
    tools.tool = Tool::Brush;
    Ok(format!("took the type {}: the brush places it", ty.label()))
}

/// The inspect tool on the objects' layer: a press chooses, a drag moves the chosen or boxes
/// objects in, the release ends it.
fn inspect(world: &mut World) {
    {
        let tools = world.resource::<Tools>();
        if tools.layer != Layer::Objects || tools.tool != Tool::Select {
            return;
        }
    }
    let (pressed, held) = {
        let buttons = world.resource::<ButtonInput<MouseButton>>();
        (
            buttons.just_pressed(MouseButton::Left),
            buttons.pressed(MouseButton::Left),
        )
    };
    let shift = world
        .resource::<ButtonInput<KeyCode>>()
        .any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let hover = world.resource::<Hover>().0.clone();
    if pressed && *world.resource::<Drag>() == Drag::None {
        let Some(at) = hover.cell else {
            return;
        };
        let slot = {
            let view = world.resource::<View>();
            hover
                .object
                .as_ref()
                .and_then(|object| slot_of(view, object))
                .filter(|&slot| object_at(view, slot).is_some_and(|o| !objects::locked(o)))
        };
        let drag = match slot {
            Some(slot) => {
                choose(world, slot, shift);
                if shift {
                    Drag::None
                } else {
                    Drag::Move { from: at, to: at }
                }
            }
            None => {
                if !shift {
                    world.resource_mut::<Chosen>().0.clear();
                }
                Drag::Box {
                    from: at,
                    to: at,
                    add: shift,
                }
            }
        };
        *world.resource_mut::<Drag>() = drag;
        return;
    }
    let ended = {
        let mut drag = world.resource_mut::<Drag>();
        if let (Drag::Box { to, .. } | Drag::Move { to, .. }, Some(at)) = (&mut *drag, hover.cell) {
            *to = at;
        }
        if held {
            return;
        }
        std::mem::take(&mut *drag)
    };
    let line = match ended {
        Drag::None => return,
        Drag::Box { from, to, add } => {
            let count = choose_box(world, from, to, add);
            Ok(format!("{count} objects chosen"))
        }
        Drag::Move { from, to } => carry(world, (to.x - from.x, to.y - from.y), false),
    };
    let line = match line {
        Ok(line) | Err(line) => line,
    };
    if !line.is_empty() {
        world.resource_mut::<Told>().0 = line;
    }
}

/// Delete or Backspace takes the chosen away, Command-D copies them a cell down, Esc lets them
/// go.
fn keys(keys: Res<ButtonInput<KeyCode>>, chosen: Res<Chosen>, mut commands: Commands) {
    if chosen.0.is_empty() {
        return;
    }
    let command = keys.any_pressed([
        KeyCode::SuperLeft,
        KeyCode::SuperRight,
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
    ]);
    if keys.any_just_pressed([KeyCode::Delete, KeyCode::Backspace]) {
        commands.queue(|world: &mut World| {
            let line = take_away(world).unwrap_or_else(|e| e);
            world.resource_mut::<Told>().0 = line;
        });
    } else if command && keys.just_pressed(KeyCode::KeyD) {
        commands.queue(|world: &mut World| {
            let line = carry(world, (1, 1), true).unwrap_or_else(|e| e);
            world.resource_mut::<Told>().0 = line;
        });
    } else if keys.just_pressed(KeyCode::Escape) {
        commands.queue(|world: &mut World| world.resource_mut::<Chosen>().0.clear());
    }
}

/// While the search's box is open, the keys type into it: Enter or Esc closes it, and so does a
/// click on the world.
fn typing(
    mut search: ResMut<Search>,
    mut input: MessageReader<KeyboardInput>,
    (buttons, hover): (Res<ButtonInput<MouseButton>>, Res<Hover>),
    mut tools: ResMut<Tools>,
) {
    if !search.typing {
        input.clear();
        return;
    }
    if buttons.just_pressed(MouseButton::Left) && hover.0.cell.is_some() {
        search.typing = false;
        return;
    }
    let mut changed = false;
    for event in input.read() {
        if event.state != ButtonState::Pressed {
            continue;
        }
        match &event.logical_key {
            Key::Enter | Key::Escape => search.typing = false,
            Key::Backspace => changed |= search.text.pop().is_some(),
            _ => {
                if let Some(text) = &event.text
                    && text.chars().all(|c| !c.is_control())
                    && search.text.chars().count() < 40
                {
                    search.text.push_str(text);
                    changed = true;
                }
            }
        }
    }
    if changed {
        tools.kind_page = 0;
    }
}

/// Whether the search's box leaves the keys to the editor.
fn keys_free(search: Option<Res<Search>>) -> bool {
    search.is_none_or(|search| !search.typing)
}

/// The types the palette lists: those its search and its group find, the most used first.
pub fn listed<'a>(
    catalog: &'a ObjectCatalog,
    search: &str,
    group: Option<Group>,
) -> Vec<&'a ObjectType> {
    catalog.search(search, group)
}

/// The file of the image a type's picture is cut from, under the assets.
pub fn picture_file(shared: &Shared, picture: Picture) -> Option<std::path::PathBuf> {
    let name = match picture {
        Picture::Sprite(record) => sprite_image(record, texture::EXTENSION),
        Picture::Atlas(atlas) => shared
            .world
            .atlases
            .get(usize::try_from(atlas).ok()?)?
            .clone(),
    };
    Some(shared.assets.join("world").join(name))
}

pub struct ObjectsPlugin;

impl Plugin for ObjectsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Kinds>()
            .init_resource::<Chosen>()
            .init_resource::<Search>()
            .init_resource::<Drag>()
            .init_resource::<Scatters>()
            .hold_control(keys_free)
            .add_systems(Startup, start)
            .add_systems(
                Update,
                (
                    finish,
                    typing,
                    keys.in_set(frame::Menus),
                    inspect.in_set(frame::Control),
                )
                    .chain()
                    .run_if(in_state(AppState::Editor)),
            );
    }
}
