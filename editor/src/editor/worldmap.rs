//! The editor's world overview: the game's world map (`world_map`) with every sector of the grid
//! over it, the dungeons and the sectors beyond the map's picture marked, and a frame where the
//! editor looks; a click goes to the place under it, M or Esc closes it.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::picking::events::PointerClick;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::text::FontSize;
use bevy::window::PrimaryWindow;
use opensacred_mapedit::coords::{self, GlobalCell};

use super::camera::Look;
use super::pick::Panel;
use super::view::View;
use crate::bar::{self, UiImages};
use crate::game::{AppState, Data};
use crate::hud::Pointer;
use crate::world_map::{iso_of_pixel, pixel_of_iso, tiles};
use crate::{frame, hud};

/// The world map's pictures: eight across, 256 pixels a side, and the whole map's size.
const COLUMNS: usize = 8;
const TILE: f32 = 256.0;
const PICTURE: Vec2 = Vec2::new(2048.0, 2816.0);
/// The map's pixels a pixel of the sectors' picture spans.
const STEP: f32 = 4.0;
/// The overview's title line's height and its margins, in the interface's units.
const TITLE: f32 = 46.0;
const MARGIN: f32 = 16.0;

/// Whether the overview shows.
#[derive(Resource, Default)]
pub struct Overview {
    pub shown: bool,
}

/// What a place of the grid holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Ground,
    Dungeon,
}

/// The sectors' picture, made once: their kinds, the bounds of the grid's sectors in the map's
/// pixels, and the picture.
#[derive(Resource)]
struct Sheet {
    kinds: HashMap<(u32, u32), Kind>,
    min: Vec2,
    size: Vec2,
    image: Handle<Image>,
}

/// Where the overview's map lies: its corner in the interface's units and the units a pixel of
/// the map takes.
#[derive(Resource, Clone, Copy)]
struct Placed {
    corner: Vec2,
    scale: f32,
}

#[derive(Component)]
struct Root;
#[derive(Component)]
struct ViewFrame;
#[derive(Component)]
struct Label;

/// The map's pixel of the screen's point `iso` (the original's at zoom 1).
fn to_map(iso: (f64, f64)) -> Vec2 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a point of the map, a few thousand pixels"
    )]
    pixel_of_iso(Vec2::new(iso.0 as f32, iso.1 as f32))
}

/// The sector under the map's pixel `pixel`, with what it holds.
fn sector_at(kinds: &HashMap<(u32, u32), Kind>, pixel: Vec2) -> Option<((u32, u32), Kind)> {
    let iso = iso_of_pixel(pixel);
    let at = coords::sector_at_screen((f64::from(iso.x), f64::from(iso.y)))?;
    kinds.get(&at).map(|&kind| (at, kind))
}

