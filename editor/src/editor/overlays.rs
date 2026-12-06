//! The editor's overlays over the world: the cells' grid with the sectors' borders; a tint of the
//! cells by what blocks them, their heights, their ground, what their ground's code does or a
//! settlement's ground; the cell under the pointer, the cells a tool would paint and the one
//! chosen outlined, and on the objects' layer the cells of the objects chosen, of the one under
//! the pointer and of where a drag takes them; and the buildings' roofs shown or taken off. A sector's overlays are made
//! again when it changes. The overlays are meshes on the cells' corners, raised by their heights, moved toward the
//! camera, which an orthographic view shows where they were, so that they lie over the ground and
//! the water; the sprites, ordered by their own shader, stand over them.

use std::collections::{HashMap, HashSet};

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use clap::ValueEnum;
use opensacred_data::world::{Cell, SIDE, Sector};
use opensacred_mapedit::coords::GlobalCell;
use opensacred_mapedit::inspect;

use super::areas::Areas;
use super::edits::Edits;
use super::life::{Lives, Types};
use super::objects::{self, Chosen, Drag};
use super::pick::{Hover, ObjectRef, Selection};
use super::stamps::{self, Clipboard};
use super::tools::{self, Gesture, Layer, Tool, Tools};
use super::view::View;
use crate::buildings::{self, INSIDE, OUTSIDE};
use crate::game::AppState;
use crate::iso;

/// How far toward the camera the overlays lie: in front of the ground and the water, within the
/// camera's range (`iso::projection`, which sees from half its distance).
const LIFT: f32 = 7_000.0;
/// The outlines a little in front of the overlays.
const OUTLINE_LIFT: f32 = 7_100.0;

/// What the cells are tinted by.
#[derive(ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tint {
    #[default]
    None,
    /// The cells that block the way red, the doors yellow.
    Blocked,
    /// The cells by their height, blue below the ground's level and red above.
    Heights,
    /// The cells by their ground's nature.
    Ground,
    /// The cells whose ground's code does something: teleports, stairs, entrances and exits.
    Special,
    /// The cells of a settlement's ground.
    Settlement,
}

impl Tint {
    /// Its name in the editor's bars.
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Blocked => "blocked",
            Self::Heights => "heights",
            Self::Ground => "ground",
            Self::Special => "special cells",
            Self::Settlement => "settlements",
        }
    }
}

/// What the overlays show.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Overlays {
    pub tint: Tint,
    pub grid: bool,
    pub roofs: bool,
}

impl Default for Overlays {
    fn default() -> Self {
        Self {
            tint: Tint::None,
            grid: false,
            roofs: true,
        }
    }
}

/// The overlays' material: their vertices' colours, unlit, blended.
#[derive(Resource)]
struct Material(Handle<StandardMaterial>);

/// The colours of the natures, by the ground byte's high nibble, as `inspect::NATURES` names them.
const NATURE_COLOURS: [(f32, f32, f32); 16] = [
    (0.5, 0.5, 0.5),
    (0.93, 0.80, 0.45),
    (0.85, 0.95, 1.00),
    (0.10, 0.50, 0.15),
    (0.45, 0.85, 0.25),
    (0.35, 0.40, 0.20),
    (1.00, 0.35, 0.05),
    (0.60, 0.40, 0.20),
    (0.40, 0.30, 0.50),
    (0.15, 0.45, 0.95),
    (0.10, 0.75, 0.85),
    (0.65, 0.65, 0.70),
    (0.75, 0.70, 0.55),
    (0.80, 0.55, 0.55),
    (0.70, 0.50, 0.25),
    (0.85, 0.80, 0.70),
];

/// The linear colour of the sRGB colour `(r, g, b)` at `alpha`.
fn colour((r, g, b): (f32, f32, f32), alpha: f32) -> [f32; 4] {
    Color::srgba(r, g, b, alpha).to_linear().to_f32_array()
}

