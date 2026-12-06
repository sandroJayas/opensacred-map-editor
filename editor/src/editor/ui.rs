//! The editor's bars and inspector: at the top its project, undo, redo and save, the world
//! overview, the overlays' switches and "Playtest here", each with its key; at the right what a
//! click chose, its cell and its object told line by line; at the bottom the cell under the
//! pointer, the zoom, what is not saved and what the last action told; and the question before
//! the window closes on changes not saved.

use std::collections::HashMap;

use bevy::picking::events::{PointerClick, PointerOut, PointerOver};
use bevy::prelude::*;
use bevy::text::FontSize;
use opensacred_mapedit::inspect;

use super::Editor;
use super::camera::Look;
use super::edits::{self, Answer, Edits};
use super::overlays::{Overlays, Tint};
use super::pick::{self, Hover, Panel, Picked, Selection};
use super::playtest::{self, Told};
use super::view::View;
use super::worldmap::Overview;
use crate::frame::{self, HoldsControl};
use crate::game::{AppState, Data};

/// The bars' text size on the 768-pixel-high screen that the interface is scaled from.
const TEXT: f32 = 11.0;
/// The inspector's width on that screen.
const INSPECTOR: f32 = 250.0;
pub(super) const BAR: Color = Color::srgba(0.07, 0.07, 0.08, 0.9);
pub(super) const BUTTON: Color = Color::srgb(0.20, 0.24, 0.32);
pub(super) const BUTTON_ON: Color = Color::srgb(0.62, 0.48, 0.12);
pub(super) const INK: Color = Color::srgb(0.92, 0.92, 0.90);
pub(super) const FAINT: Color = Color::srgb(0.62, 0.62, 0.60);

/// What a button of the top bar does.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum Action {
    Undo,
    Redo,
    Save,
    Overview,
    Grid,
    Tint(Tint),
    Roofs,
    Playtest,
}

impl Action {
    /// Its label, with its key.
    fn label(self) -> &'static str {
        match self {
            Self::Undo => "Undo",
            Self::Redo => "Redo",
            Self::Save => "Save",
            Self::Overview => "World map (M)",
            Self::Grid => "Grid (G)",
            Self::Tint(Tint::Blocked) => "Blocked (B)",
            Self::Tint(Tint::Heights) => "Heights (H)",
            Self::Tint(Tint::Ground) => "Ground (T)",
            Self::Tint(Tint::Special) => "Special (C)",
            Self::Tint(Tint::Settlement) => "Settlements",
            Self::Tint(Tint::None) => "No tint",
            Self::Roofs => "Hide roofs (R)",
            Self::Playtest => "Playtest here",
        }
    }

    /// Whether what it switches is on.
    fn on(self, overlays: &Overlays, overview: &Overview) -> bool {
        match self {
            Self::Undo | Self::Redo | Self::Save => false,
            Self::Overview => overview.shown,
            Self::Grid => overlays.grid,
            Self::Tint(tint) => overlays.tint == tint,
            Self::Roofs => !overlays.roofs,
            Self::Playtest => false,
        }
    }
}

/// Does what `action` does.
fn act(world: &mut World, action: Action) {
    match action {
        Action::Undo => {
            edits::undo(world, false);
        }
        Action::Redo => {
            edits::undo(world, true);
        }
        Action::Save => {
            // The status line tells how it went.
            let _ = edits::save(world);
        }
        Action::Overview => {
            let mut overview = world.resource_mut::<Overview>();
            overview.shown = !overview.shown;
        }
        Action::Grid => {
            let mut overlays = world.resource_mut::<Overlays>();
            overlays.grid = !overlays.grid;
        }
        Action::Tint(tint) => {
            let mut overlays = world.resource_mut::<Overlays>();
            overlays.tint = if overlays.tint == tint {
                Tint::None
            } else {
                tint
            };
        }
        Action::Roofs => {
            let mut overlays = world.resource_mut::<Overlays>();
            overlays.roofs = !overlays.roofs;
        }
        Action::Playtest => {
            // The status line tells how it went.
            let _ = playtest::here(world);
        }
    }
}

/// The types' names of the items' table, by their slots.
#[derive(Resource, Default)]
pub struct Names(HashMap<u32, String>);

impl Names {
    /// The name of the type `kind`, if the table has one.
    pub fn of(&self, kind: u32) -> Option<&str> {
        self.0.get(&kind).map(String::as_str)
    }
}

/// The status line.
#[derive(Component)]
struct Status;
/// The question before closing.
#[derive(Component)]
struct Closing;

/// A row of buttons.
fn bar_row() -> Node {
    Node {
        column_gap: Val::Px(8.0),
        ..default()
    }
}
/// The inspector and its text.
#[derive(Component)]
struct Inspector;
#[derive(Component)]
struct InspectorText;

