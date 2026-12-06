//! The editor's tools: what a click on the world does (inspect, brush, rectangle, fill,
//! eyedropper) and what the tools paint (the tiles, blends, the blocked cells, the ground's
//! nature, a settlement's ground), how they shape the land (its heights, its light, its liquids:
//! `land`) or what they do with the objects (place, scatter, take away: `objects`), with the
//! brush's size; a click of the areas' layer chooses an area or an empty place of the grid
//! (`areas`), the stamps' rectangle copies cells as its brush pastes them (`stamps`), and the
//! life's brush places creatures, items, chests and portals as its inspect tool chooses them
//! (`life`); a gesture of the left button is one step to undo; Option-click takes a cell's look,
//! or an object's type, as the eyedropper does. The keys: V, P, U, F and I the tools, 1 to 9, 0,
//! - and = what they paint, the brackets the size.

use bevy::prelude::*;
use clap::ValueEnum;
use opensacred_data::world::DIAMONDS;
use opensacred_mapedit::catalog::{Art, Catalog};
use opensacred_mapedit::coords::GlobalCell;
use opensacred_mapedit::objects::{self as mapedit_objects, Slot};
use opensacred_mapedit::paint::{self, Look, Paint, Way};
use opensacred_mapedit::relief;

use super::areas;
use super::edits::{self, Edits};
use super::land;
use super::life;
use super::objects;
use super::overlays::{Overlays, Tint};
use super::pick::Hover;
use super::playtest::Told;
use super::stamps;
use super::tiles::Tiles;
use super::view::View;
use crate::frame;
use crate::game::AppState;

/// The most cells a fill covers: four sectors.
const MOST_FILLED: usize = 4 * 64 * 64;
/// The largest brush.
pub const MOST_SIZE: u8 = 15;

/// What a click on the world does.
#[derive(ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    /// Inspects the cell and the object under the pointer.
    #[default]
    Select,
    /// Paints the cells under the brush as the pointer moves.
    Brush,
    /// Paints a rectangle from where the button went down to where it came up.
    Rectangle,
    /// Paints the cells joined to the one clicked that are like it.
    Fill,
    /// Takes the look of the cell clicked.
    Pick,
}

impl Tool {
    pub const ALL: [Self; 5] = [
        Self::Select,
        Self::Brush,
        Self::Rectangle,
        Self::Fill,
        Self::Pick,
    ];

    /// Its label with its key.
    pub fn label(self) -> &'static str {
        match self {
            Self::Select => "Inspect (V)",
            Self::Brush => "Brush (P)",
            Self::Rectangle => "Rectangle (U)",
            Self::Fill => "Fill (F)",
            Self::Pick => "Eyedropper (I)",
        }
    }

    /// Its name in the journal.
    pub fn name(self) -> &'static str {
        match self {
            Self::Select => "inspect",
            Self::Brush => "brush",
            Self::Rectangle => "rectangle",
            Self::Fill => "fill",
            Self::Pick => "eyedropper",
        }
    }

    fn key(self) -> KeyCode {
        match self {
            Self::Select => KeyCode::KeyV,
            Self::Brush => KeyCode::KeyP,
            Self::Rectangle => KeyCode::KeyU,
            Self::Fill => KeyCode::KeyF,
            Self::Pick => KeyCode::KeyI,
        }
    }
}

/// What the tools paint.
#[derive(ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layer {
    /// The cells' ground tiles.
    #[default]
    Tiles,
    /// Overlays over the ground: a tile through a mask, or a decal.
    Blends,
    /// Whether creatures may walk the cells.
    Blocked,
    /// The ground's nature, which its sounds and some rules follow.
    Ground,
    /// A settlement's ground.
    Settlement,
    /// The land's heights.
    Heights,
    /// The ground's light, its shading.
    Light,
    /// Water, lava and the other liquids.
    Water,
    /// The objects: trees, bushes, rocks, fences, the ground's details.
    Objects,
    /// The areas of the world's grid: made, and their music, region and weather.
    Areas,
    /// Regions copied and pasted, and the project's stamps.
    Stamps,
    /// The map's life: creatures, items, chests and portals.
    Life,
}