/// The colour that `tint` gives `cell`, none for a cell it leaves alone.
fn tint_of(cell: &Cell, tint: Tint) -> Option<[f32; 4]> {
    match tint {
        Tint::None => None,
        Tint::Blocked if cell.flags & 0x4 != 0 => Some(colour((1.0, 0.85, 0.1), 0.45)),
        Tint::Blocked => (!inspect::walkable(cell)).then(|| colour((1.0, 0.1, 0.1), 0.42)),
        Tint::Heights => {
            // The ground's level clear; above it warmer and stronger the higher, below it bluer.
            let mean = cell.heights.iter().map(|&h| f32::from(h)).sum::<f32>() / 4.0;
            if mean.abs() < 2.5 {
                return None;
            }
            let share = (mean / 60.0).clamp(-1.0, 1.0);
            let rgb = if share > 0.0 {
                (1.0, 0.75 - 0.6 * share, 0.15)
            } else {
                (0.15, 0.55 + 0.3 * share, 1.0)
            };
            Some(colour(rgb, 0.25 + 0.35 * share.abs()))
        }
        Tint::Ground => Some(colour(
            NATURE_COLOURS[usize::from(inspect::nature(cell))],
            0.5,
        )),
        Tint::Special => match cell.ground & 0xF {
            3 => Some(colour((0.95, 0.2, 0.95), 0.6)),
            5..=8 => Some(colour((0.2, 0.9, 0.95), 0.6)),
            9 => Some(colour((0.2, 0.95, 0.3), 0.6)),
            10 => Some(colour((1.0, 0.55, 0.1), 0.6)),
            _ if cell.flags & 0x4 != 0 => Some(colour((1.0, 0.85, 0.1), 0.6)),
            _ => None,
        },
        Tint::Settlement => (cell.flags & 0x2 != 0).then(|| colour((0.25, 0.55, 1.0), 0.42)),
    }
}

/// The overlay's point of the cells' corner `(x, y)` of the world at `height` pixels.
fn point(x: f32, y: f32, height: i8, lift: f32) -> [f32; 3] {
    (iso::ground(x, y) + Vec3::Y * iso::height(f32::from(height)) - iso::forward() * lift)
        .to_array()
}

/// The corners of a cell of the sector whose first cell is `origin`, at index `index`, raised by
/// its heights: left, top, right and bottom.
#[expect(
    clippy::cast_precision_loss,
    reason = "a cell of the world, to the precision that the game draws at"
)]
fn corners(origin: (f32, f32), index: usize, cell: &Cell, lift: f32) -> [[f32; 3]; 4] {
    let (row, column) = ((index / SIDE) as f32, (index % SIDE) as f32);
    let (x, y) = (origin.0 + column, origin.1 + row);
    let [left, top, right, bottom] = cell.heights;
    [
        point(x, y + 1.0, left, lift),
        point(x, y, top, lift),
        point(x + 1.0, y, right, lift),
        point(x + 1.0, y + 1.0, bottom, lift),
    ]
}

#[expect(clippy::cast_precision_loss, reason = "a sector of the grid")]
fn origin(sector: &Sector) -> (f32, f32) {
    let side = SIDE as f32;
    (sector.x as f32 * side, sector.y as f32 * side)
}

/// A mesh of `positions` and `colours`, triangles of `indices` or lines between pairs.
fn mesh(
    topology: PrimitiveTopology,
    positions: Vec<[f32; 3]>,
    colours: Vec<[f32; 4]>,
    indices: Option<Vec<u32>>,
) -> Mesh {
    let normals = vec![[0.0, 1.0, 0.0]; positions.len()];
    let mesh = Mesh::new(topology, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colours);
    match indices {
        Some(indices) => mesh.with_inserted_indices(Indices::U32(indices)),
        None => mesh,
    }
}

/// The tint of `sector`'s cells, none where it tints none.
pub(crate) fn tint_mesh(sector: &Sector, tint: Tint) -> Option<Mesh> {
    let origin = origin(sector);
    let (mut positions, mut colours, mut indices) = (Vec::new(), Vec::new(), Vec::new());
    for (index, cell) in sector.cells.iter().enumerate() {
        let Some(tinted) = tint_of(cell, tint) else {
            continue;
        };
        let first = u32::try_from(positions.len()).ok()?;
        positions.extend(corners(origin, index, cell, LIFT));
        colours.extend([tinted; 4]);
        indices.extend([first, first + 1, first + 2, first, first + 2, first + 3]);
    }
    (!positions.is_empty()).then(|| {
        mesh(
            PrimitiveTopology::TriangleList,
            positions,
            colours,
            Some(indices),
        )
    })
}