/// A line of the bars' text.
pub(super) fn text(content: impl Into<String>, colour: Color) -> impl Bundle {
    (
        Text::new(content),
        TextFont {
            font_size: FontSize::Px(TEXT),
            ..default()
        },
        TextColor(colour),
        Pickable::IGNORE,
    )
}

fn bar() -> impl Bundle {
    (
        Panel,
        Node {
            width: Val::Percent(100.0),
            align_items: AlignItems::Center,
            column_gap: Val::Px(8.0),
            padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
            ..default()
        },
        BackgroundColor(BAR),
        Pickable::default(),
    )
}

/// Outlines a button under the pointer.
fn lit_over(over: On<PointerOver>, mut lit: Query<&mut Outline>) {
    if let Ok(mut outline) = lit.get_mut(over.entity) {
        outline.color = INK;
    }
}

/// Takes a button's outline off as the pointer leaves it.
fn lit_out(out: On<PointerOut>, mut lit: Query<&mut Outline>) {
    if let Ok(mut outline) = lit.get_mut(out.entity) {
        outline.color = Color::NONE;
    }
}

fn button(parent: &mut ChildSpawnerCommands, action: Action) {
    parent
        .spawn((
            action,
            Panel,
            Node {
                padding: UiRect::axes(Val::Px(7.0), Val::Px(2.0)),
                ..default()
            },
            BackgroundColor(BUTTON),
            Outline::new(Val::Px(1.0), Val::ZERO, Color::NONE),
            Pickable::default(),
        ))
        .with_child(text(action.label(), INK))
        .observe(lit_over)
        .observe(lit_out)
        .observe(move |_: On<PointerClick>, mut commands: Commands| {
            commands.queue(move |world: &mut World| act(world, action));
        });
}

fn spawn(mut commands: Commands, editor: Res<Editor>, data: Res<Data>) {
    let names = data
        .0
        .tables
        .items()
        .map(|items| {
            items
                .iter()
                .map(|item| (item.slot, item.name.clone()))
                .collect()
        })
        .unwrap_or_default();
    commands.insert_resource(Names(names));
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            },
            GlobalZIndex(500),
            Pickable::IGNORE,
        ))
        .with_children(|root| {
            root.spawn(bar()).with_children(|top| {
                top.spawn(text(format!("Map editor: {}", editor.project.name()), INK));
                for action in [
                    Action::Undo,
                    Action::Redo,
                    Action::Save,
                    Action::Overview,
                    Action::Grid,
                    Action::Tint(Tint::Blocked),
                    Action::Tint(Tint::Heights),
                    Action::Tint(Tint::Ground),
                    Action::Tint(Tint::Special),
                    Action::Roofs,
                    Action::Playtest,
                ] {
                    button(top, action);
                }
            });
            root.spawn(bar()).with_child((Status, text("", INK)));
        });
    commands
        .spawn((
            Closing,
            Panel,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.5)),
            GlobalZIndex(900),
            Visibility::Hidden,
            Pickable::default(),
        ))
        .with_children(|screen| {
            screen
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(10.0),
                        padding: UiRect::all(Val::Px(14.0)),
                        ..default()
                    },
                    BackgroundColor(BAR),
                ))
                .with_children(|dialog| {
                    dialog.spawn(text("Save the changes to the map before closing?", INK));
                    dialog.spawn(bar_row()).with_children(|line| {
                        for (answer, label) in [
                            (Answer::Save, "Save"),
                            (Answer::Discard, "Don't save"),
                            (Answer::Cancel, "Cancel"),
                        ] {
                            line.spawn((
                                Panel,
                                Node {
                                    padding: UiRect::axes(Val::Px(9.0), Val::Px(3.0)),
                                    ..default()
                                },
                                BackgroundColor(BUTTON),
                                Outline::new(Val::Px(1.0), Val::ZERO, Color::NONE),
                                Pickable::default(),
                            ))
                            .with_child(text(label, INK))
                            .observe(lit_over)
                            .observe(lit_out)
                            .observe(
                                move |_: On<PointerClick>, mut commands: Commands| {
                                    commands.queue(move |world: &mut World| {
                                        edits::answer(world, answer);
                                    });
                                },
                            );
                        }
                    });
                });
        });
    commands
        .spawn((
            Inspector,
            Panel,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(30.0),
                right: Val::Px(0.0),
                width: Val::Px(INSPECTOR),
                padding: UiRect::all(Val::Px(8.0)),
                ..default()
            },
            BackgroundColor(BAR),
            GlobalZIndex(500),
            Visibility::Hidden,
            Pickable::default(),
        ))
        .with_child((InspectorText, text("", INK)));
}

