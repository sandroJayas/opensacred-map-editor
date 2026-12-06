//! The map's edits in the editor: the edit document (`opensacred_mapedit::doc`) as a resource,
//! read from the project's shared working state as the editor opens (`workspace`: the unsaved
//! sectors and the history, which an agent's tools may have left); the tools' gestures, painted
//! cells or the land's new cells with the objects on them lifted as their ground rises (`put`),
//! each a step whose sectors are kept as unsaved files and whose line goes into the journal as it
//! ends;
//! undo, redo, saving and reverting through the shared operations (`agent::run`); and the
//! question before the window closes on changes not saved.

use std::sync::Arc;

use bevy::prelude::*;
use bevy::window::{PrimaryWindow, WindowCloseRequested};
use opensacred_data::world::Cell;
use opensacred_mapedit::coords::GlobalCell;
use opensacred_mapedit::doc::{At, Doc, YOU};
use opensacred_mapedit::history::{self, Entry};
use opensacred_mapedit::paint::Paint;
use opensacred_mapedit::workspace;
use serde_json::{Value, json};

use super::Editor;
use super::agent;
use super::playtest::Told;
use super::view::View;
use crate::frame;
use crate::game::{AppState, Data};

/// The map's edits.
#[derive(Resource, Default)]
pub struct Edits {
    pub doc: Doc,
    /// The label of the gesture under way.
    label: String,
    /// Whether the question before closing is up.
    pub closing: bool,
}

/// Shows the edited data of `sectors` in the view.
fn show(doc: &Doc, view: &mut View, sectors: &[At]) {
    for &at in sectors {
        if let Some(sector) = doc.sector(at) {
            view.replace(at, Arc::clone(sector));
        }
    }
}

/// Paints `cells` with `paint` within the gesture under way, among the sectors shown, the view
/// showing the sectors changed; answers the cells changed.
pub fn paint(edits: &mut Edits, view: &mut View, paint: &Paint, cells: &[GlobalCell]) -> usize {
    let mut touched: Vec<At> = Vec::new();
    let mut changed = 0;
    for &cell in cells {
        let painted = edits.doc.paint(
            cell,
            |at| view.sector(at).cloned(),
            |data| paint.apply(cell, data),
        );
        if painted {
            changed += 1;
            if let Some(at) = cell.sector()
                && !touched.contains(&at)
            {
                touched.push(at);
            }
        }
    }
    show(&edits.doc, view, &touched);
    changed
}

/// Sets each cell of `changed` to its new data within the gesture under way, among the sectors
/// shown, the objects on a cell whose ground rose or sank lifted with it, the view showing the
/// sectors changed; answers the cells changed.
pub fn put(edits: &mut Edits, view: &mut View, changed: Vec<(GlobalCell, Cell)>) -> usize {
    let mut touched: Vec<At> = changed
        .iter()
        .filter_map(|(cell, _)| cell.sector())
        .collect();
    touched.sort_unstable();
    touched.dedup();
    let (count, _) = opensacred_mapedit::objects::put_land(
        &mut edits.doc,
        &|at| view.sector(at).cloned(),
        changed,
    );
    show(&edits.doc, view, &touched);
    count
}

/// Tells `line` on the status line, and the log.
fn tell(world: &mut World, line: impl Into<String>) -> String {
    let line = line.into();
    info!("editor: {line}");
    world.resource_mut::<Told>().0.clone_from(&line);
    line
}

/// Starts a gesture of the editor's own tool `label`.
pub fn begin(world: &mut World, label: &str) {
    let mut edits = world.resource_mut::<Edits>();
    edits.label = label.to_owned();
    if let Err(e) = edits.doc.begin_as(label, YOU) {
        let line = format!("the history did not keep the last step: {e:#}");
        tell(world, line);
    }
}

/// Ends the gesture under way: a step to undo if it changed anything, its sectors kept as unsaved
/// files and its line in the journal.
pub fn finish(world: &mut World) {
    let (changes, areas, sectors, label) = {
        let edits = world.resource::<Edits>();
        let changes = edits
            .doc
            .pending()
            .iter()
            .filter(|c| c.before != c.after)
            .count();
        let areas = edits
            .doc
            .pending_areas()
            .iter()
            .filter(|a| a.before != a.after)
            .count();
        (
            changes,
            areas,
            edits.doc.pending_sectors(),
            edits.label.clone(),
        )
    };
    let ended = world.resource_mut::<Edits>().doc.end();
    match ended {
        Ok(false) => return,
        Ok(true) => {}
        Err(e) => {
            tell(world, format!("the history did not keep the step: {e:#}"));
        }
    }
    let shared = Arc::clone(&world.resource::<Data>().0);
    let project = world.resource::<Editor>().project.clone();
    let kept = workspace::store(
        &project,
        &world.resource::<Edits>().doc,
        &shared.world,
        &sectors,
    );
    if let Err(e) = kept {
        tell(world, format!("the change is not kept on disk: {e:#}"));
    }
    let layer = world.resource::<super::tools::Tools>().layer;
    let told = if label == "paste" {
        format!("pasted onto {} areas", sectors.len())
    } else if areas > 0 {
        format!("changed the liquids of {areas} areas")
    } else if layer == super::tools::Layer::Objects || label.starts_with("object_") {
        format!("changed the objects of {} areas", sectors.len())
    } else if layer.shapes_land() {
        format!("changed {changes} cells")
    } else {
        format!("painted {changes} cells")
    };
    let _ = history::record(
        &project.history(),
        &Entry {
            time: history::now(),
            author: YOU.to_owned(),
            op: label,
            told,
            request: None,
        },
    );
}