/// The grid of `sector`'s cells: each cell's two upper edges, faint, and the sector's border
/// bright.
fn grid_mesh(sector: &Sector) -> Mesh {
    let origin = origin(sector);
    let faint = colour((1.0, 1.0, 1.0), 0.22);
    let border = colour((1.0, 0.85, 0.2), 0.85);
    let (mut positions, mut colours) = (Vec::new(), Vec::new());
    let mut line = |from: [f32; 3], to: [f32; 3], colour: [f32; 4]| {
        positions.extend([from, to]);
        colours.extend([colour, colour]);
    };
    for (index, cell) in sector.cells.iter().enumerate() {
        let (row, column) = (index / SIDE, index % SIDE);
        let [left, top, right, bottom] = corners(origin, index, cell, LIFT);
        // The upper left edge runs along the sector's column 0, the upper right along row 0.
        line(left, top, if column == 0 { border } else { faint });
        line(top, right, if row == 0 { border } else { faint });
        if column == SIDE - 1 {
            line(right, bottom, border);
        }
        if row == SIDE - 1 {
            line(bottom, left, border);
        }
    }
    mesh(PrimitiveTopology::LineList, positions, colours, None)
}

/// The outline of the cells `cells` of `view`, of `colour`: the edges between a cell of them and
/// one that is not, as pairs of points.
fn outline(view: &View, cells: &[GlobalCell], colour: [f32; 4]) -> Vec<([f32; 3], [f32; 4])> {
    let inside: HashSet<GlobalCell> = cells.iter().copied().collect();
    let mut lines = Vec::new();
    for &cell in cells {
        let Some(sector) = cell.sector().and_then(|at| view.sector(at)) else {
            continue;
        };
        let Some(data) = sector.cells.get(cell.index()) else {
            continue;
        };
        let [left, top, right, bottom] = corners(origin(sector), cell.index(), data, OUTLINE_LIFT);
        let (x, y) = (cell.x, cell.y);
        for (from, to, beyond) in [
            (left, top, (x - 1, y)),
            (top, right, (x, y - 1)),
            (right, bottom, (x + 1, y)),
            (bottom, left, (x, y + 1)),
        ] {
            if !inside.contains(&GlobalCell::new(beyond.0, beyond.1)) {
                lines.extend([(from, colour), (to, colour)]);
            }
        }
    }
    lines
}

/// The outline of the rectangle of the cells from `from` to `to`, both in it, flat on the
/// ground's level, of `colour`: for the places of the grid that have no cells to follow.
#[expect(clippy::cast_precision_loss, reason = "a cell of the world")]
fn frame(from: GlobalCell, to: GlobalCell, colour: [f32; 4]) -> Vec<([f32; 3], [f32; 4])> {
    let (x0, y0) = (from.x.min(to.x) as f32, from.y.min(to.y) as f32);
    let (x1, y1) = (from.x.max(to.x) as f32 + 1.0, from.y.max(to.y) as f32 + 1.0);
    let corners = [
        point(x0, y0, 0, OUTLINE_LIFT),
        point(x1, y0, 0, OUTLINE_LIFT),
        point(x1, y1, 0, OUTLINE_LIFT),
        point(x0, y1, 0, OUTLINE_LIFT),
    ];
    (0..4)
        .flat_map(|i| [(corners[i], colour), (corners[(i + 1) % 4], colour)])
        .collect()
}

/// The outline of the place of the grid `at`, of `colour`.
fn area_frame(at: (u32, u32), colour: [f32; 4]) -> Vec<([f32; 3], [f32; 4])> {
    let side = i64::try_from(SIDE).unwrap_or(64);
    let corner = GlobalCell::new(i64::from(at.0) * side, i64::from(at.1) * side);
    frame(
        corner,
        GlobalCell::new(corner.x + side - 1, corner.y + side - 1),
        colour,
    )
}

