//! Copying, pasting and stamps in the editor (`opensacred_mapedit::pieces`): the stamps' layer's
//! rectangle copies the cells from where the button went down to where it came up, with their
//! objects and the buildings wholly in it, into the clipboard; a click of its brush lays the
//! clipboard with its top corner on the cell clicked, the parts chosen (the ground, the heights,
//! the light, the ways, the objects), as one step to undo. The clipboard is kept as a stamp of
//! the project under a name typed into the palette, a stamp taken back into the clipboard from
//! the palette's list, and one taken away by two clicks of its cross.

use std::sync::Arc;

use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use opensacred_data::world::Sector;
use opensacred_mapedit::coords::GlobalCell;
use opensacred_mapedit::doc::{At, YOU};
use opensacred_mapedit::history::{self, Entry};
use opensacred_mapedit::pieces::{self, Parts, Pasted, Piece, StampInfo};

use super::Editor;
use super::edits::{self, Edits};
use super::pick::Hover;
use super::tools::{Tool, Tools};
use super::view::{self, View};
use crate::frame::{self, HoldsControl};
use crate::game::{AppState, Data};

/// The clipboard, what a paste lays of it, and the project's stamps.
#[derive(Resource, Default)]
pub struct Clipboard {
    pub piece: Option<Arc<Piece>>,
    /// Where it came from: the cells copied, or the stamp taken.
    pub from: String,
    pub parts: Parts,
    /// Whether the palette's box takes the keys for a stamp's name, and the name typed.
    pub naming: bool,
    pub name: String,
    /// The project's stamps, as the palette lists them.
    pub stamps: Vec<StampInfo>,
    /// Whether the list is read since the stamps last changed.
    listed: bool,
    /// The stamp whose cross was clicked once, to be taken away at the second.
    pub armed: Option<String>,
}

/// What the palette tells of the clipboard: its size, its objects and its buildings.
pub fn held(clipboard: &Clipboard) -> Option<([u32; 2], usize, usize)> {
    clipboard
        .piece
        .as_ref()
        .map(|piece| (piece.size, piece.objects.len(), piece.buildings.len()))
}

/// Sector `at` as the editor shows it, else as the files have it.
fn base(world: &World) -> impl Fn(At) -> Option<Arc<Sector>> + '_ {
    let view = world.resource::<View>();
    let shared = &world.resource::<Data>().0;
    move |at| {
        view.sector(at)
            .cloned()
            .or_else(|| view::read(shared, at).ok().flatten().map(Arc::new))
    }
}

/// The line that tells a piece.
fn told(piece: &Piece) -> String {
    format!(
        "{} x {} cells, {} objects, {} buildings",
        piece.size[0],
        piece.size[1],
        piece.objects.len(),
        piece.buildings.len()
    )
}

/// Copies the cells from `a` to `b`, with their objects and the buildings wholly among them,
/// into the clipboard.
pub fn copy(world: &mut World, a: GlobalCell, b: GlobalCell) -> Result<String, String> {
    let piece = {
        let doc = &world.resource::<Edits>().doc;
        pieces::cut(doc, &base(world), a, b, true, true)?
    };
    let line = format!("copied {}: the brush (P) pastes it", told(&piece));
    let mut clipboard = world.resource_mut::<Clipboard>();
    clipboard.from = format!("cells {},{} to {},{}", a.x, a.y, b.x, b.y);
    clipboard.piece = Some(Arc::new(piece));
    Ok(line)
}

/// Lays the clipboard with its top corner on `at`, its parts chosen, as one step.
pub fn paste(world: &mut World, at: GlobalCell) -> Result<String, String> {
    let (piece, parts) = {
        let clipboard = world.resource::<Clipboard>();
        let piece = clipboard.piece.clone().ok_or(
            "nothing to paste: drag the rectangle (U) over cells to copy them, or take a stamp",
        )?;
        (piece, clipboard.parts)
    };
    let catalog = super::objects::catalog(world)?;
    edits::begin(world, "paste");
    let laid = world.resource_scope(|world, mut edits: Mut<Edits>| {
        let mut done = Pasted::default();
        pieces::paste(
            &mut edits.doc,
            &base(world),
            &catalog,
            &piece,
            at,
            parts,
            &mut done,
        )
        .map(|()| (done, edits.doc.pending_sectors()))
    });
    let shown = laid.as_ref().map(|(_, sectors)| sectors.clone());
    if let Ok(sectors) = shown {
        world.resource_scope(|world, mut view: Mut<View>| {
            let doc = &world.resource::<Edits>().doc;
            for at in sectors {
                if let Some(sector) = doc.sector(at) {
                    view.replace(at, Arc::clone(sector));
                }
            }
        });
    }
    edits::finish(world);
    let (done, sectors) = laid?;
    let mut line = format!(
        "pasted {} cells, {} objects, {} buildings onto {} areas",
        done.cells,
        done.objects,
        done.buildings,
        sectors.len()
    );
    if done.replaced > 0 {
        line.push_str(&format!(", in place of {} objects", done.replaced));
    }
    Ok(line)
}