/// The picture of the grid's sectors over the map's pixels `min` to `min + size`, a pixel every
/// [`STEP`] of them: the sectors beyond the map's picture and the dungeons filled, each sector's
/// edge drawn.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "the pixels of a picture a few thousand wide"
)]
fn picture(kinds: &HashMap<(u32, u32), Kind>, min: Vec2, size: Vec2) -> Image {
    let (width, height) = (
        (size.x / STEP).ceil() as usize,
        (size.y / STEP).ceil() as usize,
    );
    let place = |i: usize, j: usize| min + (Vec2::new(i as f32, j as f32) + 0.5) * STEP;
    let found: Vec<Option<((u32, u32), Kind)>> = (0..height)
        .flat_map(|j| (0..width).map(move |i| (i, j)))
        .map(|(i, j)| sector_at(kinds, place(i, j)))
        .collect();
    let mut data = vec![0u8; width * height * 4];
    for j in 0..height {
        for i in 0..width {
            let Some((at, kind)) = found[j * width + i] else {
                continue;
            };
            let other = |k: usize| found.get(k).copied().flatten().map(|(s, _)| s) != Some(at);
            let edge = (i + 1 < width && other(j * width + i + 1))
                || (j + 1 < height && other((j + 1) * width + i));
            let p = place(i, j);
            let on_picture = p.cmpge(Vec2::ZERO).all() && p.cmple(PICTURE).all();
            let rgba = match (kind, on_picture, edge) {
                (Kind::Dungeon, _, false) => [120, 80, 170, 215],
                (Kind::Dungeon, _, true) => [50, 30, 80, 230],
                (Kind::Ground, true, false) => [0, 0, 0, 0],
                (Kind::Ground, true, true) => [255, 255, 255, 50],
                (Kind::Ground, false, false) => [176, 160, 120, 215],
                (Kind::Ground, false, true) => [60, 50, 30, 230],
            };
            data[(j * width + i) * 4..][..4].copy_from_slice(&rgba);
        }
    }
    let extent = |n: usize| u32::try_from(n).unwrap_or(1);
    Image::new(
        Extent3d {
            width: extent(width),
            height: extent(height),
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        // Stored values, as the interface's images are read (`hud::image`).
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    )
}

fn make_sheet(mut commands: Commands, data: Res<Data>, mut images: ResMut<Assets<Image>>) {
    let kinds: HashMap<(u32, u32), Kind> = data
        .0
        .world
        .sectors
        .iter()
        .map(|entry| {
            let kind = if entry.dungeon {
                Kind::Dungeon
            } else {
                Kind::Ground
            };
            ((entry.x, entry.y), kind)
        })
        .collect();
    let (mut low, mut high) = (Vec2::ZERO, PICTURE);
    for &(x, y) in kinds.keys() {
        let corner = GlobalCell::middle_of((x, y));
        for (dx, dy) in [(-32, -32), (32, -32), (32, 32), (-32, 32)] {
            #[expect(clippy::cast_precision_loss, reason = "a cell of the world")]
            let iso = coords::to_screen(((corner.x + dx) as f64, (corner.y + dy) as f64));
            let pixel = to_map(iso);
            low = low.min(pixel);
            high = high.max(pixel);
        }
    }
    let (min, size) = (low - 8.0, high - low + 16.0);
    let image = images.add(picture(&kinds, min, size));
    commands.insert_resource(Sheet {
        kinds,
        min,
        size,
        image,
    });
}

/// Shows or hides the overview: M, Esc to close.
fn keys(keys: Res<ButtonInput<KeyCode>>, mut overview: ResMut<Overview>) {
    if keys.just_pressed(KeyCode::KeyM) {
        overview.shown = !overview.shown;
    } else if keys.just_pressed(KeyCode::Escape) && overview.shown {
        overview.shown = false;
    }
}

/// The interface's units of the window's logical point `pointer`.
fn units(pointer: Vec2, scale: &UiScale) -> Vec2 {
    pointer / scale.0.max(0.01)
}

/// Goes to the place under the pointer, the overview closing.
fn jump(world: &mut World) {
    let (Some(pointer), Some(placed)) = (
        world.resource::<Pointer>().0,
        world.get_resource::<Placed>().copied(),
    ) else {
        return;
    };
    let sheet = world.resource::<Sheet>();
    let pixel =
        sheet.min + (units(pointer, world.resource::<UiScale>()) - placed.corner) / placed.scale;
    let iso = iso_of_pixel(pixel);
    world.resource_mut::<Look>().at = Vec2::new(iso.x, iso.y).as_dvec2();
    world.resource_mut::<View>().moved();
    world.resource_mut::<Overview>().shown = false;
}

/// Makes the overview as it shows and takes it away as it hides.
fn show(
    mut commands: Commands,
    overview: Res<Overview>,
    (sheet, images, assets, scale): (Res<Sheet>, Res<UiImages>, Res<AssetServer>, Res<UiScale>),
    window: Single<&Window, With<PrimaryWindow>>,
    roots: Query<Entity, With<Root>>,
) {
    if !overview.is_changed() {
        return;
    }
    for root in &roots {
        commands.entity(root).despawn();
    }
    if !overview.shown {
        commands.remove_resource::<Placed>();
        return;
    }
    let screen = units(Vec2::new(window.width(), window.height()), &scale);
    let room = screen - Vec2::new(2.0 * MARGIN, TITLE + MARGIN);
    let fit = (room / sheet.size).min_element().max(0.01);
    let placed = Placed {
        corner: Vec2::new((screen.x - sheet.size.x * fit) / 2.0, TITLE),
        scale: fit,
    };
    commands.insert_resource(placed);
    let text = |content: &str, size: f32| {
        (
            Text::new(content),
            TextFont {
                font_size: FontSize::Px(size),
                ..default()
            },
            TextColor(Color::srgb(0.9, 0.9, 0.88)),
            Pickable::IGNORE,
        )
    };
    commands
        .spawn((
            Root,
            Panel,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                padding: UiRect::axes(Val::Px(MARGIN), Val::Px(10.0)),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.02, 0.03, 0.94)),
            GlobalZIndex(1000),
            Pickable::default(),
        ))
        .with_children(|root| {
            root.spawn(text(
                "World overview: click a place to go there. Purple: dungeons. M or Esc closes.",
                13.0,
            ));
            root.spawn((Label, text("", 12.0)));
            root.spawn((
                Panel,
                bar::placed(placed.corner, sheet.size * fit),
                Pickable::default(),
            ))
            .observe(|_: On<PointerClick>, mut commands: Commands| {
                commands.queue(jump);
            })
            .with_children(|map| {
                for (index, name) in tiles().iter().enumerate() {
                    let Some(file) = images.file(name) else {
                        continue;
                    };
                    let column = u16::try_from(index % COLUMNS).unwrap_or(0);
                    let row = u16::try_from(index / COLUMNS).unwrap_or(0);
                    let at = Vec2::new(f32::from(column), f32::from(row)) * TILE;
                    map.spawn((
                        ImageNode::new(hud::image(&assets, file.to_owned())),
                        bar::placed((at - sheet.min) * fit, Vec2::splat(TILE * fit)),
                        Pickable::IGNORE,
                    ));
                }
                map.spawn((
                    ImageNode::new(sheet.image.clone()),
                    bar::placed(Vec2::ZERO, sheet.size * fit),
                    Pickable::IGNORE,
                ));
                map.spawn((
                    ViewFrame,
                    Node {
                        border: UiRect::all(Val::Px(1.5)),
                        ..bar::placed(Vec2::ZERO, Vec2::ZERO)
                    },
                    BorderColor::all(Color::srgb(1.0, 0.85, 0.1)),
                    Pickable::IGNORE,
                ));
            });
        });
}