impl Layer {
    pub const ALL: [Self; 12] = [
        Self::Tiles,
        Self::Blends,
        Self::Blocked,
        Self::Ground,
        Self::Settlement,
        Self::Heights,
        Self::Light,
        Self::Water,
        Self::Objects,
        Self::Areas,
        Self::Stamps,
        Self::Life,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Tiles => "Tiles (1)",
            Self::Blends => "Blends (2)",
            Self::Blocked => "Blocked (3)",
            Self::Ground => "Ground type (4)",
            Self::Settlement => "Settlement (5)",
            Self::Heights => "Heights (6)",
            Self::Light => "Light (7)",
            Self::Water => "Water (8)",
            Self::Objects => "Objects (9)",
            Self::Areas => "Areas (0)",
            Self::Stamps => "Stamps (-)",
            Self::Life => "Life (=)",
        }
    }

    fn key(self) -> KeyCode {
        match self {
            Self::Tiles => KeyCode::Digit1,
            Self::Blends => KeyCode::Digit2,
            Self::Blocked => KeyCode::Digit3,
            Self::Ground => KeyCode::Digit4,
            Self::Settlement => KeyCode::Digit5,
            Self::Heights => KeyCode::Digit6,
            Self::Light => KeyCode::Digit7,
            Self::Water => KeyCode::Digit8,
            Self::Objects => KeyCode::Digit9,
            Self::Areas => KeyCode::Digit0,
            Self::Stamps => KeyCode::Minus,
            Self::Life => KeyCode::Equal,
        }
    }

    /// Whether it shapes the land rather than painting cells (`land`).
    pub fn shapes_land(self) -> bool {
        matches!(self, Self::Heights | Self::Light | Self::Water)
    }

    /// The tint that shows what it paints, if one does.
    fn tint(self) -> Option<Tint> {
        match self {
            Self::Tiles
            | Self::Blends
            | Self::Light
            | Self::Water
            | Self::Objects
            | Self::Areas
            | Self::Stamps
            | Self::Life => None,
            Self::Blocked => Some(Tint::Blocked),
            Self::Ground => Some(Tint::Ground),
            Self::Settlement => Some(Tint::Settlement),
            Self::Heights => Some(Tint::Heights),
        }
    }
}

/// What the heights' tools do.
#[derive(ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LandMode {
    #[default]
    Raise,
    Lower,
    /// Brings each corner toward those about it.
    Smooth,
    /// Brings the land to the height where the stroke began.
    Flatten,
}

/// What the light's tools do.
#[derive(ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShadeMode {
    /// A step of 20 darker.
    #[default]
    Darken,
    /// A step of 20 lighter.
    Lighten,
    /// To the level chosen.
    Set,
    Smooth,
}

/// What the liquids' tools do.
#[derive(ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WaterMode {
    #[default]
    Add,
    Remove,
}

/// The heights' amounts and the liquids' depths offered, in pixels.
pub const AMOUNTS: [u8; 5] = [5, 10, 20, 40, 60];
/// The scatters' densities offered, in hundredths of the free cells.
pub const DENSITIES: [u8; 5] = [5, 10, 25, 50, 100];
/// The light's levels offered.
pub const LEVELS: [u8; 6] = [255, 215, 175, 135, 95, 55];

/// Which tile sets the palette lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    /// Those of the cells' ground, of every nature.
    #[default]
    Ground,
    /// Those of the cells' ground of a nature.
    Nature(u8),
    /// Those mostly drawn through masks.
    Blend,
    /// Those mostly drawn through their own alpha.
    Decal,
}