/// Does what `tool` does with the clipboard at a click on the cell `at`; answers its line.
pub fn click(
    world: &mut World,
    tool: Tool,
    at: GlobalCell,
    to: Option<GlobalCell>,
) -> Result<String, String> {
    match tool {
        Tool::Select => Ok(String::new()),
        Tool::Rectangle => copy(world, at, to.unwrap_or(at)),
        Tool::Brush => paste(world, at),
        Tool::Fill | Tool::Pick => {
            Err("stamps: the rectangle (U) copies, the brush (P) pastes".to_owned())
        }
    }
}

/// Records `told` of `op` in the journal, as `you`.
fn journal(world: &World, op: &str, told: &str) {
    let project = &world.resource::<Editor>().project;
    let _ = history::record(
        &project.history(),
        &Entry {
            time: history::now(),
            author: YOU.to_owned(),
            op: op.to_owned(),
            told: told.to_owned(),
            request: None,
        },
    );
}

/// Keeps the clipboard as the project's stamp `name`, in place of one of that name if `replace`.
pub fn save(world: &mut World, name: &str, replace: bool) -> Result<String, String> {
    let piece = world
        .resource::<Clipboard>()
        .piece
        .clone()
        .ok_or("nothing copied to keep: drag the rectangle (U) over cells first")?;
    let project = world.resource::<Editor>().project.clone();
    pieces::save_stamp(&project, name, &piece, replace).map_err(|e| format!("{e:#}"))?;
    let line = format!("kept stamp {:?}: {}", name.trim(), told(&piece));
    journal(world, "stamp_save", &line);
    let mut clipboard = world.resource_mut::<Clipboard>();
    clipboard.listed = false;
    clipboard.from = format!("stamp {:?}", name.trim());
    Ok(line)
}

/// Takes the project's stamp `name` into the clipboard.
pub fn take(world: &mut World, name: &str) -> Result<String, String> {
    let project = world.resource::<Editor>().project.clone();
    let piece = pieces::load_stamp(&project, name).map_err(|e| format!("{e:#}"))?;
    let line = format!(
        "took stamp {:?}, {}: the brush (P) pastes it",
        name.trim(),
        told(&piece)
    );
    {
        let mut clipboard = world.resource_mut::<Clipboard>();
        clipboard.from = format!("stamp {:?}", name.trim());
        clipboard.piece = Some(Arc::new(piece));
    }
    let mut tools = world.resource_mut::<Tools>();
    if tools.tool != Tool::Brush {
        tools.tool = Tool::Brush;
    }
    Ok(line)
}

/// Takes the project's stamp `name` away.
pub fn delete(world: &mut World, name: &str) -> Result<String, String> {
    let project = world.resource::<Editor>().project.clone();
    pieces::delete_stamp(&project, name).map_err(|e| format!("{e:#}"))?;
    let line = format!("took stamp {:?} away", name.trim());
    journal(world, "stamp_delete", &line);
    let mut clipboard = world.resource_mut::<Clipboard>();
    clipboard.listed = false;
    clipboard.armed = None;
    Ok(line)
}

/// The project's stamps, read again.
pub fn list(world: &mut World) -> Result<Vec<StampInfo>, String> {
    let project = world.resource::<Editor>().project.clone();
    let stamps = pieces::list_stamps(&project).map_err(|e| format!("{e:#}"))?;
    let mut clipboard = world.resource_mut::<Clipboard>();
    clipboard.stamps.clone_from(&stamps);
    clipboard.listed = true;
    Ok(stamps)
}

/// Reads the stamps' list for the palette when it is not read.
fn listing(world: &mut World) {
    if !world.resource::<Clipboard>().listed
        && let Err(e) = list(world)
    {
        warn!("editor: the stamps did not read: {e}");
        world.resource_mut::<Clipboard>().listed = true;
    }
}

/// Types a stamp's name into the palette's box while it takes the keys; Enter keeps the
/// clipboard under it, Esc lets it go.
fn naming(
    mut clipboard: ResMut<Clipboard>,
    mut input: MessageReader<KeyboardInput>,
    (buttons, hover): (Res<ButtonInput<MouseButton>>, Res<Hover>),
    mut commands: Commands,
) {
    if !clipboard.naming {
        input.clear();
        return;
    }
    if buttons.just_pressed(MouseButton::Left) && hover.0.cell.is_some() {
        clipboard.naming = false;
        return;
    }
    for event in input.read() {
        if event.state != ButtonState::Pressed {
            continue;
        }
        match &event.logical_key {
            Key::Escape => clipboard.naming = false,
            Key::Enter => {
                clipboard.naming = false;
                let name = clipboard.name.clone();
                commands.queue(move |world: &mut World| {
                    let line = save(world, &name, false).unwrap_or_else(|e| e);
                    world.resource_mut::<super::playtest::Told>().0 = line;
                });
            }
            Key::Backspace => {
                clipboard.name.pop();
            }
            _ => {
                if let Some(text) = &event.text
                    && text.chars().all(|c| !c.is_control())
                    && clipboard.name.chars().count() < 40
                {
                    clipboard.name.push_str(text);
                }
            }
        }
    }
}

/// Whether the name's box leaves the keys to the editor.
fn keys_free(clipboard: Option<Res<Clipboard>>) -> bool {
    clipboard.is_none_or(|clipboard| !clipboard.naming)
}

pub struct StampsPlugin;

impl Plugin for StampsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Clipboard>()
            .hold_control(keys_free)
            .add_systems(
                Update,
                (listing, naming.before(frame::Menus)).run_if(in_state(AppState::Editor)),
            );
    }
}