/// Keeps the frame where the editor looks and the line of what lies under the pointer.
fn follow(
    (look, sheet, placed, scale): (Res<Look>, Res<Sheet>, Option<Res<Placed>>, Res<UiScale>),
    pointer: Res<Pointer>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut frames: Query<&mut Node, With<ViewFrame>>,
    mut labels: Query<&mut Text, With<Label>>,
) {
    let Some(placed) = placed else {
        return;
    };
    let half = look.half(Vec2::new(window.width(), window.height()));
    let centre = to_map((look.at.x, look.at.y));
    let corner = to_map((look.at.x - half.x, look.at.y - half.y));
    let low = (corner - sheet.min) * placed.scale;
    let size = (centre - corner) * 2.0 * placed.scale;
    for mut node in &mut frames {
        let wanted = Node {
            border: UiRect::all(Val::Px(1.5)),
            ..bar::placed(low, size.max(Vec2::splat(3.0)))
        };
        node.set_if_neq(wanted);
    }
    let line = pointer
        .0
        .map(|pointer| sheet.min + (units(pointer, &scale) - placed.corner) / placed.scale)
        .map_or_else(String::new, |pixel| match sector_at(&sheet.kinds, pixel) {
            Some(((x, y), Kind::Dungeon)) => format!("Sector {x},{y}: a dungeon"),
            Some(((x, y), Kind::Ground)) => format!("Sector {x},{y}"),
            None => "No sector here".to_owned(),
        });
    for mut text in &mut labels {
        if text.0 != line {
            text.0.clone_from(&line);
        }
    }
}

pub struct WorldMapPlugin;

impl Plugin for WorldMapPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Overview>()
            .add_systems(Startup, make_sheet)
            .add_systems(
                Update,
                (keys.in_set(frame::Menus), show, follow)
                    .chain()
                    .run_if(in_state(AppState::Editor)),
            );
    }
}