/// The tools' state.
#[derive(Resource, Clone, Debug)]
pub struct Tools {
    pub tool: Tool,
    pub layer: Layer,
    /// The brush's side in cells.
    pub size: u8,
    /// The tile set or the tile chosen.
    pub art: Option<Art>,
    /// The look the eyedropper took, which the tiles' tools lay while it is kept.
    pub look: Option<(GlobalCell, Look)>,
    /// Whether the tiles' tools keep the cells' blends.
    pub keep_blends: bool,
    /// The blends' mask, none for a decal.
    pub mask: Option<u32>,
    /// Whether the blends' tools take the blends off instead.
    pub erase: bool,
    pub way: Way,
    pub nature: u8,
    pub settlement: bool,
    /// The palette's list and page, and the masks' page.
    pub filter: Filter,
    pub page: usize,
    pub mask_page: usize,
    pub land: LandMode,
    /// How far the heights' tools raise or lower, in pixels.
    pub amount: u8,
    /// The land tools' soft edge, in corners beyond the brush.
    pub soft: u8,
    /// Whether the land tools leave the buildings' cells and doors alone.
    pub keep_buildings: bool,
    pub shade: ShadeMode,
    /// The light that `ShadeMode::Set` sets.
    pub level: u8,
    pub water: WaterMode,
    /// How deep the liquids' bed is dug, in pixels.
    pub depth: u8,
    /// The sector's liquid laid: 0 its first, 1 its second.
    pub slot: usize,
    /// Whether the liquid laid may be walked: a ford.
    pub ford: bool,
    /// The nature left where a liquid is taken off.
    pub dry_nature: u8,
    /// The types of objects the tools place, a miniature's variant beside its type; a scatter
    /// takes among them.
    pub kinds: Vec<(u32, u16)>,
    /// The share of the free cells a scatter places on, in hundredths.
    pub density: u8,
    /// Whether the objects placed block the cells their types block, and those taken away free
    /// them.
    pub block: bool,
    /// Whether the objects' tools take objects away instead.
    pub remove: bool,
    /// The palette's group of types, and its page.
    pub group: Option<opensacred_mapedit::objects::Group>,
    pub kind_page: usize,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            tool: Tool::Select,
            layer: Layer::Tiles,
            size: 1,
            art: None,
            look: None,
            keep_blends: false,
            mask: None,
            erase: false,
            way: Way::Solid,
            nature: 4,
            settlement: true,
            filter: Filter::Ground,
            page: 0,
            mask_page: 0,
            land: LandMode::Raise,
            amount: 10,
            soft: 2,
            keep_buildings: true,
            shade: ShadeMode::Darken,
            level: 175,
            water: WaterMode::Add,
            depth: 10,
            slot: 0,
            ford: false,
            dry_nature: 4,
            kinds: Vec::new(),
            density: 25,
            block: true,
            remove: false,
            group: None,
            kind_page: 0,
        }
    }
}

impl Tools {
    /// The name of a stroke of the tools in the journal: the tool's, or what a land tool does.
    pub fn stroke_name(&self) -> String {
        let tool = self.tool.name();
        match self.layer {
            Layer::Heights => format!("{tool}: {:?}", self.land).to_lowercase(),
            Layer::Light => format!("{tool}: light {:?}", self.shade).to_lowercase(),
            Layer::Water => format!("{tool}: water {:?}", self.water).to_lowercase(),
            Layer::Objects if self.remove => format!("{tool}: take objects away"),
            Layer::Objects => format!("{tool}: place objects"),
            _ => tool.to_owned(),
        }
    }

    /// What the tools paint now, none until a tile is chosen for the tiles and the blends, and
    /// none for the land's layers (`land`).
    pub fn paint(&self, catalog: Option<&Catalog>) -> Option<Paint> {
        Some(match self.layer {
            Layer::Tiles => {
                if let Some((_, look)) = &self.look {
                    Paint::Look(look.clone())
                } else {
                    let art = self.art?;
                    Paint::Ground {
                        art,
                        nature: catalog.and_then(|c| c.sheet(art.sheet)).map(|s| s.nature),
                        keep_blends: self.keep_blends,
                    }
                }
            }
            Layer::Blends if self.erase => Paint::EraseBlends,
            Layer::Blends => Paint::Blend {
                art: self.art?,
                mask: self.mask,
            },
            Layer::Blocked => Paint::Way(self.way),
            Layer::Ground => Paint::Nature(self.nature),
            Layer::Settlement => Paint::Settlement(self.settlement),
            Layer::Heights
            | Layer::Light
            | Layer::Water
            | Layer::Objects
            | Layer::Areas
            | Layer::Stamps
            | Layer::Life => return None,
        })
    }

    /// What it lacks to paint, in words.
    pub fn lacking(&self) -> Option<&'static str> {
        match self.layer {
            Layer::Tiles if self.look.is_none() && self.art.is_none() => {
                Some("choose a tile set in the palette, or take a cell's look with the eyedropper")
            }
            Layer::Blends if !self.erase && self.art.is_none() => {
                Some("choose a tile set in the palette (Tiles) to blend in")
            }
            Layer::Objects
                if !self.remove && self.kinds.is_empty() && self.tool != Tool::Select =>
            {
                Some("choose a type of object in the palette, or take one with the eyedropper")
            }
            _ => None,
        }
    }

    /// Switches to `layer`, the tint that shows it with it.
    pub fn set_layer(&mut self, layer: Layer, overlays: &mut Overlays) {
        self.layer = layer;
        if let Some(tint) = layer.tint() {
            overlays.tint = tint;
        }
        // The objects' layer opens on choosing them, the stamps' on copying, the areas' takes
        // any tool, the others open on painting.
        match layer {
            Layer::Objects => {
                if self.tool == Tool::Pick {
                    self.tool = Tool::Select;
                }
            }
            Layer::Areas => {}
            Layer::Life => {
                if !matches!(self.tool, Tool::Select | Tool::Brush) {
                    self.tool = Tool::Brush;
                }
            }
            Layer::Stamps => {
                if !matches!(self.tool, Tool::Rectangle | Tool::Brush) {
                    self.tool = Tool::Rectangle;
                }
            }
            _ => {
                if self.tool == Tool::Select || self.tool == Tool::Pick {
                    self.tool = Tool::Brush;
                }
            }
        }
    }

    /// Takes the look of the cell `at`, its tile chosen too.
    pub fn take_look(&mut self, at: GlobalCell, cell: &opensacred_data::world::Cell) {
        self.look = Some((at, Look::of(cell)));
        self.art = Some(Art::exact(cell.tile));
        self.layer = Layer::Tiles;
        self.tool = Tool::Brush;
    }
}

