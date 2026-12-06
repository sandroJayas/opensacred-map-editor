//! What the editor's pointer is over and what it has chosen: the cell whose drawn diamond holds it,
//! its height taken into account, and the static object of the smallest picture under it
//! (`opensacred_mapedit::coords::pick_cell`, `inspect::pick_object`); a left click of the inspect
//! tool chooses them, Esc lets them go.

use bevy::picking::hover::HoverMap;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use opensacred_data::world::StaticObject;
use opensacred_mapedit::coords::{self, GlobalCell};
use opensacred_mapedit::inspect;

use super::camera::Look;
use super::tools::{Tool, Tools};
use super::view::View;
use crate::frame;
use crate::game::{AppState, Data};
use crate::hud::Pointer;

/// A node of the editor's own interface, over which the pointer is not over the world.
#[derive(Component)]
pub struct Panel;

/// A static object of a sector spawned: its sector and its path among the sector's statics and
/// their children (`inspect::object_at`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectRef {
    pub sector: (u32, u32),
    pub path: Vec<usize>,
}

impl ObjectRef {
    /// The object, while its sector is spawned.
    pub fn get<'a>(&self, view: &'a View) -> Option<&'a StaticObject> {
        inspect::object_at(&view.sector(self.sector)?.statics, &self.path)
    }
}

/// A cell and an object of the world, either or both, and the cell of the grid on the ground's
/// level there, an area's or not.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picked {
    pub cell: Option<GlobalCell>,
    pub object: Option<ObjectRef>,
    pub ground: Option<GlobalCell>,
}

/// What the pointer is over.
#[derive(Resource, Clone, Debug, Default, PartialEq, Eq)]
pub struct Hover(pub Picked);

/// What a click chose.
#[derive(Resource, Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection(pub Picked);

/// Whether the pointer is off the editor's panels.
pub fn off_panels(hovered: Option<Res<HoverMap>>, panels: Query<(), With<Panel>>) -> bool {
    !hovered.is_some_and(|hovered| {
        hovered
            .values()
            .flat_map(|hits| hits.keys())
            .any(|&entity| panels.contains(entity))
    })
}

/// What lies under the screen's point `at` at zoom 1 among the sectors spawned.
pub fn under(view: &View, data: &Data, at: (f64, f64)) -> Picked {
    let cell = coords::pick_cell(at, |cell| view.cell(cell).map(|cell| cell.heights));
    let object = view
        .sectors()
        .filter_map(|(&sector, data_of)| {
            inspect::pick_object(&data_of.statics, &data.0.sprites, at)
                .map(|(path, area)| (ObjectRef { sector, path }, area))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(object, _)| object);
    let ground = coords::pick_cell(at, |cell| cell.sector().map(|_| [0; 4]));
    Picked {
        cell,
        object,
        ground,
    }
}

fn hover(
    mut hover: ResMut<Hover>,
    (look, view, data, pointer): (Res<Look>, Res<View>, Res<Data>, Res<Pointer>),
    window: Single<&Window, With<PrimaryWindow>>,
    over: (Option<Res<HoverMap>>, Query<(), With<Panel>>),
) {
    let picked = match pointer.0 {
        Some(pointer) if off_panels(over.0, over.1) => {
            let at = look.under(pointer, Vec2::new(window.width(), window.height()));
            under(&view, &data, (at.x, at.y))
        }
        _ => Picked::default(),
    };
    hover.set_if_neq(Hover(picked));
}

/// Chooses what the pointer is over, at a left click of the inspect tool on the world.
fn select(
    buttons: Res<ButtonInput<MouseButton>>,
    (hover, tools): (Res<Hover>, Res<Tools>),
    mut selection: ResMut<Selection>,
) {
    if buttons.just_pressed(MouseButton::Left) && tools.tool == Tool::Select {
        selection.set_if_neq(Selection(hover.0.clone()));
    }
}

/// Lets the choice go at Esc, wherever the pointer is.
fn let_go(keys: Res<ButtonInput<KeyCode>>, mut selection: ResMut<Selection>) {
    if keys.just_pressed(KeyCode::Escape) {
        selection.set_if_neq(Selection::default());
    }
}

pub struct PickPlugin;

impl Plugin for PickPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Hover>()
            .init_resource::<Selection>()
            .add_systems(
                Update,
                (
                    hover,
                    select.in_set(frame::Control),
                    let_go.in_set(frame::Menus),
                )
                    .chain()
                    .run_if(in_state(AppState::Editor)),
            );
    }
}