/// The outlines of the map's life among the sectors shown: a creature red where it is the heroes'
/// foe and green where not, an item yellow, a chest orange, a portal's cells purple, the thing
/// chosen in a white square about it, and a portal's first cell clicked.
fn life_outlines(
    view: &View,
    edits: &Edits,
    lives: &Lives,
    types: &Types,
) -> Vec<([f32; 3], [f32; 4])> {
    use opensacred_mapedit::life::Thing;
    let mut lines = Vec::new();
    for placed in &edits.doc.life().placed {
        let tint = match &placed.thing {
            Thing::Creature(c) => {
                let foe = c.hostile.unwrap_or_else(|| {
                    types
                        .catalog
                        .as_ref()
                        .and_then(|catalog| catalog.creature(c.kind))
                        .is_none_or(|t| t.foe)
                });
                if foe {
                    colour((1.0, 0.25, 0.2), 1.0)
                } else {
                    colour((0.3, 1.0, 0.4), 1.0)
                }
            }
            Thing::Item(_) => colour((1.0, 0.95, 0.3), 1.0),
            Thing::Chest(_) => colour((1.0, 0.6, 0.15), 1.0),
            Thing::Portal(_) => colour((0.8, 0.4, 1.0), 1.0),
        };
        for cell in placed.thing.cells() {
            lines.extend(outline(view, &[cell], tint));
        }
        if lives.chosen == Some(placed.id) {
            let at = placed.thing.at();
            let square = opensacred_mapedit::paint::square(at, 3);
            lines.extend(outline(view, &square, colour((1.0, 1.0, 1.0), 1.0)));
        }
    }
    if let Some(from) = lives.from {
        let square = opensacred_mapedit::paint::square(from, 3);
        lines.extend(outline(view, &square, colour((0.8, 0.4, 1.0), 1.0)));
    }
    lines
}

/// The overlays' entities, sector by sector, and what they were made for.
#[derive(Default)]
struct Made {
    of: Option<Overlays>,
    sectors: HashMap<(u32, u32), (u64, Vec<Entity>)>,
}

fn rebuild(
    mut commands: Commands,
    (view, overlays, material): (Res<View>, Res<Overlays>, Res<Material>),
    mut meshes: ResMut<Assets<Mesh>>,
    mut made: Local<Made>,
) {
    let made = &mut *made;
    if made.of != Some(*overlays) {
        for (_, (_, entities)) in made.sectors.drain() {
            for entity in entities {
                commands.entity(entity).try_despawn();
            }
        }
        made.of = Some(*overlays);
    }
    made.sectors.retain(|&at, (generation, entities)| {
        let current = view.sector(at).is_some() && view.generation(at) == *generation;
        if !current {
            for entity in entities.drain(..) {
                commands.entity(entity).try_despawn();
            }
        }
        current
    });
    for (&at, sector) in view.sectors() {
        if made.sectors.contains_key(&at) {
            continue;
        }
        let tint = tint_mesh(sector, overlays.tint);
        let grid = overlays.grid.then(|| grid_mesh(sector));
        let entities = tint
            .into_iter()
            .chain(grid)
            .map(|mesh| {
                commands
                    .spawn((
                        Mesh3d(meshes.add(mesh)),
                        MeshMaterial3d(material.0.clone()),
                        Transform::IDENTITY,
                    ))
                    .id()
            })
            .collect();
        made.sectors.insert(at, (view.generation(at), entities));
    }
}

/// What the outlines were made for: the view's revision, the cell under the pointer, the one
/// chosen, the tool, its size and a rectangle's first corner, the objects chosen, a drag of them
/// and the one under the pointer, and the grid's cell under the pointer, the area chosen and the
/// clipboard's size.
type OutlinedFor = (
    u64,
    Option<GlobalCell>,
    Option<GlobalCell>,
    (Tool, Layer, u8, Option<GlobalCell>),
    (
        Vec<opensacred_mapedit::objects::Slot>,
        Drag,
        Option<ObjectRef>,
    ),
    (Option<GlobalCell>, Option<(u32, u32)>, Option<[u32; 2]>),
    (u64, Option<u32>, Option<GlobalCell>, bool),
);

/// What the outlines mark besides: the area chosen, the clipboard, and the map's life.
type Marked<'w> = (
    Res<'w, Areas>,
    Res<'w, Clipboard>,
    (Res<'w, Lives>, Res<'w, Types>, Res<'w, Edits>),
);