/// The cells that the tool covers about the pointer, for its outline.
pub fn footprint(tools: &Tools, gesture: &Gesture, hover: Option<GlobalCell>) -> Vec<GlobalCell> {
    let Some(at) = hover.or(gesture.last) else {
        return Vec::new();
    };
    match tools.tool {
        Tool::Brush => paint::square(at, tools.size),
        Tool::Rectangle => match gesture.anchor {
            Some(anchor) => paint::rectangle(anchor, at),
            None => vec![at],
        },
        Tool::Select | Tool::Fill | Tool::Pick => vec![at],
    }
}

/// A gesture of the left button under way.
#[derive(Resource, Default, Debug)]
pub struct Gesture {
    /// Whether the button went down on the world with a painting tool.
    active: bool,
    /// The cell last painted or under the pointer.
    pub last: Option<GlobalCell>,
    /// A rectangle's first corner.
    pub anchor: Option<GlobalCell>,
}

/// Paints `cells` with what the tools paint, or shapes the land over them, telling what is
/// lacking; answers the cells changed.
pub fn apply(world: &mut World, cells: &[GlobalCell]) -> Result<usize, String> {
    let catalog = world.resource::<Tiles>().catalog.clone();
    let tools = world.resource::<Tools>().clone();
    if tools.layer == Layer::Objects {
        return objects::apply(world, cells, false);
    }
    if tools.layer.shapes_land() {
        return land::apply(world, cells);
    }
    let Some(paint) = tools.paint(catalog.as_deref()) else {
        return Err(tools.lacking().unwrap_or("nothing to paint").to_owned());
    };
    Ok(world.resource_scope(|world, mut edits: Mut<Edits>| {
        edits::paint(&mut edits, &mut world.resource_mut::<View>(), &paint, cells)
    }))
}

/// The cells a fill from `start` covers, among the sectors shown.
pub fn fill_cells(world: &World, start: GlobalCell) -> Result<(Vec<GlobalCell>, bool), String> {
    let catalog = world.resource::<Tiles>().catalog.clone();
    let tools = world.resource::<Tools>();
    let view = world.resource::<View>();
    if tools.layer == Layer::Objects {
        return Ok(paint::fill(
            start,
            |cell| view.cell(cell).map(|data| u64::from(data.tile / DIAMONDS)),
            MOST_FILLED,
        ));
    }
    if tools.layer.shapes_land() {
        let target = relief::mean_height(&[start], &|c| view.cell(c).cloned());
        let shaping = land::shaping(tools, target).ok_or("nothing to shape")?;
        return Ok(paint::fill(
            start,
            |cell| view.cell(cell).map(|data| land::region_key(shaping, data)),
            MOST_FILLED,
        ));
    }
    let paint = tools
        .paint(catalog.as_deref())
        .ok_or_else(|| tools.lacking().unwrap_or("nothing to paint").to_owned())?;
    Ok(paint::fill(
        start,
        |cell| view.cell(cell).map(|data| paint.region_key(data)),
        MOST_FILLED,
    ))
}

/// Starts a gesture of the tools at the cell `at`, as one step.
fn begin(world: &mut World, at: GlobalCell) {
    let name = world.resource::<Tools>().stroke_name();
    edits::begin(world, &name);
    land::start(world, at);
}

/// Does what the tool does at a click on the cell `at`, as one step; answers its line.
pub fn click(world: &mut World, at: GlobalCell, to: Option<GlobalCell>) -> Result<String, String> {
    let tool = world.resource::<Tools>().tool;
    click_with(world, tool, at, to)
}