/// Switches the overlays by their keys.
fn keys(keys: Res<ButtonInput<KeyCode>>, mut commands: Commands) {
    let pressed = [
        (KeyCode::KeyG, Action::Grid),
        (KeyCode::KeyB, Action::Tint(Tint::Blocked)),
        (KeyCode::KeyH, Action::Tint(Tint::Heights)),
        (KeyCode::KeyT, Action::Tint(Tint::Ground)),
        (KeyCode::KeyC, Action::Tint(Tint::Special)),
        (KeyCode::KeyR, Action::Roofs),
    ];
    for (key, action) in pressed {
        if keys.just_pressed(key) {
            commands.queue(move |world: &mut World| act(world, action));
        }
    }
}

/// Lights the buttons of what is on.
fn buttons(
    (overlays, overview): (Res<Overlays>, Res<Overview>),
    mut buttons: Query<(&Action, &mut BackgroundColor)>,
) {
    for (&action, mut colour) in &mut buttons {
        colour.set_if_neq(BackgroundColor(if action.on(&overlays, &overview) {
            BUTTON_ON
        } else {
            BUTTON
        }));
    }
}

/// What `picked` is, told line by line: its cell, then its object.
pub fn describe(picked: &Picked, view: &View, names: &Names) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(cell) = picked.cell {
        let sector = cell
            .sector()
            .map_or_else(String::new, |(x, y)| format!(", sector {x},{y}"));
        lines.push(format!("Cell {},{}{sector}", cell.x, cell.y));
        if let Some(data) = view.cell(cell) {
            lines.extend(
                inspect::describe_cell(data)
                    .into_iter()
                    .map(|line| format!("  {line}")),
            );
        }
    }
    if let Some(object) = picked.object.as_ref().and_then(|object| object.get(view)) {
        lines.extend(
            inspect::describe_object(object, names.of(object.kind))
                .into_iter()
                .enumerate()
                .map(|(k, line)| if k == 0 { line } else { format!("  {line}") }),
        );
    }
    lines
}

fn inspector(
    (selection, view, names): (Res<Selection>, Res<View>, Res<Names>),
    mut panels: Query<&mut Visibility, With<Inspector>>,
    mut texts: Query<&mut Text, With<InspectorText>>,
) {
    let lines = describe(&selection.0, &view, &names);
    for mut visibility in &mut panels {
        visibility.set_if_neq(if lines.is_empty() {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        });
    }
    let content = lines.join("\n");
    for mut text in &mut texts {
        if text.0 != content {
            text.0.clone_from(&content);
        }
    }
}

/// The cell under the pointer in a few words.
fn hovered(hover: &Hover, view: &View) -> String {
    let Some(cell) = hover.0.cell else {
        return "Over no cell".to_owned();
    };
    let place = cell
        .sector()
        .map_or_else(String::new, |(x, y)| format!(", sector {x},{y}"));
    let ground = view.cell(cell).map_or_else(String::new, |data| {
        let way = if inspect::walkable(data) {
            "walkable"
        } else {
            "blocked"
        };
        format!(
            ": {}, {way}",
            inspect::NATURES[usize::from(inspect::nature(data))]
        )
    });
    format!("Cell {},{}{place}{ground}", cell.x, cell.y)
}

/// Shows the question before closing while it is up.
fn closing(edits: Res<Edits>, mut dialogs: Query<&mut Visibility, With<Closing>>) {
    for mut visibility in &mut dialogs {
        visibility.set_if_neq(if edits.closing {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

fn status(
    (look, view, told, hover): (Res<Look>, Res<View>, Res<Told>, Res<Hover>),
    edits: Res<Edits>,
    mut lines: Query<&mut Text, With<Status>>,
) {
    let mut line = hovered(&hover, &view);
    let unsaved = edits.doc.dirty().len();
    if unsaved > 0 {
        let sectors = if unsaved == 1 { "sector" } else { "sectors" };
        line += &format!("  |  {unsaved} {sectors} not saved");
    }
    let drawn = view.shown();
    let sectors = if drawn == 1 { "sector" } else { "sectors" };
    line += &format!("  |  zoom {:.2}  |  {drawn} {sectors} drawn", look.zoom);
    if view.coming() > 0 {
        line += &format!(", {} loading", view.coming());
    }
    if view.failed() > 0 {
        line += &format!(", {} failed (see the log)", view.failed());
    }
    if !told.0.is_empty() {
        line += "  |  ";
        line += &told.0;
    }
    for mut text in &mut lines {
        if text.0 != line {
            text.0.clone_from(&line);
        }
    }
}

pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Names>()
            .hold_clicks(pick::off_panels)
            .add_systems(Startup, spawn)
            .add_systems(
                Update,
                (
                    keys.in_set(frame::Menus),
                    buttons,
                    inspector,
                    status,
                    closing,
                )
                    .run_if(in_state(AppState::Editor)),
            );
    }
}