/// The outlines of the cells under the pointer, the tool's, and of the one chosen.
#[derive(Default)]
struct Outlined {
    of: Option<OutlinedFor>,
    entity: Option<Entity>,
}

fn outlines(
    mut commands: Commands,
    (view, hover, selection, material): (Res<View>, Res<Hover>, Res<Selection>, Res<Material>),
    (tools, gesture): (Res<Tools>, Res<Gesture>),
    (chosen, drag): (Res<Chosen>, Res<Drag>),
    (areas, clipboard, (lives, types, edits)): Marked,
    mut meshes: ResMut<Assets<Mesh>>,
    mut outlined: Local<Outlined>,
) {
    let held = stamps::held(&clipboard).map(|(size, _, _)| size);
    let now = (
        view.revision(),
        hover.0.cell,
        selection.0.cell,
        (tools.tool, tools.layer, tools.size, gesture.anchor),
        (chosen.0.clone(), *drag, hover.0.object.clone()),
        (hover.0.ground, areas.chosen, held),
        (
            edits.doc.changes(),
            lives.chosen,
            lives.from,
            types.catalog.is_some(),
        ),
    );
    if outlined.of.as_ref() == Some(&now) {
        return;
    }
    outlined.of = Some(now);
    if let Some(entity) = outlined.entity.take() {
        commands.entity(entity).try_despawn();
    }
    let pasting = tools.layer == Layer::Stamps && tools.tool == Tool::Brush;
    let under = if tools.layer == Layer::Areas || pasting {
        Vec::new()
    } else if hover.0.cell.is_some() || gesture.anchor.is_some() {
        tools::footprint(&tools, &gesture, hover.0.cell)
    } else {
        Vec::new()
    };
    let pointer = if tools.tool == Tool::Select {
        colour((1.0, 1.0, 1.0), 0.95)
    } else {
        colour((0.3, 1.0, 0.5), 1.0)
    };
    let mut lines = outline(&view, &under, pointer);
    if let Some(chosen) = selection.0.cell {
        lines.extend(outline(&view, &[chosen], colour((1.0, 0.85, 0.1), 1.0)));
    }
    if tools.layer == Layer::Areas {
        if let Some(at) = hover.0.cell.or(hover.0.ground).and_then(|c| c.sector()) {
            lines.extend(area_frame(at, colour((1.0, 1.0, 1.0), 0.9)));
        }
        if let Some(at) = areas.chosen {
            lines.extend(area_frame(at, colour((1.0, 0.85, 0.1), 1.0)));
        }
    }
    if pasting && let (Some(at), Some([width, height])) = (hover.0.cell, held) {
        let to = GlobalCell::new(at.x + i64::from(width) - 1, at.y + i64::from(height) - 1);
        lines.extend(frame(at, to, colour((0.3, 1.0, 0.5), 1.0)));
    }
    if tools.layer == Layer::Life {
        lines.extend(life_outlines(&view, &edits, &lives, &types));
    }
    let feet: Vec<GlobalCell> = chosen.0.iter().map(|slot| slot.cell).collect();
    lines.extend(outline(&view, &feet, colour((0.2, 0.9, 1.0), 1.0)));
    if tools.layer == Layer::Objects {
        if let Some(slot) = hover
            .0
            .object
            .as_ref()
            .and_then(|object| objects::slot_of(&view, object))
        {
            lines.extend(outline(&view, &[slot.cell], colour((1.0, 1.0, 1.0), 0.95)));
        }
        match *drag {
            Drag::Box { from, to, .. } => {
                let cells = opensacred_mapedit::paint::rectangle(from, to);
                lines.extend(outline(&view, &cells, colour((0.2, 0.9, 1.0), 0.8)));
            }
            Drag::Move { from, to } if from != to => {
                let (dx, dy) = (to.x - from.x, to.y - from.y);
                let moved: Vec<GlobalCell> = feet
                    .iter()
                    .map(|c| GlobalCell::new(c.x + dx, c.y + dy))
                    .collect();
                lines.extend(outline(&view, &moved, colour((0.3, 1.0, 0.5), 1.0)));
            }
            _ => {}
        }
    }
    if lines.is_empty() {
        return;
    }
    let (positions, colours): (Vec<[f32; 3]>, Vec<[f32; 4]>) = lines.into_iter().unzip();
    let mesh = mesh(PrimitiveTopology::LineList, positions, colours, None);
    outlined.entity = Some(
        commands
            .spawn((
                Mesh3d(meshes.add(mesh)),
                MeshMaterial3d(material.0.clone()),
                Transform::IDENTITY,
            ))
            .id(),
    );
}