/// Does what `tool` does at a click on the cell `at`, as one step; answers its line.
fn click_with(
    world: &mut World,
    tool: Tool,
    at: GlobalCell,
    to: Option<GlobalCell>,
) -> Result<String, String> {
    match world.resource::<Tools>().layer {
        Layer::Objects => return click_objects(world, tool, at, to),
        Layer::Stamps => return stamps::click(world, tool, at, to),
        Layer::Life => return life::click(world, tool, at),
        Layer::Areas => {
            let slot = at.sector().ok_or("the cell is off the world's grid")?;
            return Ok(areas::choose(world, slot));
        }
        _ => {}
    }
    let changed = match tool {
        Tool::Select => return Ok(String::new()),
        Tool::Pick => {
            let cell = world
                .resource::<View>()
                .cell(at)
                .cloned()
                .ok_or("the cell is not shown")?;
            world.resource_mut::<Tools>().take_look(at, &cell);
            return Ok(format!(
                "took the look of cell {},{}: the brush lays it",
                at.x, at.y
            ));
        }
        Tool::Brush => paint::square(at, world.resource::<Tools>().size),
        Tool::Rectangle => paint::rectangle(at, to.unwrap_or(at)),
        Tool::Fill => {
            let (cells, cut) = fill_cells(world, at)?;
            if cut {
                world.resource_mut::<Told>().0 = format!("the fill stopped at {MOST_FILLED} cells");
            }
            cells
        }
    };
    begin(world, at);
    let painted = apply(world, &changed);
    edits::finish(world);
    let verb = if world.resource::<Tools>().layer.shapes_land() {
        "changed"
    } else {
        "painted"
    };
    painted.map(|count| format!("{verb} {count} cells"))
}

/// The first object of the cell `at` that the tools may take, among the sectors shown.
fn object_in(world: &World, at: GlobalCell) -> Option<Slot> {
    let view = world.resource::<View>();
    let sector = view.sector(at.sector()?)?;
    let index = u16::try_from(at.index()).ok()?;
    mapedit_objects::in_cell(&sector.statics, index)
        .iter()
        .position(|o| !mapedit_objects::locked(o))
        .map(|slot| Slot { cell: at, slot })
}

/// Does what `tool` does with the objects at a click on the cell `at`, as one step; answers its
/// line.
fn click_objects(
    world: &mut World,
    tool: Tool,
    at: GlobalCell,
    to: Option<GlobalCell>,
) -> Result<String, String> {
    let (cells, one) = match tool {
        Tool::Select => return Ok(String::new()),
        Tool::Pick => {
            let hover = world.resource::<Hover>().0.clone();
            let hovered = hover
                .object
                .filter(|_| hover.cell == Some(at))
                .and_then(|object| objects::slot_of(world.resource::<View>(), &object));
            let slot = hovered
                .or_else(|| object_in(world, at))
                .ok_or("no object there to take the type of")?;
            return objects::take_type(world, slot);
        }
        Tool::Brush => {
            let size = world.resource::<Tools>().size;
            (paint::square(at, size), size == 1)
        }
        Tool::Rectangle => (paint::rectangle(at, to.unwrap_or(at)), false),
        Tool::Fill => {
            let (cells, cut) = fill_cells(world, at)?;
            if cut {
                world.resource_mut::<Told>().0 = format!("the fill stopped at {MOST_FILLED} cells");
            }
            (cells, false)
        }
    };
    begin(world, at);
    let done = objects::apply(world, &cells, one);
    edits::finish(world);
    let verb = if world.resource::<Tools>().remove {
        "took away"
    } else {
        "placed"
    };
    done.map(|count| format!("{verb} {count} objects"))
}