/// Runs one of the shared operations as `you`, telling how it went.
fn operation(world: &mut World, request: Value) -> Result<Value, String> {
    let reply = agent::run(world, &request, YOU).map(|reply| reply.value);
    if let Err(e) = &reply {
        tell(world, e.clone());
    }
    reply
}

/// Undoes the last step, or redoes the last undone, whoever made it.
pub fn undo(world: &mut World, redo: bool) -> String {
    let op = if redo { "redo" } else { "undo" };
    match operation(world, json!({ "op": op })) {
        Ok(value) if value["done"] == json!(false) => tell(world, format!("nothing to {op}")),
        Ok(value) => {
            let who = value["author"].as_str().unwrap_or(YOU);
            let whose = if who == YOU {
                String::new()
            } else {
                format!(" ({who}'s)")
            };
            let left = if redo { &value["redo"] } else { &value["undo"] };
            tell(world, format!("{op}ne{whose}, {left} more"))
        }
        Err(e) => e,
    }
}

/// Saves the sectors changed into the project's layer, where the game reads them.
pub fn save(world: &mut World) -> Result<String, String> {
    if !world.resource::<Edits>().doc.unsaved() {
        return Ok(tell(world, "nothing to save"));
    }
    let value = operation(world, json!({"op": "save"}))?;
    let count = value["saved"].as_array().map_or(0, Vec::len);
    let areas = if count == 1 { "area" } else { "areas" };
    let life = if value["life_saved"] == json!(true) {
        " and the map's life"
    } else {
        ""
    };
    Ok(tell(world, format!("saved {count} {areas}{life}")))
}

/// Drops every change not saved and the history; the sectors changed are read again.
pub fn revert(world: &mut World) -> String {
    match operation(world, json!({"op": "revert", "confirm": true})) {
        Ok(value) => {
            let count = value["reverted"].as_array().map_or(0, Vec::len);
            tell(
                world,
                format!("dropped the changes not saved of {count} areas"),
            )
        }
        Err(e) => e,
    }
}

/// Reads the project's unsaved changes and history, which the last session or an agent's tools
/// left.
fn load(world: &mut World) {
    let project = world.resource::<Editor>().project.clone();
    match workspace::load(&project) {
        Ok(doc) => {
            let unsaved = doc.dirty().len();
            world.resource_mut::<View>().know(&doc);
            world.resource_mut::<Edits>().doc = doc;
            if unsaved > 0 {
                tell(
                    world,
                    format!("{unsaved} areas have changes not saved yet: save them, or revert"),
                );
            }
        }
        Err(e) => {
            error!("editor: reading the project's edits: {e:#}");
            tell(
                world,
                format!("the project's unsaved changes did not read: {e:#}"),
            );
        }
    }
}

/// Whether Command or Control is held.
fn command_held(keys: &ButtonInput<KeyCode>) -> bool {
    keys.any_pressed([
        KeyCode::SuperLeft,
        KeyCode::SuperRight,
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
    ])
}

/// Command-Z undoes, Shift-Command-Z or Command-Y redoes, Command-S saves.
fn keys(keys: Res<ButtonInput<KeyCode>>, mut commands: Commands) {
    if !command_held(&keys) {
        return;
    }
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    if keys.just_pressed(KeyCode::KeyZ) {
        commands.queue(move |world: &mut World| {
            undo(world, shift);
        });
    } else if keys.just_pressed(KeyCode::KeyY) {
        commands.queue(|world: &mut World| {
            undo(world, true);
        });
    } else if keys.just_pressed(KeyCode::KeyS) {
        commands.queue(|world: &mut World| {
            let _ = save(world);
        });
    }
}

/// What the question before closing answers.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer {
    Save,
    Discard,
    Cancel,
}

/// Answers the question before closing.
pub fn answer(world: &mut World, answer: Answer) {
    match answer {
        Answer::Save => {
            if save(world).is_ok() {
                crate::command::quit(world);
            }
        }
        Answer::Discard => {
            revert(world);
            crate::command::quit(world);
        }
        Answer::Cancel => {}
    }
    world.resource_mut::<Edits>().closing = false;
}

/// Closes the editor at once with nothing to save, else asks first; answers which.
pub fn close_asked(world: &mut World) -> String {
    let mut edits = world.resource_mut::<Edits>();
    if edits.doc.unsaved() {
        edits.closing = true;
        "asking whether to save first".to_owned()
    } else {
        crate::command::quit(world);
        "closing".to_owned()
    }
}

/// Closes the window at once with nothing to save, else asks first.
fn close(mut requests: MessageReader<WindowCloseRequested>, mut commands: Commands) {
    if requests.read().count() > 0 {
        commands.queue(|world: &mut World| {
            close_asked(world);
        });
    }
}

/// The window's title, marked while there is something to save.
fn title(
    (editor, edits): (Res<Editor>, Res<Edits>),
    mut window: Single<&mut Window, With<PrimaryWindow>>,
) {
    let mark = if edits.doc.unsaved() {
        " (not saved)"
    } else {
        ""
    };
    let wanted = format!("OpenSacred Map Editor: {}{mark}", editor.project.name());
    if window.title != wanted {
        window.title = wanted;
    }
}

pub struct EditsPlugin;

impl Plugin for EditsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Edits>()
            .add_systems(Startup, load.after(super::view::index))
            .add_systems(
                Update,
                (keys.in_set(frame::Menus), close, title).run_if(in_state(AppState::Editor)),
            );
    }
}