/// Shows the buildings' outsides with their roofs, or their insides without.
fn roofs(overlays: Res<Overlays>, mut parts: Query<(Ref<buildings::Part>, &mut Visibility)>) {
    let wanted = if overlays.roofs { OUTSIDE } else { INSIDE };
    for (part, mut visibility) in &mut parts {
        if !overlays.is_changed() && !part.is_added() {
            continue;
        }
        visibility.set_if_neq(if part.mask == wanted {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

/// The overlays' material: their vertices' colours, unlit, blended over the world.
pub(crate) fn material() -> StandardMaterial {
    StandardMaterial {
        base_color: Color::WHITE,
        unlit: true,
        alpha_mode: AlphaMode::Blend,
        cull_mode: None,
        double_sided: true,
        ..default()
    }
}

fn setup(mut commands: Commands, mut materials: ResMut<Assets<StandardMaterial>>) {
    commands.insert_resource(Material(materials.add(material())));
}

pub struct OverlaysPlugin;

impl Plugin for OverlaysPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Overlays>()
            .add_systems(Startup, setup)
            .add_systems(
                Update,
                (rebuild, outlines, roofs).run_if(in_state(AppState::Editor)),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(ground: u8, flags: u8, heights: [i8; 4]) -> Cell {
        Cell {
            tile: 0,
            overlays: Vec::new(),
            heights,
            light: [255; 4],
            heights2: [0; 4],
            offsets: [0; 2],
            flags,
            ground,
        }
    }

    #[test]
    fn a_tint_marks_the_cells_it_tells_of_and_leaves_the_rest() {
        let open = cell(0x40, 0, [0; 4]);
        let wall = cell(0x41, 0, [0; 4]);
        let door = cell(0x41, 0x5, [0; 4]);
        assert_eq!(tint_of(&open, Tint::Blocked), None);
        assert!(tint_of(&wall, Tint::Blocked).is_some());
        assert_ne!(tint_of(&door, Tint::Blocked), tint_of(&wall, Tint::Blocked));
        assert_eq!(tint_of(&open, Tint::Special), None);
        assert!(tint_of(&cell(0x49, 0, [0; 4]), Tint::Special).is_some());
        assert!(tint_of(&open, Tint::Ground).is_some());
        // Higher is redder, lower bluer, the ground's level clear.
        let high = tint_of(&cell(0x40, 0, [100; 4]), Tint::Heights).unwrap();
        let low = tint_of(&cell(0x40, 0, [-100; 4]), Tint::Heights).unwrap();
        assert!(high[0] > low[0] && high[2] < low[2]);
        assert_eq!(tint_of(&open, Tint::Heights), None);
        let gentle = tint_of(&cell(0x40, 0, [10; 4]), Tint::Heights).unwrap();
        assert!(gentle[3] < high[3]);
    }

    #[test]
    fn a_sectors_grid_has_two_edges_a_cell_and_its_far_borders() {
        let sector = Sector {
            x: 1,
            y: 2,
            id: 0,
            liquids: [0; 2],
            cells: vec![cell(0x40, 0, [0; 4]); SIDE * SIDE],
            statics: Vec::new(),
            layers: Vec::new(),
            buildings: Vec::new(),
        };
        let grid = grid_mesh(&sector);
        assert_eq!(grid.count_vertices(), 2 * (2 * SIDE * SIDE + 2 * SIDE));
        assert!(tint_mesh(&sector, Tint::Blocked).is_none());
        assert_eq!(
            tint_mesh(&sector, Tint::Ground).map(|mesh| mesh.count_vertices()),
            Some(4 * SIDE * SIDE)
        );
    }
}