/// Starts a gesture at a press of the left button over the world.
fn press(world: &mut World) {
    let buttons = world.resource::<ButtonInput<MouseButton>>();
    if !buttons.just_pressed(MouseButton::Left) {
        return;
    }
    let layer = world.resource::<Tools>().layer;
    // The areas' layer chooses an area, or an empty place of the grid, with any tool.
    if layer == Layer::Areas {
        let hover = world.resource::<Hover>().0.clone();
        if let Some(slot) = hover.cell.or(hover.ground).and_then(|cell| cell.sector()) {
            world.resource_mut::<Told>().0 = areas::choose(world, slot);
        }
        return;
    }
    let Some(at) = world.resource::<Hover>().0.cell else {
        return;
    };
    // The life's layer places with the brush and chooses with the inspect tool, one click each.
    if layer == Layer::Life {
        let tool = world.resource::<Tools>().tool;
        let line = life::click(world, tool, at).unwrap_or_else(|e| e);
        world.resource_mut::<Told>().0 = line;
        return;
    }
    let tool = world.resource::<Tools>().tool;
    // Option or Alt takes a cell's look with any tool that paints.
    let alt = world
        .resource::<ButtonInput<KeyCode>>()
        .any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);
    let objects = layer == Layer::Objects;
    let told = match tool {
        Tool::Select => return,
        _ if alt && layer != Layer::Stamps => click_with(world, Tool::Pick, at, None),
        Tool::Pick | Tool::Fill => click(world, at, None),
        Tool::Brush if layer == Layer::Stamps => click(world, at, None),
        Tool::Brush => {
            begin(world, at);
            let size = world.resource::<Tools>().size;
            let cells = paint::square(at, size);
            let painted = if objects {
                objects::apply(world, &cells, size == 1)
            } else {
                apply(world, &cells)
            };
            if painted.is_ok() {
                let mut gesture = world.resource_mut::<Gesture>();
                gesture.active = true;
                gesture.last = Some(at);
            } else {
                edits::finish(world);
            }
            painted.map(|_| String::new())
        }
        Tool::Rectangle => {
            let mut gesture = world.resource_mut::<Gesture>();
            gesture.active = true;
            gesture.anchor = Some(at);
            gesture.last = Some(at);
            Ok(String::new())
        }
    };
    match told {
        Ok(line) if line.is_empty() => {}
        Ok(line) | Err(line) => world.resource_mut::<Told>().0 = line,
    }
}

/// Carries a gesture on as the pointer moves, and ends it as the button comes up, wherever the
/// pointer is.
fn drag(world: &mut World) {
    if !world.resource::<Gesture>().active {
        return;
    }
    let hover = world.resource::<Hover>().0.cell;
    let held = world
        .resource::<ButtonInput<MouseButton>>()
        .pressed(MouseButton::Left);
    let tool = world.resource::<Tools>().tool;
    let last = world.resource::<Gesture>().last;
    if tool == Tool::Brush
        && let (Some(to), Some(from)) = (hover, last)
        && to != from
    {
        let size = world.resource::<Tools>().size;
        if world.resource::<Tools>().layer == Layer::Objects && size == 1 {
            // One object on each cell crossed: a fence's row.
            for along in paint::line(from, to).into_iter().skip(1) {
                let _ = objects::apply(world, &[along], true);
            }
        } else {
            let mut cells = Vec::new();
            for along in paint::line(from, to).into_iter().skip(1) {
                cells.extend(paint::square(along, size));
            }
            let _ = apply(world, &cells);
        }
    }
    if let Some(to) = hover {
        world.resource_mut::<Gesture>().last = Some(to);
    }
    if held {
        return;
    }
    let gesture = std::mem::take(&mut *world.resource_mut::<Gesture>());
    match tool {
        Tool::Rectangle => {
            if let (Some(anchor), Some(to)) = (gesture.anchor, gesture.last) {
                match click(world, anchor, Some(to)) {
                    Ok(line) | Err(line) => world.resource_mut::<Told>().0 = line,
                }
            }
        }
        _ => edits::finish(world),
    }
}

/// The tools' keys.
fn keys(
    keys: Res<ButtonInput<KeyCode>>,
    mut tools: ResMut<Tools>,
    mut overlays: ResMut<Overlays>,
    edits: Res<Edits>,
) {
    let command = keys.any_pressed([
        KeyCode::SuperLeft,
        KeyCode::SuperRight,
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
    ]);
    if command || edits.closing {
        return;
    }
    for tool in Tool::ALL {
        if keys.just_pressed(tool.key()) {
            tools.tool = tool;
        }
    }
    for layer in Layer::ALL {
        if keys.just_pressed(layer.key()) {
            tools.set_layer(layer, &mut overlays);
        }
    }
    if keys.just_pressed(KeyCode::BracketLeft) {
        tools.size = tools.size.saturating_sub(1).max(1);
    }
    if keys.just_pressed(KeyCode::BracketRight) {
        tools.size = (tools.size + 1).min(MOST_SIZE);
    }
}

pub struct ToolsPlugin;

impl Plugin for ToolsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Tools>()
            .init_resource::<Gesture>()
            .add_systems(
                Update,
                (
                    keys.in_set(frame::Menus),
                    press.in_set(frame::Control),
                    drag,
                )
                    .chain()
                    .run_if(in_state(AppState::Editor)),
            );
    }
}
