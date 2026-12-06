//! The map's operations, one set for every way in: the editor's window and console, the
//! command-line program and the agents' MCP server all run these, so that what one can do the
//! others can, under the same rules. A request is JSON, `{"op": name, …}` ([`Request`]); a reply
//! is JSON and the pictures the operation made ([`Reply`]). What differs between the ways in —
//! where the sectors come from, what shows a change, how a game or a true view is had — is the
//! [`Env`]'s.
//!
//! Every edit — a paint of the cells, a change of the land's heights or light, a liquid laid or
//! taken off (`relief`), objects placed, scattered, moved, copied or taken away (`objects`), an
//! area made, changed or taken away (`areas`), a piece of the map copied or a stamp laid
//! (`pieces`) — is one step to undo, made in the author's name, recorded in the journal, kept on disk as unsaved
//! until saved; an edit can be tried first (`dry_run`) and is held to [`MOST_CELLS`] cells and
//! [`MOST_OBJECTS`] objects unless `confirm_large`; a revert must be confirmed; an agent saves
//! only where the project lets agents save.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use opensacred_data::texture::Rgba;
use opensacred_data::world::{Cell, DIAMONDS, Sector, StaticObject, World};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::areas;
use crate::catalog::{Art, Catalog, Kind, LIQUIDS};
use crate::coords::GlobalCell;
use crate::describe;
use crate::doc::{At, Doc, YOU, sectors_of};
use crate::history::{self, AreaChange, Change, Entry, ObjectsChange, SectorChange};
use crate::inspect::{self, NATURE_COLOURS, NATURE_LETTERS, NATURES};
use crate::life;
use crate::objects::{self, Done, Group, ObjectCatalog, ObjectType, Picture, Slot};
use crate::paint::{self, Look, Paint, Way};
use crate::pieces::{self, Parts, Pasted};
use crate::project::Project;
use crate::relief::{self, Land, MATERIALS, Water};
use crate::schematic::{self, Region};
use crate::validate;
use crate::workspace;

/// The most cells a paint changes unless confirmed, and confirmed.
pub const MOST_CELLS: usize = 65_536;
pub const MOST_CONFIRMED: usize = 1 << 20;
/// The most items a list answers.
pub const MOST_LISTED: usize = 500;
/// The most objects an edit places, moves or takes away unless confirmed, and confirmed.
pub const MOST_OBJECTS: usize = 5_000;
pub const MOST_OBJECTS_CONFIRMED: usize = 100_000;
/// The pictures a catalog's sheet holds at most, their side and the sheet's columns.
const MOST_PICTURES: usize = 48;
const PICTURE: usize = 96;
const PICTURE_COLUMNS: usize = 8;

/// What an operation needs of the place it runs in.
pub trait Env {
    /// The world's index.
    fn world(&self) -> &World;
    /// Sector `at` as saved, or as the assets have it.
    fn base(&self, at: At) -> Option<Arc<Sector>>;
    /// The tile sets, with their colours.
    fn catalog(&mut self) -> Result<Arc<Catalog>, String>;
    /// The name of the static objects' type `kind`.
    fn name(&self, kind: u32) -> Option<String>;
    /// The types of the objects, with their looks and footprints.
    fn objects(&mut self) -> Result<Arc<ObjectCatalog>, String>;
    /// The image a type's picture is cut from, decoded.
    fn picture(&self, picture: Picture) -> Option<Rgba>;
    /// The name of the music of sound id `id` (`MUSIC_WOOD01`).
    fn music_name(&self, id: u32) -> Option<String>;
    /// The creatures', items' and chests' types that the map's life may place.
    fn life_catalog(&mut self) -> Result<Arc<life::Catalog>, String>;
    /// Who makes the operations: `you` in the editor's window, else an agent's name.
    fn author(&self) -> &str;
    fn project(&self) -> &Project;
    /// After the document changed the sectors `sectors`: keeps them, and shows them.
    fn changed(&mut self, doc: &Doc, sectors: &[At]) -> Result<(), String>;
    /// After the sectors `sectors` went back to their files: reads them again where shown.
    fn reread(&mut self, sectors: &[At]);
    /// A true view of the world, as the game draws it, as a PNG.
    fn view(&mut self, view: &ViewRequest) -> Result<Vec<u8>, String>;
    /// Starts a game of the map at the area `area`.
    fn playtest(&mut self, area: At, visible: bool) -> Result<Value, String>;
    /// Runs a command of the game started, answering its lines.
    fn game(&mut self, line: &str) -> Result<Vec<String>, String>;
}

/// What an operation answers: its JSON, and the pictures it made, PNG files.
#[derive(Debug, Default)]
pub struct Reply {
    pub value: Value,
    pub images: Vec<Vec<u8>>,
}

impl Reply {
    fn of(value: Value) -> Self {
        Self {
            value,
            images: Vec::new(),
        }
    }
}

/// A nature by its number or its name ("grass", "stone road").
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum NatureRef {
    Number(u8),
    Name(String),
}

impl NatureRef {
    fn resolve(&self) -> Result<u8, String> {
        match self {
            Self::Number(n) if usize::from(*n) < NATURES.len() => Ok(*n),
            Self::Number(n) => Err(format!("no ground type {n}: 0 to 15")),
            Self::Name(name) => {
                let wanted = name.trim().to_lowercase().replace(['_', '-'], " ");
                (0u8..)
                    .zip(NATURES)
                    .find(|(_, known)| known.to_lowercase() == wanted)
                    .map(|(n, _)| n)
                    .ok_or_else(|| {
                        format!("no ground type {name:?}: one of {}", NATURES.join(", "))
                    })
            }
        }
    }
}

/// A liquid material by its number or its name ("water", "lava a", "swamp water").
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum MaterialRef {
    Number(u8),
    Name(String),
}

impl MaterialRef {
    fn resolve(&self) -> Result<u8, String> {
        let found = match self {
            Self::Number(n) => (usize::from(*n) < MATERIALS.len()).then_some(*n),
            Self::Name(name) => relief::material_named(name),
        };
        found.ok_or_else(|| {
            format!(
                "no liquid material {self:?}: one of {}",
                MATERIALS.map(|m| m.name).join(", ")
            )
        })
    }
}

/// What the water tool does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaterAction {
    #[default]
    Add,
    Remove,
}

/// How a cell may be walked, by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WayName {
    Walkable,
    Arrows,
    Solid,
}

impl WayName {
    fn way(self) -> Way {
        match self {
            Self::Walkable => Way::Walkable,
            Self::Arrows => Way::ArrowsPass,
            Self::Solid => Way::Solid,
        }
    }
}

fn way_name(way: Way) -> &'static str {
    match way {
        Way::Walkable => "walkable",
        Way::ArrowsPass => "arrows",
        Way::Solid => "solid",
    }
}

/// What a paint lays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerName {
    Tiles,
    Blends,
    Blocked,
    Ground,
    Settlement,
}

/// What a paint lays, and with what.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaintSpec {
    pub layer: LayerName,
    /// A tile set, laid by its pattern (tiles and blends).
    #[serde(default)]
    pub tile_set: Option<u32>,
    /// A single tile, sheet × 18 + diamond (tiles and blends).
    #[serde(default)]
    pub tile: Option<u32>,
    /// A cell whose whole look the tiles take (tiles).
    #[serde(default)]
    pub look_from: Option<[i64; 2]>,
    /// Whether the tiles keep the cells' blends.
    #[serde(default)]
    pub keep_blends: bool,
    /// The blends' mask, a tile of a sheet of masks; none for a decal.
    #[serde(default)]
    pub mask: Option<u32>,
    /// Whether the blends are taken off instead.
    #[serde(default)]
    pub erase: bool,
    #[serde(default)]
    pub way: Option<WayName>,
    #[serde(default)]
    pub nature: Option<NatureRef>,
    #[serde(default)]
    pub settlement: Option<bool>,
}

fn one() -> u8 {
    1
}

/// The cells a paint covers.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Shape {
    Cells {
        cells: Vec<[i64; 2]>,
    },
    Rectangle {
        from: [i64; 2],
        to: [i64; 2],
    },
    Line {
        from: [i64; 2],
        to: [i64; 2],
        #[serde(default = "one")]
        width: u8,
    },
    Polygon {
        points: Vec<[i64; 2]>,
    },
    Fill {
        from: [i64; 2],
    },
    Brush {
        at: [i64; 2],
        #[serde(default = "one")]
        size: u8,
    },
    Stroke {
        points: Vec<[i64; 2]>,
        #[serde(default = "one")]
        size: u8,
    },
}

/// What the cells a query finds share; every criterion given must hold.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Match {
    #[serde(default)]
    pub nature: Option<NatureRef>,
    #[serde(default)]
    pub way: Option<WayName>,
    #[serde(default)]
    pub tile_set: Option<u32>,
    #[serde(default)]
    pub settlement: Option<bool>,
    #[serde(default)]
    pub door: Option<bool>,
    /// Whether the cell's ground carries a special code (teleport, stairs, entrance, exit).
    #[serde(default)]
    pub special: Option<bool>,
    /// Whether the cell has overlays.
    #[serde(default)]
    pub blends: Option<bool>,
    /// Whether the cell differs from what was saved.
    #[serde(default)]
    pub changed: Option<bool>,
}

/// Which tile sets a list gives.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TileKind {
    #[default]
    Ground,
    Blend,
    Decal,
    Mask,
}

/// What a diagram map shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenderMode {
    /// The cells' tile sets' colours.
    #[default]
    Tiles,
    Ground,
    Blocked,
    Heights,
    /// The corners' light, the ground's shading.
    Light,
    /// What differs from what was saved, over the ground dimmed.
    Changes,
    Settlement,
    /// The cells' objects by their groups, over the ground dimmed.
    Objects,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    #[default]
    Png,
    Text,
}

/// An object of the world: its cell, and its place among the cell's objects (`objects_list`
/// gives it).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectRef {
    pub cell: [i64; 2],
    #[serde(default)]
    pub slot: usize,
}

/// Which objects an edit takes: those named, and every object of a region of a type, a group or
/// a query if given; a building's own never.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Select {
    #[serde(default)]
    pub objects: Vec<ObjectRef>,
    #[serde(default)]
    pub from: Option<[i64; 2]>,
    #[serde(default)]
    pub to: Option<[i64; 2]>,
    #[serde(default, rename = "type")]
    pub kind: Option<u32>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub query: Option<String>,
}

/// A type of object: its number, or its number and a miniature's variant.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(untagged)]
pub enum TypeRef {
    Number(u32),
    Full {
        #[serde(rename = "type")]
        kind: u32,
        #[serde(default)]
        variant: u16,
    },
}

impl TypeRef {
    fn resolve(self, catalog: &ObjectCatalog) -> Result<&ObjectType, String> {
        let (kind, variant) = match self {
            Self::Number(kind) => (kind, 0),
            Self::Full { kind, variant } => (kind, variant),
        };
        catalog.get(kind, variant).ok_or_else(|| {
            format!("no type {kind} variant {variant} the tools place: objects_catalog lists them")
        })
    }
}

/// A group by its name.
fn group_of(name: Option<&str>) -> Result<Option<Group>, String> {
    name.map(|name| {
        Group::named(name).ok_or_else(|| {
            format!(
                "no group {name:?}: one of {}",
                Group::ALL.map(Group::name).join(", ")
            )
        })
    })
    .transpose()
}

/// A true view: the world about a cell as the game draws it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViewRequest {
    pub at: [i64; 2],
    #[serde(default)]
    pub zoom: Option<f32>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    /// A tint over the cells: blocked, ground, heights, special or settlement.
    #[serde(default)]
    pub tint: Option<String>,
}

/// A request.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Describe {},
    ProjectStatus {},
    AreaInfo {
        area: [u32; 2],
    },
    CellGet {
        cell: [i64; 2],
    },
    CellsQuery {
        from: [i64; 2],
        to: [i64; 2],
        #[serde(default, rename = "match")]
        matching: Match,
        #[serde(default)]
        limit: Option<usize>,
    },
    ObjectsList {
        from: [i64; 2],
        to: [i64; 2],
        #[serde(default)]
        limit: Option<usize>,
        #[serde(default, rename = "type")]
        kind: Option<u32>,
        #[serde(default)]
        group: Option<String>,
        #[serde(default)]
        query: Option<String>,
    },
    ObjectsCatalog {
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        group: Option<String>,
        #[serde(default)]
        offset: Option<usize>,
        #[serde(default)]
        limit: Option<usize>,
        #[serde(default)]
        picture: bool,
    },
    ObjectPlace {
        #[serde(default, rename = "type")]
        kind: Option<u32>,
        #[serde(default)]
        variant: Option<u16>,
        #[serde(default)]
        types: Vec<TypeRef>,
        #[serde(default)]
        at: Option<[i64; 2]>,
        #[serde(default)]
        shape: Option<Shape>,
        #[serde(default)]
        density: Option<f32>,
        #[serde(default)]
        seed: Option<u64>,
        #[serde(default)]
        block: Option<bool>,
        #[serde(default)]
        dry_run: bool,
        #[serde(default)]
        confirm_large: bool,
    },
    ObjectMove {
        select: Select,
        by: [i64; 2],
        #[serde(default)]
        block: Option<bool>,
        #[serde(default)]
        dry_run: bool,
        #[serde(default)]
        confirm_large: bool,
    },
    ObjectCopy {
        select: Select,
        by: [i64; 2],
        #[serde(default)]
        block: Option<bool>,
        #[serde(default)]
        dry_run: bool,
        #[serde(default)]
        confirm_large: bool,
    },
    ObjectDelete {
        select: Select,
        #[serde(default)]
        unblock: Option<bool>,
        #[serde(default)]
        dry_run: bool,
        #[serde(default)]
        confirm_large: bool,
    },
    TilesList {
        #[serde(default)]
        kind: TileKind,
        #[serde(default)]
        nature: Option<NatureRef>,
        #[serde(default)]
        colour: Option<String>,
        #[serde(default)]
        offset: Option<usize>,
        #[serde(default)]
        limit: Option<usize>,
    },
    TileDescribe {
        tile_set: u32,
    },
    Paint {
        paint: PaintSpec,
        shape: Shape,
        #[serde(default)]
        dry_run: bool,
        #[serde(default)]
        confirm_large: bool,
    },
    TerrainRaise {
        shape: Shape,
        #[serde(default)]
        amount: Option<i32>,
        #[serde(default)]
        soft: Option<u8>,
        #[serde(default)]
        keep_buildings: Option<bool>,
        #[serde(default)]
        dry_run: bool,
        #[serde(default)]
        confirm_large: bool,
    },
    TerrainLower {
        shape: Shape,
        #[serde(default)]
        amount: Option<i32>,
        #[serde(default)]
        soft: Option<u8>,
        #[serde(default)]
        keep_buildings: Option<bool>,
        #[serde(default)]
        dry_run: bool,
        #[serde(default)]
        confirm_large: bool,
    },
    TerrainSmooth {
        shape: Shape,
        #[serde(default)]
        strength: Option<f32>,
        #[serde(default)]
        passes: Option<u8>,
        #[serde(default)]
        soft: Option<u8>,
        #[serde(default)]
        keep_buildings: Option<bool>,
        #[serde(default)]
        dry_run: bool,
        #[serde(default)]
        confirm_large: bool,
    },
    TerrainFlatten {
        shape: Shape,
        #[serde(default)]
        height: Option<i32>,
        #[serde(default)]
        soft: Option<u8>,
        #[serde(default)]
        keep_buildings: Option<bool>,
        #[serde(default)]
        dry_run: bool,
        #[serde(default)]
        confirm_large: bool,
    },
    LightPaint {
        shape: Shape,
        #[serde(default)]
        light: Option<u8>,
        #[serde(default)]
        darken: Option<u8>,
        #[serde(default)]
        lighten: Option<u8>,
        #[serde(default)]
        smooth: Option<f32>,
        #[serde(default)]
        soft: Option<u8>,
        #[serde(default)]
        dry_run: bool,
        #[serde(default)]
        confirm_large: bool,
    },
    WaterPaint {
        shape: Shape,
        #[serde(default)]
        action: WaterAction,
        #[serde(default)]
        slot: Option<u8>,
        #[serde(default)]
        depth: Option<i32>,
        #[serde(default)]
        walkable: bool,
        #[serde(default)]
        nature: Option<NatureRef>,
        #[serde(default)]
        material: Option<MaterialRef>,
        #[serde(default)]
        keep_buildings: Option<bool>,
        #[serde(default)]
        dry_run: bool,
        #[serde(default)]
        confirm_large: bool,
    },
    Undo {},
    Redo {},
    History {
        #[serde(default)]
        count: Option<usize>,
    },
    Validate {},
    Save {},
    Revert {
        #[serde(default)]
        confirm: bool,
    },
    Backups {},
    Restore {
        backup: String,
        #[serde(default)]
        confirm: bool,
    },
    Diff {},
    Render {
        from: [i64; 2],
        to: [i64; 2],
        #[serde(default)]
        mode: RenderMode,
        #[serde(default)]
        format: Format,
        #[serde(default)]
        cell_pixels: Option<u32>,
    },
    View(ViewRequest),
    Playtest {
        area: [u32; 2],
        #[serde(default)]
        visible: bool,
    },
    GameCell {
        cell: [i64; 2],
    },
    AreasList {},
    AreaCreate {
        area: [u32; 2],
        #[serde(default)]
        like: Option<[u32; 2]>,
        #[serde(default)]
        tile_set: Option<u32>,
        #[serde(default)]
        nature: Option<NatureRef>,
        #[serde(default)]
        dry_run: bool,
    },
    AreaSet {
        area: [u32; 2],
        #[serde(default)]
        like: Option<[u32; 2]>,
        #[serde(default)]
        music: Option<MusicRef>,
        #[serde(default)]
        region: Option<u8>,
        #[serde(default)]
        weather_from: Option<[u32; 2]>,
        #[serde(default)]
        dungeon: Option<bool>,
        #[serde(default)]
        ambience: Option<u8>,
        #[serde(default)]
        dry_run: bool,
    },
    AreaDelete {
        area: [u32; 2],
        #[serde(default)]
        confirm: bool,
    },
    RegionCopy {
        from: [i64; 2],
        to: [i64; 2],
        at: [i64; 2],
        #[serde(default)]
        parts: Parts,
        #[serde(default = "yes")]
        buildings: bool,
        #[serde(default)]
        dry_run: bool,
    },
    StampSave {
        from: [i64; 2],
        to: [i64; 2],
        name: String,
        #[serde(default = "yes")]
        objects: bool,
        #[serde(default = "yes")]
        buildings: bool,
        #[serde(default)]
        replace: bool,
    },
    StampsList {},
    StampApply {
        name: String,
        at: [i64; 2],
        #[serde(default)]
        parts: Parts,
        #[serde(default)]
        dry_run: bool,
    },
    StampDelete {
        name: String,
        #[serde(default)]
        confirm: bool,
    },
    LifeCatalog {
        /// creature, item or chest; all where none.
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        query: Option<String>,
        /// The creatures that are the heroes' foes as they are made, or those that are not.
        #[serde(default)]
        foe: Option<bool>,
        #[serde(default = "twenty")]
        limit: usize,
        #[serde(default)]
        offset: usize,
    },
    LifeList {
        #[serde(default)]
        from: Option<[i64; 2]>,
        #[serde(default)]
        to: Option<[i64; 2]>,
        #[serde(default)]
        kind: Option<String>,
    },
    CreatureAdd {
        #[serde(rename = "type")]
        kind: u32,
        at: [i64; 2],
        #[serde(default = "one_creature")]
        count: usize,
        #[serde(default)]
        level: Option<u32>,
        #[serde(default)]
        boss: bool,
        #[serde(default)]
        hostile: Option<bool>,
        #[serde(default)]
        heading: u16,
        #[serde(default)]
        floor: u8,
        #[serde(default)]
        seed: u64,
        #[serde(default)]
        dry_run: bool,
    },
    ItemAdd {
        #[serde(rename = "type")]
        kind: u32,
        at: [i64; 2],
        #[serde(default)]
        floor: u8,
        #[serde(default)]
        dry_run: bool,
    },
    ChestAdd {
        #[serde(rename = "type", default)]
        kind: Option<u32>,
        at: [i64; 2],
        #[serde(default)]
        items: Vec<u32>,
        #[serde(default)]
        value: Option<i32>,
        #[serde(default)]
        randoms: u32,
        #[serde(default)]
        floor: u8,
        #[serde(default)]
        dry_run: bool,
    },
    PortalAdd {
        from: [i64; 2],
        to: [i64; 2],
        #[serde(default = "yes")]
        both_ways: bool,
        #[serde(default)]
        from_floor: u8,
        #[serde(default)]
        to_floor: u8,
        #[serde(default)]
        dry_run: bool,
    },
    LifeMove {
        ids: Vec<u32>,
        by: [i64; 2],
        #[serde(default)]
        dry_run: bool,
    },
    LifeDelete {
        #[serde(default)]
        ids: Vec<u32>,
        #[serde(default)]
        from: Option<[i64; 2]>,
        #[serde(default)]
        to: Option<[i64; 2]>,
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        dry_run: bool,
    },
}

fn twenty() -> usize {
    20
}

fn one_creature() -> usize {
    1
}

fn yes() -> bool {
    true
}

/// A music by its sound id or its name (`MUSIC_WOOD01`, `wood01`).
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum MusicRef {
    Number(u32),
    Name(String),
}

impl MusicRef {
    fn resolve(&self, env: &dyn Env) -> Result<u32, String> {
        let choices = areas::choices(env.world());
        match self {
            Self::Number(id) => Ok(*id),
            Self::Name(name) => {
                let wanted = name.trim().to_uppercase();
                choices
                    .music
                    .iter()
                    .map(|c| c.value)
                    .find(|&id| {
                        env.music_name(id).is_some_and(|known| {
                            known == wanted || known == format!("MUSIC_{wanted}")
                        })
                    })
                    .ok_or_else(|| {
                        format!("no music {name:?} the areas play: areas_list names them")
                    })
            }
        }
    }
}

impl Request {
    /// The operation's name.
    fn name(&self) -> &'static str {
        match self {
            Self::Describe {} => "describe",
            Self::ProjectStatus {} => "project_status",
            Self::AreaInfo { .. } => "area_info",
            Self::CellGet { .. } => "cell_get",
            Self::CellsQuery { .. } => "cells_query",
            Self::ObjectsList { .. } => "objects_list",
            Self::ObjectsCatalog { .. } => "objects_catalog",
            Self::ObjectPlace { .. } => "object_place",
            Self::ObjectMove { .. } => "object_move",
            Self::ObjectCopy { .. } => "object_copy",
            Self::ObjectDelete { .. } => "object_delete",
            Self::TilesList { .. } => "tiles_list",
            Self::TileDescribe { .. } => "tile_describe",
            Self::Paint { .. } => "paint",
            Self::TerrainRaise { .. } => "terrain_raise",
            Self::TerrainLower { .. } => "terrain_lower",
            Self::TerrainSmooth { .. } => "terrain_smooth",
            Self::TerrainFlatten { .. } => "terrain_flatten",
            Self::LightPaint { .. } => "light_paint",
            Self::WaterPaint { .. } => "water_paint",
            Self::Undo {} => "undo",
            Self::Redo {} => "redo",
            Self::History { .. } => "history",
            Self::Validate {} => "validate",
            Self::Save {} => "save",
            Self::Revert { .. } => "revert",
            Self::Backups {} => "backups",
            Self::Restore { .. } => "restore",
            Self::Diff {} => "diff",
            Self::Render { .. } => "render",
            Self::View(_) => "view",
            Self::Playtest { .. } => "playtest",
            Self::GameCell { .. } => "game_cell",
            Self::AreasList {} => "areas_list",
            Self::AreaCreate { .. } => "area_create",
            Self::AreaSet { .. } => "area_set",
            Self::AreaDelete { .. } => "area_delete",
            Self::RegionCopy { .. } => "region_copy",
            Self::StampSave { .. } => "stamp_save",
            Self::StampsList {} => "stamps_list",
            Self::StampApply { .. } => "stamp_apply",
            Self::StampDelete { .. } => "stamp_delete",
            Self::LifeCatalog { .. } => "life_catalog",
            Self::LifeList { .. } => "life_list",
            Self::CreatureAdd { .. } => "creature_add",
            Self::ItemAdd { .. } => "item_add",
            Self::ChestAdd { .. } => "chest_add",
            Self::PortalAdd { .. } => "portal_add",
            Self::LifeMove { .. } => "life_move",
            Self::LifeDelete { .. } => "life_delete",
        }
    }
}

fn cell_of([x, y]: [i64; 2]) -> GlobalCell {
    GlobalCell::new(x, y)
}

fn json_cell(cell: GlobalCell) -> Value {
    json!([cell.x, cell.y])
}

fn json_area((x, y): At) -> Value {
    json!([x, y])
}

/// The cells of the world as the document and the saved sectors have them, read as needed.
struct Cells<'a> {
    doc: &'a Doc,
    env: &'a dyn Env,
    read: RefCell<HashMap<At, Option<Arc<Sector>>>>,
}

impl<'a> Cells<'a> {
    fn new(doc: &'a Doc, env: &'a dyn Env) -> Self {
        Self {
            doc,
            env,
            read: RefCell::new(HashMap::new()),
        }
    }

    /// Sector `at` as edited, else as saved.
    fn sector(&self, at: At) -> Option<Arc<Sector>> {
        if let Some(sector) = self.doc.sector(at) {
            return Some(Arc::clone(sector));
        }
        self.read
            .borrow_mut()
            .entry(at)
            .or_insert_with(|| self.env.base(at))
            .clone()
    }

    fn cell(&self, cell: GlobalCell) -> Option<Cell> {
        self.sector(cell.sector()?)?
            .cells
            .get(cell.index())
            .cloned()
    }

    /// The cell as saved, for what changed.
    fn saved(&self, cell: GlobalCell) -> Option<Cell> {
        let at = cell.sector()?;
        let sector = self
            .read
            .borrow_mut()
            .entry(at)
            .or_insert_with(|| self.env.base(at))
            .clone()?;
        sector.cells.get(cell.index()).cloned()
    }
}

/// What a cell is, for an agent.
fn cell_json(cell: GlobalCell, data: &Cell) -> Value {
    let nature = inspect::nature(data);
    json!({
        "cell": json_cell(cell),
        "area": cell.sector().map(json_area),
        "tile": data.tile,
        "tile_set": data.tile / DIAMONDS,
        "diamond": data.tile % DIAMONDS,
        "blends": data.overlays.iter().map(|o| json!({"tile": o.art, "mask": o.mask})).collect::<Vec<_>>(),
        "nature": NATURES[usize::from(nature)],
        "nature_number": nature,
        "code": data.ground & 0xF,
        "special": inspect::special(data),
        "way": way_name(Way::of(data)),
        "walkable": inspect::walkable(data),
        "settlement": data.flags & 0x2 != 0,
        "door": data.flags & 0x4 != 0,
        "building": data.flags & 0x1 != 0,
        "heights": data.heights,
        "standing_heights": data.heights2,
        "light": data.light,
    })
}

/// What a step did, for an agent.
fn step_json(
    label: &str,
    author: &str,
    changes: &[Change],
    areas: &[AreaChange],
    objects: &[ObjectsChange],
    whole: &[SectorChange],
) -> Value {
    let sectors: Vec<Value> = {
        let mut at: Vec<At> = changes
            .iter()
            .filter_map(|c| c.cell().sector())
            .chain(areas.iter().map(|a| (a.x, a.y)))
            .chain(objects.iter().map(|o| (o.x, o.y)))
            .chain(whole.iter().map(SectorChange::at))
            .collect();
        at.sort_unstable();
        at.dedup();
        at.into_iter().map(json_area).collect()
    };
    let mut value = json!({
        "label": label,
        "author": author,
        "cells": changes.len(),
        "areas": sectors,
        "by_kind": kinds(changes.iter().map(|c| (&c.before, &c.after))),
    });
    let of = |pick: &dyn Fn(&SectorChange) -> bool| -> Vec<Value> {
        whole
            .iter()
            .filter(|c| pick(c))
            .map(|c| json_area(c.at()))
            .collect()
    };
    let made = of(&|c| {
        matches!(
            c,
            SectorChange::Whole {
                before: None,
                after: Some(_),
                ..
            }
        )
    });
    let gone = of(&|c| {
        matches!(
            c,
            SectorChange::Whole {
                before: Some(_),
                after: None,
                ..
            }
        )
    });
    let entries = of(&|c| matches!(c, SectorChange::Entry { .. }));
    let buildings = of(&|c| matches!(c, SectorChange::Buildings { .. }));
    for (key, list) in [
        ("areas_made", made),
        ("areas_taken_away", gone),
        ("areas_properties_changed", entries),
        ("buildings_changed_in", buildings),
    ] {
        if !list.is_empty() {
            value[key] = json!(list);
        }
    }
    if !objects.is_empty() {
        value["objects_changed_in"] = json!(
            objects
                .iter()
                .map(|o| json_area((o.x, o.y)))
                .collect::<Vec<_>>()
        );
    }
    if !areas.is_empty() {
        value["liquids"] = json!(
            areas
                .iter()
                .map(|a| json!({
                    "area": json_area((a.x, a.y)),
                    "before": a.before.map(relief::material_name),
                    "after": a.after.map(relief::material_name),
                }))
                .collect::<Vec<_>>()
        );
    }
    value
}

/// How many cells changed their tile, blends, nature, way and flags.
fn kinds<'a>(pairs: impl Iterator<Item = (&'a Cell, &'a Cell)>) -> Value {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for (before, after) in pairs {
        for (kind, differs) in [
            ("tile", before.tile != after.tile),
            ("blends", before.overlays != after.overlays),
            ("nature", before.ground >> 4 != after.ground >> 4),
            ("way", Way::of(before) != Way::of(after)),
            ("settlement", (before.flags ^ after.flags) & 0x2 != 0),
            (
                "heights",
                before.heights != after.heights || before.heights2 != after.heights2,
            ),
            ("light", before.light != after.light),
        ] {
            if differs {
                *counts.entry(kind).or_default() += 1;
            }
        }
    }
    json!(counts)
}

/// The paint that `spec` asks for.
fn paint_of(spec: &PaintSpec, catalog: &Catalog, cells: &Cells) -> Result<Paint, String> {
    let art = || -> Result<Art, String> {
        match (spec.tile_set, spec.tile) {
            (Some(set), None) => catalog
                .sheet(set)
                .map(Art::of)
                .ok_or_else(|| format!("the world uses no tile set {set}: see tiles_list")),
            (None, Some(tile)) => {
                if usize::try_from(tile / DIAMONDS)
                    .is_ok_and(|s| s < cells.env.world().sheets.len())
                {
                    Ok(Art::exact(tile))
                } else {
                    Err(format!("no tile {tile}"))
                }
            }
            (Some(_), Some(_)) => Err("give tile_set or tile, not both".to_owned()),
            (None, None) => Err("give tile_set (laid by its pattern) or tile".to_owned()),
        }
    };
    Ok(match spec.layer {
        LayerName::Tiles => {
            if let Some(from) = spec.look_from {
                let data = cells.cell(cell_of(from)).ok_or_else(|| {
                    format!("no cell {},{} to take the look of", from[0], from[1])
                })?;
                Paint::Look(Look::of(&data))
            } else {
                let art = art()?;
                let nature = match &spec.nature {
                    Some(nature) => Some(nature.resolve()?),
                    None => catalog.sheet(art.sheet).map(|s| s.nature),
                };
                Paint::Ground {
                    art,
                    nature,
                    keep_blends: spec.keep_blends,
                }
            }
        }
        LayerName::Blends if spec.erase => Paint::EraseBlends,
        LayerName::Blends => Paint::Blend {
            art: art()?,
            mask: spec.mask,
        },
        LayerName::Blocked => {
            Paint::Way(spec.way.ok_or("give way: walkable, arrows or solid")?.way())
        }
        LayerName::Ground => {
            let nature = spec
                .nature
                .as_ref()
                .ok_or("give nature: a ground type's name or number")?
                .resolve()?;
            if LIQUIDS.contains(&nature) {
                return Err(
                    "water's ground changes with water_paint, which digs its bed too".into(),
                );
            }
            Paint::Nature(nature)
        }
        LayerName::Settlement => Paint::Settlement(spec.settlement.unwrap_or(true)),
    })
}

/// Whether the cell `(x, y)` lies inside the polygon `points`, by the crossings of a ray.
fn in_polygon(points: &[[i64; 2]], x: i64, y: i64) -> bool {
    let mut inside = false;
    let (px, py) = (x as f64, y as f64);
    for (i, a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        let (ax, ay, bx, by) = (a[0] as f64, a[1] as f64, b[0] as f64, b[1] as f64);
        if (ay > py) != (by > py) && px < (bx - ax) * (py - ay) / (by - ay) + ax {
            inside = !inside;
        }
    }
    inside
}

/// The cells `shape` covers, at most `most`; a fill spreads over the cells of the same `key`.
fn shape_cells(
    shape: &Shape,
    key: &dyn Fn(&Cell) -> u64,
    cells: &Cells,
    most: usize,
) -> Result<Vec<GlobalCell>, String> {
    let too_many = |count: usize| {
        format!(
            "{count} cells: more than the {most} a paint may change; give confirm_large to paint \
             up to {MOST_CONFIRMED}, or paint in parts"
        )
    };
    let area = |a: GlobalCell, b: GlobalCell| {
        usize::try_from(((a.x - b.x).abs() + 1) * ((a.y - b.y).abs() + 1)).unwrap_or(usize::MAX)
    };
    let covered = match shape {
        Shape::Cells { cells } => {
            if cells.len() > most {
                return Err(too_many(cells.len()));
            }
            cells.iter().map(|&c| cell_of(c)).collect()
        }
        Shape::Rectangle { from, to } => {
            let (a, b) = (cell_of(*from), cell_of(*to));
            if area(a, b) > most {
                return Err(too_many(area(a, b)));
            }
            paint::rectangle(a, b)
        }
        Shape::Line { from, to, width } => {
            let mut covered = Vec::new();
            for along in paint::line(cell_of(*from), cell_of(*to)) {
                covered.extend(paint::square(along, (*width).max(1)));
            }
            covered
        }
        Shape::Polygon { points } => {
            if points.len() < 3 {
                return Err("a polygon of at least 3 points".into());
            }
            let (x0, x1) = (
                points.iter().map(|p| p[0]).min().unwrap_or(0),
                points.iter().map(|p| p[0]).max().unwrap_or(0),
            );
            let (y0, y1) = (
                points.iter().map(|p| p[1]).min().unwrap_or(0),
                points.iter().map(|p| p[1]).max().unwrap_or(0),
            );
            let bounds = area(GlobalCell::new(x0, y0), GlobalCell::new(x1, y1));
            if bounds > most {
                return Err(too_many(bounds));
            }
            let mut covered: Vec<GlobalCell> = Vec::new();
            for (i, a) in points.iter().enumerate() {
                let b = points[(i + 1) % points.len()];
                covered.extend(paint::line(cell_of(*a), cell_of(b)));
            }
            for y in y0..=y1 {
                for x in x0..=x1 {
                    if in_polygon(points, x, y) {
                        covered.push(GlobalCell::new(x, y));
                    }
                }
            }
            covered
        }
        Shape::Fill { from } => {
            let (filled, cut) = paint::fill(
                cell_of(*from),
                |cell| cells.cell(cell).map(|data| key(&data)),
                most,
            );
            if cut {
                return Err(too_many(most + 1));
            }
            filled
        }
        Shape::Brush { at, size } => paint::square(cell_of(*at), *size),
        Shape::Stroke { points, size } => {
            let mut covered = Vec::new();
            for pair in points.windows(2) {
                for along in paint::line(cell_of(pair[0]), cell_of(pair[1])) {
                    covered.extend(paint::square(along, *size));
                }
            }
            if let [only] = points.as_slice() {
                covered.extend(paint::square(cell_of(*only), *size));
            }
            covered
        }
    };
    let mut covered = covered;
    covered.sort_unstable_by_key(|c| (c.y, c.x));
    covered.dedup();
    if covered.len() > most {
        return Err(too_many(covered.len()));
    }
    Ok(covered)
}

/// Records `told` of the operation `op` in the journal, best effort.
fn journal(env: &dyn Env, op: &str, told: &str, request: &Value) {
    let _ = history::record(
        &env.project().history(),
        &Entry {
            time: history::now(),
            author: env.author().to_owned(),
            op: op.to_owned(),
            told: told.to_owned(),
            request: Some(request.clone()),
        },
    );
}

/// A region from two corners.
fn region(from: [i64; 2], to: [i64; 2]) -> Result<Region, String> {
    Region::new(cell_of(from), cell_of(to)).map_err(|e| e.to_string())
}

/// A soft edge's width, in corners.
fn soft_of(soft: Option<u8>) -> Result<u8, String> {
    let soft = soft.unwrap_or(0);
    if soft > relief::MOST_SOFT {
        return Err(format!("soft {soft}: 0 to {}", relief::MOST_SOFT));
    }
    Ok(soft)
}

/// A share above 0, at most 1.
fn share_of(what: &str, share: f32) -> Result<f32, String> {
    if share > 0.0 && share <= 1.0 {
        Ok(share)
    } else {
        Err(format!("{what} {share}: above 0, at most 1"))
    }
}

/// What a land operation does.
#[derive(Debug, Clone, Copy)]
enum Shaping {
    /// Changes the corners of the cells covered, and of those within `soft` corners of them,
    /// `passes` times.
    Corners { land: Land, passes: u8, soft: u8 },
    /// Lays or takes off a liquid, the slot's material set in the areas covered if given.
    Water {
        water: Water,
        material: Option<(usize, u8)>,
    },
}

/// Sets each cell of `changed` in `doc`, its sector taken from `env` the first time, the objects
/// on a cell whose ground rose or sank lifted with it; answers how many were.
fn put(doc: &mut Doc, env: &dyn Env, changed: Vec<(GlobalCell, Cell)>) -> usize {
    objects::put_land(doc, &|at| env.base(at), changed).1
}

/// Ends the step that the operation `name` made: taken back for a dry run, else kept, shown and
/// journaled; answers what it did, with the `covered` cells of its shape.
fn conclude(
    doc: &mut Doc,
    env: &mut dyn Env,
    name: &str,
    covered: usize,
    dry_run: bool,
    request: &Value,
) -> Result<Reply, String> {
    conclude_told(doc, env, name, covered, dry_run, request, None)
}

/// [`conclude`], the journal's line `told` where it is given.
fn conclude_told(
    doc: &mut Doc,
    env: &mut dyn Env,
    name: &str,
    covered: usize,
    dry_run: bool,
    request: &Value,
    told: Option<String>,
) -> Result<Reply, String> {
    if dry_run {
        let tried = doc.abort();
        let mut value = step_json(
            name,
            env.author(),
            &tried.changes,
            &tried.areas,
            &tried.objects,
            &tried.sectors,
        );
        value["dry_run"] = json!(true);
        value["cells_covered"] = json!(covered);
        if !tried.life.is_empty() {
            value["life"] = life_changes_json(&tried.life);
        }
        return Ok(Reply::of(value));
    }
    let life_changed = doc.pending_life();
    let changes: Vec<Change> = doc
        .pending()
        .iter()
        .filter(|c| c.before != c.after)
        .cloned()
        .collect();
    let areas: Vec<AreaChange> = doc
        .pending_areas()
        .iter()
        .filter(|a| a.before != a.after)
        .copied()
        .collect();
    let objects_changed = doc.pending_objects();
    let whole = doc.pending_sector_changes();
    let touched = doc.pending_sectors();
    doc.end().map_err(|e| format!("{e:#}"))?;
    env.changed(doc, &touched)?;
    let mut value = step_json(
        name,
        env.author(),
        &changes,
        &areas,
        &objects_changed,
        &whole,
    );
    value["cells_covered"] = json!(covered);
    value["undo"] = json!(doc.depth().0);
    if !life_changed.is_empty() {
        value["life"] = life_changes_json(&life_changed);
    }
    let told = told.unwrap_or_else(|| {
        let mut told = if name == "paint" {
            format!("painted {} cells", changes.len())
        } else {
            format!("changed {} cells", changes.len())
        };
        if !areas.is_empty() {
            told.push_str(&format!(" and the liquids of {} areas", areas.len()));
        }
        told
    });
    journal(env, name, &told, request);
    Ok(Reply::of(value))
}

/// How many things of the map's life `changes` placed, changed and took away.
fn life_changes_json(changes: &[life::Change]) -> Value {
    let count = |f: fn(&life::Change) -> bool| changes.iter().filter(|c| f(c)).count();
    json!({
        "placed": count(|c| c.before.is_none()),
        "changed": count(|c| c.before.is_some() && c.after.is_some()),
        "taken_away": count(|c| c.after.is_none()),
    })
}

/// The objects `select` names and those of its region that its filters match; at most `most`.
fn selected(
    doc: &Doc,
    env: &dyn Env,
    catalog: &ObjectCatalog,
    select: &Select,
    most: usize,
) -> Result<Vec<Slot>, String> {
    let mut slots: Vec<Slot> = select
        .objects
        .iter()
        .map(|o| Slot {
            cell: cell_of(o.cell),
            slot: o.slot,
        })
        .collect();
    let group = group_of(select.group.as_deref())?;
    match (select.from, select.to) {
        (Some(from), Some(to)) => {
            let region = region(from, to)?;
            let cells = Cells::new(doc, env);
            each_object(&cells, region, |slot, object| {
                if !objects::locked(object)
                    && kept_by(
                        catalog,
                        env,
                        object,
                        select.kind,
                        group,
                        select.query.as_deref(),
                    )
                {
                    slots.push(slot);
                }
            });
        }
        (None, None) => {
            if select.kind.is_some() || group.is_some() || select.query.is_some() {
                return Err(
                    "type, group and query pick among a region's objects: give from and to".into(),
                );
            }
        }
        _ => return Err("a region takes both from and to".into()),
    }
    slots.sort_unstable();
    slots.dedup();
    if slots.is_empty() {
        return Err(
            "no object selected: objects_list shows a region's objects and their slots".into(),
        );
    }
    if slots.len() > most {
        return Err(format!(
            "{} objects: more than the {most} an edit may take; give confirm_large to take up to \
             {MOST_OBJECTS_CONFIRMED}, or select fewer",
            slots.len()
        ));
    }
    Ok(slots)
}

/// Whether `object` is of type `kind`, of `group` and matches `query`, each where given.
fn kept_by(
    catalog: &ObjectCatalog,
    env: &dyn Env,
    object: &StaticObject,
    kind: Option<u32>,
    group: Option<Group>,
    query: Option<&str>,
) -> bool {
    let ty = catalog.of_object(object);
    kind.is_none_or(|k| object.kind == k)
        && group.is_none_or(|g| ty.is_some_and(|t| t.group == g))
        && query.is_none_or(|q| match ty {
            Some(ty) => ty.matches(q),
            None => env
                .name(object.kind)
                .is_some_and(|name| name.to_lowercase().contains(&q.trim().to_lowercase())),
        })
}

/// Calls `each` on every object of `region`'s cells with its slot, cell by cell.
fn each_object(cells: &Cells, region: Region, mut each: impl FnMut(Slot, &StaticObject)) {
    let first = region.from.sector().unwrap_or((0, 0));
    let last = region.to.sector().unwrap_or((0, 0));
    for sy in first.1..=last.1 {
        for sx in first.0..=last.0 {
            let Some(sector) = cells.sector((sx, sy)) else {
                continue;
            };
            let mut slot = 0;
            let mut previous = None;
            for object in &sector.statics {
                if previous == Some(object.cell) {
                    slot += 1;
                } else {
                    slot = 0;
                    previous = Some(object.cell);
                }
                let index = i64::from(object.cell);
                let cell = GlobalCell::new(
                    i64::from(sx) * 64 + index % 64,
                    i64::from(sy) * 64 + index / 64,
                );
                if (region.from.x..=region.to.x).contains(&cell.x)
                    && (region.from.y..=region.to.y).contains(&cell.y)
                {
                    each(Slot { cell, slot }, object);
                }
            }
        }
    }
}

/// An object of the world, for an agent.
fn object_json(
    catalog: Option<&ObjectCatalog>,
    env: &dyn Env,
    slot: Slot,
    object: &StaticObject,
) -> Value {
    let ty = catalog.and_then(|c| c.of_object(object));
    let mut value = json!({
        "cell": json_cell(slot.cell),
        "slot": slot.slot,
        "type": object.kind,
        "name": env.name(object.kind),
        "group": ty.map(|t| t.group.name()),
        "flags": object.flags,
        "screen": [object.x, object.y],
        "locked": objects::locked(object),
    });
    if let Some(ty) = ty.filter(|t| t.miniature()) {
        value["variant"] = json!(ty.variant);
    }
    if !object.children.is_empty() {
        value["attached"] = json!(object.children.len());
    }
    value
}

/// A type of object, for an agent.
fn type_json(ty: &ObjectType) -> Value {
    json!({
        "type": ty.kind,
        "variant": ty.variant,
        "name": ty.label(),
        "words": ty.words,
        "group": ty.group.name(),
        "uses": ty.uses,
        "size": ty.size,
        "blocks": ty.way.map(way_name),
        "footprint_cells": ty.footprint.len(),
        "ground_decals": ty.stamp.len(),
    })
}

/// A sheet of the pictures of `types`, as a PNG.
fn pictures(env: &dyn Env, types: &[&ObjectType]) -> Result<Vec<u8>, String> {
    let mut images: HashMap<Picture, Option<Rgba>> = HashMap::new();
    let blank = vec![0u8; PICTURE * PICTURE * 4];
    let drawn: Vec<Vec<u8>> = types
        .iter()
        .map(|ty| {
            let Some((picture, region)) = ty.picture() else {
                return blank.clone();
            };
            images
                .entry(picture)
                .or_insert_with(|| env.picture(picture))
                .as_ref()
                .map_or_else(
                    || blank.clone(),
                    |image| objects::thumbnail(image, region, PICTURE),
                )
        })
        .collect();
    objects::contact_sheet(&drawn, PICTURE, PICTURE_COLUMNS).map_err(|e| format!("{e:#}"))
}

/// Ends an edit of the objects: taken back for a dry run or on an error, else kept, shown and
/// journaled.
#[expect(
    clippy::too_many_arguments,
    reason = "an edit's outcome and those every edit takes"
)]
fn conclude_objects(
    doc: &mut Doc,
    env: &mut dyn Env,
    name: &str,
    verb: &str,
    outcome: Result<(), String>,
    done: &Done,
    dry_run: bool,
    request: &Value,
) -> Result<Reply, String> {
    if let Err(e) = outcome {
        doc.abort();
        return Err(e);
    }
    let count = done.objects.len().max(if verb == "removed" {
        doc.pending_objects()
            .iter()
            .map(|o| o.before.len().saturating_sub(o.after.len()))
            .sum()
    } else {
        0
    });
    let told = format!(
        "{verb} {count} objects{}{}",
        if done.blocked > 0 {
            format!(", blocked {} cells", done.blocked)
        } else {
            String::new()
        },
        if done.freed > 0 {
            format!(", freed {} cells", done.freed)
        } else {
            String::new()
        },
    ) + &if done.painted > 0 {
        format!(", changed the decals of {} cells", done.painted)
    } else {
        String::new()
    };
    let mut reply = conclude_told(doc, env, name, 0, dry_run, request, Some(told.clone()))?;
    let value = &mut reply.value;
    if let Some(object) = value.as_object_mut() {
        object.remove("cells_covered");
    }
    value["told"] = json!(told);
    value[verb] = json!(count);
    value["objects"] = json!(
        done.objects
            .iter()
            .take(MOST_LISTED)
            .map(|s| json!({"cell": json_cell(s.cell), "slot": s.slot}))
            .collect::<Vec<_>>()
    );
    value["cells_blocked"] = json!(done.blocked);
    value["cells_freed"] = json!(done.freed);
    value["cells_decals_changed"] = json!(done.painted);
    Ok(reply)
}

/// Runs the land operation `name`: `shaping` over the cells `shape` covers, at most `most`; the
/// buildings' corners and cells kept while `keep`.
#[expect(
    clippy::too_many_arguments,
    reason = "an operation's own arguments and those every edit takes"
)]
fn shape_land(
    doc: &mut Doc,
    env: &mut dyn Env,
    name: &str,
    shape: &Shape,
    shaping: Shaping,
    keep: bool,
    dry_run: bool,
    most: usize,
    request: &Value,
) -> Result<Reply, String> {
    let covered = {
        let cells = Cells::new(doc, env);
        match shaping {
            Shaping::Corners { land, .. } => {
                shape_cells(shape, &|c| land.region_key(c), &cells, most)?
            }
            Shaping::Water { water, .. } => {
                shape_cells(shape, &|c| water.region_key(c), &cells, most)?
            }
        }
    };
    doc.begin_as(name, env.author())
        .map_err(|e| format!("{e:#}"))?;
    let mut lifted = 0;
    match shaping {
        Shaping::Corners { land, passes, soft } => {
            let reached = relief::reach(&covered, soft);
            for _ in 0..passes.max(1) {
                let changed = {
                    let cells = Cells::new(doc, env);
                    let now = |c: GlobalCell| cells.cell(c);
                    relief::land(land, &reached, &now, &now, keep)
                };
                lifted += put(doc, env, changed);
            }
        }
        Shaping::Water { water, material } => {
            let changed = {
                let cells = Cells::new(doc, env);
                relief::water(water, &covered, &|c| cells.cell(c), keep)
            };
            lifted += put(doc, env, changed);
            if let Some((slot, material)) = material {
                let mut areas: Vec<At> = covered.iter().filter_map(|c| c.sector()).collect();
                areas.sort_unstable();
                areas.dedup();
                for at in areas {
                    doc.set_liquids(
                        at,
                        |at| env.base(at),
                        |liquids| {
                            liquids[slot] = material;
                            true
                        },
                    );
                }
            }
        }
    }
    let mut reply = conclude(doc, env, name, covered.len(), dry_run, request)?;
    if lifted > 0 {
        reply.value["objects_lifted"] = json!(lifted);
    }
    if let Shaping::Water { .. } = shaping {
        let cells = Cells::new(doc, env);
        let mut areas: Vec<At> = covered.iter().filter_map(|c| c.sector()).collect();
        areas.sort_unstable();
        areas.dedup();
        reply.value["liquids_there"] = json!(
            areas
                .into_iter()
                .filter_map(|at| {
                    let sector = cells.sector(at)?;
                    Some(json!({
                        "area": json_area(at),
                        "liquid_1": relief::material_name(sector.liquids[0]),
                        "liquid_2": relief::material_name(sector.liquids[1]),
                    }))
                })
                .collect::<Vec<_>>()
        );
    }
    Ok(reply)
}

/// Runs the operation `request` on `doc` in `env`.
pub fn run(doc: &mut Doc, env: &mut dyn Env, request: &Value) -> Result<Reply, String> {
    let parsed: Request = serde_json::from_value(request.clone())
        .map_err(|e| format!("a request this program does not take: {e}"))?;
    let name = parsed.name();
    match parsed {
        Request::Describe {} => Ok(Reply::of(describe_json(env))),
        Request::ProjectStatus {} => {
            let (undo, redo) = doc.depth();
            let project = env.project();
            Ok(Reply::of(json!({
                "project": project.root(),
                "name": project.name(),
                "unsaved_areas": doc.dirty().into_iter().map(json_area).collect::<Vec<_>>(),
                "undo": undo,
                "redo": redo,
                "lock": workspace::holder(project),
                "agents_may_save": project.meta.agents_may_save,
                "you_are": env.author(),
                "journal": history::journal(&project.history(), 5)
                    .into_iter()
                    .map(|entry| json!({"author": entry.author, "op": entry.op, "told": entry.told, "time": entry.time}))
                    .collect::<Vec<_>>(),
            })))
        }
        Request::AreaInfo { area } => area_info(doc, env, (area[0], area[1])),
        Request::CellGet { cell } => {
            let catalog = env.objects().ok();
            let cells = Cells::new(doc, env);
            let at = cell_of(cell);
            let data = cells.cell(at).ok_or_else(|| {
                format!(
                    "no cell {},{}: the world has no area there",
                    cell[0], cell[1]
                )
            })?;
            let mut value = cell_json(at, &data);
            let objects: Vec<Value> = at
                .sector()
                .and_then(|area| cells.sector(area))
                .map(|sector| {
                    let index = u16::try_from(at.index()).unwrap_or(0);
                    objects::in_cell(&sector.statics, index)
                        .iter()
                        .enumerate()
                        .map(|(slot, o)| {
                            object_json(catalog.as_deref(), env, Slot { cell: at, slot }, o)
                        })
                        .collect()
                })
                .unwrap_or_default();
            value["objects"] = json!(objects);
            value["described"] = json!(inspect::describe_cell(&data));
            value["changed_since_save"] = json!(cells.saved(at).is_some_and(|saved| saved != data));
            Ok(Reply::of(value))
        }
        Request::CellsQuery {
            from,
            to,
            matching,
            limit,
        } => cells_query(doc, env, region(from, to)?, &matching, limit),
        Request::ObjectsList {
            from,
            to,
            limit,
            kind,
            group,
            query,
        } => {
            let region = region(from, to)?;
            let group = group_of(group.as_deref())?;
            let catalog = if group.is_some() || query.is_some() {
                Some(env.objects()?)
            } else {
                env.objects().ok()
            };
            let cells = Cells::new(doc, &*env);
            let limit = limit.unwrap_or(100).min(MOST_LISTED);
            let mut found = Vec::new();
            let mut total = 0;
            each_object(&cells, region, |slot, object| {
                let kept = match &catalog {
                    Some(catalog) => kept_by(catalog, &*env, object, kind, group, query.as_deref()),
                    None => kind.is_none_or(|k| object.kind == k),
                };
                if !kept {
                    return;
                }
                total += 1;
                if found.len() < limit {
                    found.push(object_json(catalog.as_deref(), &*env, slot, object));
                }
            });
            Ok(Reply::of(
                json!({"total": total, "objects": found, "truncated": total > found.len()}),
            ))
        }
        Request::ObjectsCatalog {
            query,
            group,
            offset,
            limit,
            picture,
        } => {
            let catalog = env.objects()?;
            let group = group_of(group.as_deref())?;
            let found = catalog.search(query.as_deref().unwrap_or(""), group);
            let offset = offset.unwrap_or(0);
            let most = if picture { MOST_PICTURES } else { MOST_LISTED };
            let listed: Vec<&ObjectType> = found
                .iter()
                .skip(offset)
                .take(limit.unwrap_or(24).min(most))
                .copied()
                .collect();
            let mut value = json!({
                "total": found.len(),
                "offset": offset,
                "types": listed.iter().map(|t| type_json(t)).collect::<Vec<_>>(),
            });
            let mut images = Vec::new();
            if picture {
                images.push(pictures(&*env, &listed)?);
                value["picture"] = json!(format!(
                    "a sheet of the types' pictures in their order, {PICTURE_COLUMNS} a row, \
                     {PICTURE} pixels each, over dark grey"
                ));
            }
            Ok(Reply { value, images })
        }
        Request::ObjectPlace {
            kind,
            variant,
            types,
            at,
            shape,
            density,
            seed,
            block,
            dry_run,
            confirm_large,
        } => {
            let catalog = env.objects()?;
            let mut chosen: Vec<&ObjectType> = Vec::new();
            match (kind, variant) {
                (Some(kind), variant) => chosen.push(
                    TypeRef::Full {
                        kind,
                        variant: variant.unwrap_or(0),
                    }
                    .resolve(&catalog)?,
                ),
                (None, Some(_)) => return Err("variant goes with type".into()),
                (None, None) => {}
            }
            for ty in &types {
                chosen.push(ty.resolve(&catalog)?);
            }
            if chosen.is_empty() {
                return Err(
                    "give type (and variant for a ground detail), or types to scatter among: \
                     objects_catalog lists them"
                        .into(),
                );
            }
            let block = block.unwrap_or(true);
            let most = if confirm_large {
                MOST_OBJECTS_CONFIRMED
            } else {
                MOST_OBJECTS
            };
            let mut done = Done::default();
            let outcome = match (at, &shape) {
                (Some(at), None) => {
                    if chosen.len() > 1 || density.is_some() || seed.is_some() {
                        return Err(
                            "at places one object of one type: give a shape to scatter types \
                             over at a density"
                                .into(),
                        );
                    }
                    doc.begin_as(name, env.author())
                        .map_err(|e| format!("{e:#}"))?;
                    objects::place(
                        doc,
                        &|a| env.base(a),
                        chosen[0],
                        cell_of(at),
                        (0, 0),
                        block,
                        &mut done,
                    )
                }
                (None, Some(shape)) => {
                    let density = share_of("density", density.unwrap_or(0.2))?;
                    let covered = {
                        let cells = Cells::new(doc, &*env);
                        shape_cells(
                            shape,
                            &|c| u64::from(c.tile / DIAMONDS),
                            &cells,
                            MOST_CONFIRMED,
                        )?
                    };
                    doc.begin_as(name, env.author())
                        .map_err(|e| format!("{e:#}"))?;
                    objects::scatter(
                        doc,
                        &|a| env.base(a),
                        &chosen,
                        &covered,
                        density,
                        seed.unwrap_or(1),
                        block,
                        &mut done,
                    );
                    if done.objects.len() > most {
                        Err(format!(
                            "{} objects: more than the {most} an edit may place; give \
                             confirm_large to place up to {MOST_OBJECTS_CONFIRMED}, or scatter \
                             thinner or over less",
                            done.objects.len()
                        ))
                    } else {
                        Ok(())
                    }
                }
                _ => {
                    return Err(
                        "give at, a cell to place one object on, or shape, cells to scatter \
                         objects over"
                            .into(),
                    );
                }
            };
            conclude_objects(doc, env, name, "placed", outcome, &done, dry_run, request)
        }
        Request::ObjectMove {
            select,
            by,
            block,
            dry_run,
            confirm_large,
        }
        | Request::ObjectCopy {
            select,
            by,
            block,
            dry_run,
            confirm_large,
        } => {
            let catalog = env.objects()?;
            let most = if confirm_large {
                MOST_OBJECTS_CONFIRMED
            } else {
                MOST_OBJECTS
            };
            let slots = selected(doc, &*env, &catalog, &select, most)?;
            if by == [0, 0] {
                return Err(
                    "by [0, 0] carries nothing: cells to the right (x) and down (y)".into(),
                );
            }
            let copy = name == "object_copy";
            doc.begin_as(name, env.author())
                .map_err(|e| format!("{e:#}"))?;
            let mut done = Done::default();
            let outcome = objects::carry(
                doc,
                &|a| env.base(a),
                &catalog,
                &slots,
                (by[0], by[1]),
                copy,
                block.unwrap_or(true),
                &mut done,
            );
            let verb = if copy { "copied" } else { "moved" };
            conclude_objects(doc, env, name, verb, outcome, &done, dry_run, request)
        }
        Request::ObjectDelete {
            select,
            unblock,
            dry_run,
            confirm_large,
        } => {
            let catalog = env.objects()?;
            let most = if confirm_large {
                MOST_OBJECTS_CONFIRMED
            } else {
                MOST_OBJECTS
            };
            let slots = selected(doc, &*env, &catalog, &select, most)?;
            doc.begin_as(name, env.author())
                .map_err(|e| format!("{e:#}"))?;
            let mut done = Done::default();
            let outcome = objects::remove(
                doc,
                &|a| env.base(a),
                &catalog,
                &slots,
                unblock.unwrap_or(true),
                &mut done,
            );
            conclude_objects(doc, env, name, "removed", outcome, &done, dry_run, request)
        }
        Request::TilesList {
            kind,
            nature,
            colour,
            offset,
            limit,
        } => {
            let catalog = env.catalog()?;
            let offset = offset.unwrap_or(0);
            let limit = limit.unwrap_or(50).min(MOST_LISTED);
            if kind == TileKind::Mask {
                let masks: Vec<Value> = catalog
                    .masks
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .map(|m| json!({"mask": m.mask, "uses": m.uses}))
                    .collect();
                return Ok(Reply::of(
                    json!({"total": catalog.masks.len(), "offset": offset, "masks": masks}),
                ));
            }
            let nature = nature.map(|n| n.resolve()).transpose()?;
            let mut sets = match kind {
                TileKind::Ground => catalog.grounds(nature),
                TileKind::Blend => catalog.overlays(Kind::Blend),
                TileKind::Decal => catalog.overlays(Kind::Decal),
                TileKind::Mask => Vec::new(),
            };
            if let Some(wanted) = colour.map(|c| c.to_lowercase()) {
                sets.retain(|s| {
                    s.colour
                        .is_some_and(|c| describe::name(c).contains(&wanted))
                });
            }
            let total = sets.len();
            let listed: Vec<Value> = sets
                .into_iter()
                .skip(offset)
                .take(limit)
                .map(|s| set_json(s, false))
                .collect();
            Ok(Reply::of(
                json!({"total": total, "offset": offset, "sets": listed}),
            ))
        }
        Request::TileDescribe { tile_set } => {
            let catalog = env.catalog()?;
            let set = catalog
                .sheet(tile_set)
                .ok_or_else(|| format!("the world uses no tile set {tile_set}"))?;
            Ok(Reply::of(set_json(set, true)))
        }
        Request::Paint {
            paint: spec,
            shape,
            dry_run,
            confirm_large,
        } => {
            let catalog = env.catalog()?;
            let most = if confirm_large {
                MOST_CONFIRMED
            } else {
                MOST_CELLS
            };
            let (paint, covered) = {
                let cells = Cells::new(doc, env);
                let paint = paint_of(&spec, &catalog, &cells)?;
                let covered = shape_cells(&shape, &|c| paint.region_key(c), &cells, most)?;
                (paint, covered)
            };
            let mut bases: HashMap<At, Option<Arc<Sector>>> = HashMap::new();
            for at in covered.iter().filter_map(|c| c.sector()) {
                if doc.sector(at).is_none() && !bases.contains_key(&at) {
                    bases.insert(at, env.base(at));
                }
            }
            doc.begin_as("paint", env.author())
                .map_err(|e| format!("{e:#}"))?;
            for &cell in &covered {
                doc.paint(
                    cell,
                    |at| bases.get(&at).cloned().flatten(),
                    |data| paint.apply(cell, data),
                );
            }
            conclude(doc, env, name, covered.len(), dry_run, request)
        }
        Request::TerrainRaise {
            shape,
            amount,
            soft,
            keep_buildings,
            dry_run,
            confirm_large,
        }
        | Request::TerrainLower {
            shape,
            amount,
            soft,
            keep_buildings,
            dry_run,
            confirm_large,
        } => {
            let amount = amount.unwrap_or(relief::STEP);
            if !(1..=2 * relief::HIGHEST).contains(&amount) {
                return Err(format!(
                    "amount {amount}: pixels from 1 to {}, in steps of {}",
                    2 * relief::HIGHEST,
                    relief::STEP
                ));
            }
            let by = if name == "terrain_lower" {
                -amount
            } else {
                amount
            };
            let shaping = Shaping::Corners {
                land: Land::Raise(by),
                passes: 1,
                soft: soft_of(soft)?,
            };
            let keep = keep_buildings.unwrap_or(true);
            let size = if confirm_large {
                MOST_CONFIRMED
            } else {
                MOST_CELLS
            };
            shape_land(
                doc, env, name, &shape, shaping, keep, dry_run, size, request,
            )
        }
        Request::TerrainSmooth {
            shape,
            strength,
            passes,
            soft,
            keep_buildings,
            dry_run,
            confirm_large,
        } => {
            let strength = share_of("strength", strength.unwrap_or(0.5))?;
            let passes = passes.unwrap_or(1);
            if !(1..=10).contains(&passes) {
                return Err(format!("passes {passes}: 1 to 10"));
            }
            let shaping = Shaping::Corners {
                land: Land::Smooth(strength),
                passes,
                soft: soft_of(soft)?,
            };
            let size = if confirm_large {
                MOST_CONFIRMED
            } else {
                MOST_CELLS
            };
            let keep = keep_buildings.unwrap_or(true);
            shape_land(
                doc, env, name, &shape, shaping, keep, dry_run, size, request,
            )
        }
        Request::TerrainFlatten {
            shape,
            height,
            soft,
            keep_buildings,
            dry_run,
            confirm_large,
        } => {
            let size = if confirm_large {
                MOST_CONFIRMED
            } else {
                MOST_CELLS
            };
            let height = match height {
                Some(height) => height,
                None => {
                    let cells = Cells::new(doc, env);
                    let covered =
                        shape_cells(&shape, &|c| Land::Flatten(0).region_key(c), &cells, size)?;
                    relief::mean_height(&covered, &|c| cells.cell(c))
                        .ok_or("the shape covers no cell of the world")?
                }
            };
            if !(relief::LOWEST..=relief::HIGHEST).contains(&height) {
                return Err(format!(
                    "height {height}: pixels from {} to {}",
                    relief::LOWEST,
                    relief::HIGHEST
                ));
            }
            let shaping = Shaping::Corners {
                land: Land::Flatten(height),
                passes: 1,
                soft: soft_of(soft)?,
            };
            let keep = keep_buildings.unwrap_or(true);
            shape_land(
                doc, env, name, &shape, shaping, keep, dry_run, size, request,
            )
        }
        Request::LightPaint {
            shape,
            light,
            darken,
            lighten,
            smooth,
            soft,
            dry_run,
            confirm_large,
        } => {
            let steps = |n: u8| -> Result<i32, String> {
                if (1..=12).contains(&n) {
                    Ok(i32::from(n) * relief::LIGHT_STEP)
                } else {
                    Err(format!(
                        "{n} steps: 1 to 12, each {} of 255",
                        relief::LIGHT_STEP
                    ))
                }
            };
            let land = match (light, darken, lighten, smooth) {
                (Some(level), None, None, None) => Land::Light(level),
                (None, Some(n), None, None) => Land::Brighten(-steps(n)?),
                (None, None, Some(n), None) => Land::Brighten(steps(n)?),
                (None, None, None, Some(share)) => Land::SmoothLight(share_of("smooth", share)?),
                _ => {
                    return Err(
                        "give one of light (a level, 255 full), darken or lighten (steps of 20), \
                         or smooth (a share)"
                            .into(),
                    );
                }
            };
            let shaping = Shaping::Corners {
                land,
                passes: 1,
                soft: soft_of(soft)?,
            };
            let size = if confirm_large {
                MOST_CONFIRMED
            } else {
                MOST_CELLS
            };
            shape_land(
                doc, env, name, &shape, shaping, false, dry_run, size, request,
            )
        }
        Request::WaterPaint {
            shape,
            action,
            slot,
            depth,
            walkable,
            nature,
            material,
            keep_buildings,
            dry_run,
            confirm_large,
        } => {
            let slot = match slot.unwrap_or(1) {
                1 => 0,
                2 => 1,
                other => return Err(format!("slot {other}: an area's liquid 1 or 2")),
            };
            let water = match action {
                WaterAction::Add => {
                    let depth = depth.unwrap_or(10);
                    if !(relief::STEP..=-relief::LOWEST).contains(&depth) {
                        return Err(format!(
                            "depth {depth}: pixels from {} to {}",
                            relief::STEP,
                            -relief::LOWEST
                        ));
                    }
                    if nature.is_some() {
                        return Err(
                            "nature is the ground left where water is removed; adding takes none"
                                .into(),
                        );
                    }
                    Water::Add {
                        slot,
                        depth,
                        walkable,
                    }
                }
                WaterAction::Remove => {
                    if material.is_some() || depth.is_some() || walkable {
                        return Err(
                            "removing water takes nature (the ground left), not material, depth \
                             or walkable"
                                .into(),
                        );
                    }
                    let nature = match nature {
                        Some(nature) => nature.resolve()?,
                        None => 4,
                    };
                    if LIQUIDS.contains(&nature) {
                        return Err(
                            "the ground left where water is removed is not a liquid's".into()
                        );
                    }
                    Water::Remove { nature }
                }
            };
            let material = material.map(|m| m.resolve()).transpose()?;
            let shaping = Shaping::Water {
                water,
                material: material.map(|m| (slot, m)),
            };
            let size = if confirm_large {
                MOST_CONFIRMED
            } else {
                MOST_CELLS
            };
            let keep = keep_buildings.unwrap_or(true);
            shape_land(
                doc, env, name, &shape, shaping, keep, dry_run, size, request,
            )
        }
        Request::Undo {} | Request::Redo {} => {
            let redo = name == "redo";
            let step = {
                let base = |at: At| env.base(at);
                if redo { doc.redo(base) } else { doc.undo(base) }
            }
            .map_err(|e| format!("{e:#}"))?;
            let Some(step) = step else {
                return Ok(Reply::of(
                    json!({"done": false, "told": format!("nothing to {name}")}),
                ));
            };
            let touched = sectors_of(&step);
            // An area back as it was saved is saved again.
            for &at in &touched {
                let base = env.base(at);
                doc.settle(at, |now| base.is_some_and(|saved| *saved == *now));
            }
            env.changed(doc, &touched)?;
            let (undo, redo_left) = doc.depth();
            journal(
                env,
                name,
                &format!("{name} of {} by {}", step.label, step.author),
                request,
            );
            let mut value = step_json(
                &step.label,
                &step.author,
                &step.changes,
                &step.areas,
                &step.objects,
                &step.sectors,
            );
            value["done"] = json!(true);
            value["undo"] = json!(undo);
            value["redo"] = json!(redo_left);
            Ok(Reply::of(value))
        }
        Request::History { count } => {
            let (undo, redo) = doc.depth();
            Ok(Reply::of(json!({
                "undo": undo,
                "redo": redo,
                "journal": history::journal(&env.project().history(), count.unwrap_or(20).min(MOST_LISTED)),
            })))
        }
        Request::Validate {} => {
            let sheets = env.world().sheets.len();
            let found: Vec<Value> = doc
                .dirty()
                .into_iter()
                .filter_map(|at| {
                    let sector = doc.sector(at)?;
                    let mut problems = validate::sector(sector, sheets);
                    if let Err(e) = validate::encoded(sector) {
                        problems.push(format!("{e:#}"));
                    }
                    Some(json!({"area": json_area(at), "problems": problems}))
                })
                .collect();
            let ok = found
                .iter()
                .all(|f| f["problems"].as_array().is_some_and(Vec::is_empty));
            // The map's life: told, not refused, since the game passes over what it cannot place.
            let catalog = env.life_catalog().ok();
            let world = env.world().clone();
            let reader = Cells::new(doc, &*env);
            let life: Vec<Value> = life::check(
                doc.life(),
                catalog.as_deref(),
                |s| doc.entry(s, &world).is_some(),
                |c| reader.cell(c),
            )
            .into_iter()
            .map(|(id, problem)| json!({"id": id, "problem": problem}))
            .collect();
            Ok(Reply::of(json!({"ok": ok, "areas": found, "life": life})))
        }
        Request::Save {} => {
            if env.author() != YOU && !env.project().meta.agents_may_save {
                return Err(
                    "this map lets agents save only through a person: ask the user to \
                            press Save in the editor"
                        .into(),
                );
            }
            let world = env.world().clone();
            let lives = doc.life_unsaved();
            let (saved, backup) = workspace::save(env.project(), doc, &world)
                .map_err(|e| format!("not saved: {e:#}"))?;
            env.changed(doc, &saved)?;
            let mut told = format!("saved {} areas", saved.len());
            if lives {
                told.push_str(" and the map's life");
            }
            journal(env, name, &told, request);
            Ok(Reply::of(json!({
                "saved": saved.into_iter().map(json_area).collect::<Vec<_>>(),
                "life_saved": lives,
                "backup": backup,
                "told": told,
            })))
        }
        Request::Revert { confirm } => {
            if !confirm {
                return Err(format!(
                    "a revert drops every unsaved change of {} areas, whoever made them, and the \
                     history: give confirm to do it",
                    doc.dirty().len()
                ));
            }
            let reverted = workspace::revert(env.project(), doc).map_err(|e| format!("{e:#}"))?;
            env.reread(&reverted);
            journal(
                env,
                name,
                &format!("reverted {} areas", reverted.len()),
                request,
            );
            Ok(Reply::of(
                json!({"reverted": reverted.into_iter().map(json_area).collect::<Vec<_>>()}),
            ))
        }
        Request::Backups {} => Ok(Reply::of(json!({
            "backups": history::backups(&env.project().history()),
        }))),
        Request::Restore { backup, confirm } => {
            if !confirm {
                return Err(
                    "a restore puts a backup's saved areas back over the saved ones: give \
                            confirm to do it"
                        .into(),
                );
            }
            if doc.unsaved() {
                return Err("save or revert the unsaved changes first".into());
            }
            let world = env.world().clone();
            let restored = workspace::restore(env.project(), &PathBuf::from(&backup), &world)
                .map_err(|e| format!("{e:#}"))?;
            env.reread(&restored);
            journal(
                env,
                name,
                &format!("restored {} areas from {backup}", restored.len()),
                request,
            );
            Ok(Reply::of(
                json!({"restored": restored.into_iter().map(json_area).collect::<Vec<_>>()}),
            ))
        }
        Request::Diff {} => {
            let mut areas = Vec::new();
            for at in doc.dirty() {
                let (Some(now), Some(saved)) = (doc.sector(at), env.base(at)) else {
                    continue;
                };
                let differing: Vec<(usize, &Cell, &Cell)> = saved
                    .cells
                    .iter()
                    .zip(&now.cells)
                    .enumerate()
                    .filter(|(_, (a, b))| a != b)
                    .map(|(i, (a, b))| (i, a, b))
                    .collect();
                let (mut x0, mut y0, mut x1, mut y1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
                for (i, _, _) in &differing {
                    let i = i64::try_from(*i).unwrap_or(0);
                    let (x, y) = (i64::from(at.0) * 64 + i % 64, i64::from(at.1) * 64 + i / 64);
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                }
                areas.push(json!({
                    "area": json_area(at),
                    "cells": differing.len(),
                    "by_kind": kinds(differing.iter().map(|(_, a, b)| (*a, *b))),
                    "from": if differing.is_empty() { Value::Null } else { json!([x0, y0]) },
                    "to": if differing.is_empty() { Value::Null } else { json!([x1, y1]) },
                }));
            }
            Ok(Reply::of(json!({"unsaved_areas": areas})))
        }
        Request::Render {
            from,
            to,
            mode,
            format,
            cell_pixels,
        } => render(doc, env, region(from, to)?, mode, format, cell_pixels),
        Request::View(view) => {
            let png = env.view(&view)?;
            Ok(Reply {
                value: json!({"view": {"at": view.at, "zoom": view.zoom}}),
                images: vec![png],
            })
        }
        Request::Playtest { area, visible } => {
            env.playtest((area[0], area[1]), visible).map(Reply::of)
        }
        Request::GameCell { cell } => {
            let lines = env.game(&format!("cell-info {},{}", cell[0], cell[1]))?;
            Ok(Reply::of(json!({"cell": cell, "game_says": lines})))
        }
        Request::AreasList {} => Ok(Reply::of(areas_list(doc, env))),
        Request::AreaCreate {
            area,
            like,
            tile_set,
            nature,
            dry_run,
        } => area_create(
            doc,
            env,
            (area[0], area[1]),
            like.map(|l| (l[0], l[1])),
            tile_set,
            nature,
            dry_run,
            request,
        ),
        Request::AreaSet {
            area,
            like,
            music,
            region,
            weather_from,
            dungeon,
            ambience,
            dry_run,
        } => {
            let at = (area[0], area[1]);
            let world = env.world().clone();
            if doc.entry(at, &world).is_none() {
                return Err(format!("no area {},{}: area_create makes one", at.0, at.1));
            }
            let like = match like {
                Some(l) => Some(
                    doc.entry((l[0], l[1]), &world)
                        .ok_or_else(|| format!("no area {},{} to take after", l[0], l[1]))?,
                ),
                None => None,
            };
            let weather = match weather_from {
                Some(w) => Some(
                    doc.entry((w[0], w[1]), &world)
                        .ok_or_else(|| format!("no area {},{} to take the weather of", w[0], w[1]))?
                        .weather,
                ),
                None => None,
            };
            let music = music.map(|m| m.resolve(&*env)).transpose()?;
            if like.is_none()
                && music.is_none()
                && region.is_none()
                && weather.is_none()
                && dungeon.is_none()
                && ambience.is_none()
            {
                return Err("give like, music, region, weather_from, dungeon or ambience".into());
            }
            doc.begin_as(name, env.author())
                .map_err(|e| format!("{e:#}"))?;
            doc.set_entry(at, &world, |entry| {
                let Some(entry) = entry else {
                    return false;
                };
                if let Some(like) = &like {
                    entry.music = like.music;
                    entry.area = like.area;
                    entry.dungeon = like.dungeon;
                    entry.weather.clone_from(&like.weather);
                    entry.nature = like.nature;
                }
                if let Some(music) = music {
                    entry.music = music;
                }
                if let Some(region) = region {
                    entry.area = region;
                }
                if let Some(weather) = &weather {
                    entry.weather.clone_from(weather);
                }
                if let Some(dungeon) = dungeon {
                    entry.dungeon = dungeon;
                }
                if let Some(ambience) = ambience {
                    entry.nature = ambience;
                }
                true
            });
            let told = format!("changed area {},{}'s properties", at.0, at.1);
            let mut reply = conclude_told(doc, env, name, 0, dry_run, request, Some(told))?;
            reply.value["properties"] = entry_json(&*env, doc.entry(at, &world).as_ref());
            Ok(reply)
        }
        Request::AreaDelete { area, confirm } => {
            let at = (area[0], area[1]);
            let world = env.world().clone();
            if !doc.made(at, &world) {
                return Err(format!(
                    "area {},{} is the world's own, or none: only an area the map made may be \
                     taken away",
                    at.0, at.1
                ));
            }
            if !confirm {
                return Err(format!(
                    "taking area {},{} away drops its cells and objects: give confirm to do it \
                     (undo brings it back)",
                    at.0, at.1
                ));
            }
            doc.begin_as(name, env.author())
                .map_err(|e| format!("{e:#}"))?;
            doc.remove_sector(at, |a| env.base(a));
            doc.set_entry(at, &world, |entry| {
                *entry = None;
                true
            });
            let told = format!("took area {},{} away", at.0, at.1);
            conclude_told(doc, env, name, 0, false, request, Some(told))
        }
        Request::RegionCopy {
            from,
            to,
            at,
            parts,
            buildings,
            dry_run,
        } => {
            let piece = pieces::cut(
                doc,
                &|a| env.base(a),
                cell_of(from),
                cell_of(to),
                parts.objects,
                buildings,
            )?;
            lay(doc, env, name, &piece, cell_of(at), parts, dry_run, request)
        }
        Request::StampSave {
            from,
            to,
            name: stamp,
            objects,
            buildings,
            replace,
        } => {
            let piece = pieces::cut(
                doc,
                &|a| env.base(a),
                cell_of(from),
                cell_of(to),
                objects,
                buildings,
            )?;
            pieces::save_stamp(env.project(), &stamp, &piece, replace)
                .map_err(|e| format!("{e:#}"))?;
            let told = format!(
                "kept stamp {stamp:?}: {} x {} cells, {} objects, {} buildings",
                piece.size[0],
                piece.size[1],
                piece.objects.len(),
                piece.buildings.len()
            );
            journal(env, name, &told, request);
            Ok(Reply::of(json!({
                "stamp": stamp,
                "size": piece.size,
                "cells": piece.cells_held(),
                "objects": piece.objects.len(),
                "buildings": piece.buildings.len(),
                "told": told,
            })))
        }
        Request::StampsList {} => {
            let stamps = pieces::list_stamps(env.project()).map_err(|e| format!("{e:#}"))?;
            Ok(Reply::of(json!({
                "stamps": stamps.iter().map(|s| json!({
                    "name": s.name,
                    "size": s.size,
                    "cells": s.cells,
                    "objects": s.objects,
                    "buildings": s.buildings,
                    "cut_from": s.from,
                })).collect::<Vec<_>>(),
            })))
        }
        Request::StampApply {
            name: stamp,
            at,
            parts,
            dry_run,
        } => {
            let piece = pieces::load_stamp(env.project(), &stamp).map_err(|e| format!("{e:#}"))?;
            let mut reply = lay(doc, env, name, &piece, cell_of(at), parts, dry_run, request)?;
            reply.value["stamp"] = json!(stamp);
            Ok(reply)
        }
        Request::StampDelete {
            name: stamp,
            confirm,
        } => {
            if !confirm {
                return Err(format!(
                    "a stamp taken away is gone for good: give confirm to take {stamp:?} away"
                ));
            }
            pieces::delete_stamp(env.project(), &stamp).map_err(|e| format!("{e:#}"))?;
            let told = format!("took stamp {stamp:?} away");
            journal(env, name, &told, request);
            Ok(Reply::of(json!({"deleted": stamp, "told": told})))
        }
        Request::LifeCatalog {
            kind,
            query,
            foe,
            limit,
            offset,
        } => {
            let catalog = env.life_catalog()?;
            life_catalog(
                &catalog,
                kind.as_deref(),
                query.as_deref(),
                foe,
                (limit, offset),
            )
        }
        Request::LifeList { from, to, kind } => {
            let catalog = env.life_catalog().ok();
            let (a, b) = match (from, to) {
                (Some(a), Some(b)) => (cell_of(a), cell_of(b)),
                (Some(a), None) | (None, Some(a)) => (cell_of(a), cell_of(a)),
                (None, None) => (
                    GlobalCell::new(i64::MIN, i64::MIN),
                    GlobalCell::new(i64::MAX, i64::MAX),
                ),
            };
            let things: Vec<Value> = doc
                .life()
                .within(a, b)
                .into_iter()
                .filter(|p| kind.as_deref().is_none_or(|k| p.thing.kind_name() == k))
                .map(|p| placed_json(p, catalog.as_deref()))
                .collect();
            Ok(Reply::of(json!({"count": things.len(), "placed": things})))
        }
        Request::CreatureAdd {
            kind,
            at,
            count,
            level,
            boss,
            hostile,
            heading,
            floor,
            seed,
            dry_run,
        } => {
            let catalog = env.life_catalog()?;
            let named = catalog
                .creature(kind)
                .ok_or_else(|| {
                    format!("no creature type {kind} that the game can place: see life_catalog")
                })?
                .name
                .clone();
            if count == 0 || count > life::MOST_GROUP {
                return Err(format!("count is 1 to {}", life::MOST_GROUP));
            }
            let cells = {
                let reader = Cells::new(doc, &*env);
                let taken = taken_cells(doc);
                let world = env.world().clone();
                let free = |c: GlobalCell| {
                    c.sector().is_some_and(|s| doc.entry(s, &world).is_some())
                        && reader.cell(c).is_some_and(|d| life::stands_on(&d))
                };
                let start = cell_of(at);
                stand_on(doc, &*env, start, &taken)?;
                life::spread(start, count, seed, &taken, free)
            };
            let things: Vec<life::Thing> = cells
                .iter()
                .map(|c| {
                    life::Thing::Creature(life::Creature {
                        kind,
                        at: [c.x, c.y],
                        floor,
                        level,
                        boss,
                        hostile,
                        heading,
                    })
                })
                .collect();
            let mut told = format!("placed {} {named}", things.len());
            if things.len() < count {
                told.push_str(&format!(" (of {count}: no more free cells about it)"));
            }
            place(doc, env, name, things, dry_run, request, told, &catalog)
        }
        Request::ItemAdd {
            kind,
            at,
            floor,
            dry_run,
        } => {
            let catalog = env.life_catalog()?;
            let named = catalog
                .item(kind)
                .ok_or_else(|| {
                    format!("no item type {kind} that lies and may be taken: see life_catalog")
                })?
                .name
                .clone();
            stand_on(doc, &*env, cell_of(at), &taken_cells(doc))?;
            let thing = life::Thing::Item(life::Lying { kind, at, floor });
            place(
                doc,
                env,
                name,
                vec![thing],
                dry_run,
                request,
                format!("laid {named}"),
                &catalog,
            )
        }
        Request::ChestAdd {
            kind,
            at,
            items,
            value,
            randoms,
            floor,
            dry_run,
        } => {
            let catalog = env.life_catalog()?;
            let kind = match kind {
                Some(kind) => kind,
                None => catalog
                    .chests
                    .first()
                    .map(|c| c.kind)
                    .ok_or("the game has no chests to place")?,
            };
            let named = catalog
                .chest(kind)
                .ok_or_else(|| format!("no chest type {kind}: see life_catalog with kind chest"))?
                .name
                .clone();
            if let Some(missing) = items.iter().find(|&&i| catalog.item(i).is_none()) {
                return Err(format!(
                    "no item type {missing} that a chest may give: see life_catalog"
                ));
            }
            if items.is_empty() && value.is_none_or(|v| v <= 0) && randoms == 0 {
                return Err("a chest gives items, a value or random items: give one".into());
            }
            stand_on(doc, &*env, cell_of(at), &taken_cells(doc))?;
            let thing = life::Thing::Chest(life::Chest {
                kind,
                at,
                floor,
                items,
                value,
                randoms,
                heading: None,
            });
            place(
                doc,
                env,
                name,
                vec![thing],
                dry_run,
                request,
                format!("set {named}"),
                &catalog,
            )
        }
        Request::PortalAdd {
            from,
            to,
            both_ways,
            from_floor,
            to_floor,
            dry_run,
        } => {
            let catalog = env.life_catalog().unwrap_or_default();
            if from == to {
                return Err("a portal leads to another cell".into());
            }
            let taken = taken_cells(doc);
            stand_on(doc, &*env, cell_of(from), &taken)?;
            stand_on(doc, &*env, cell_of(to), &taken)?;
            let thing = life::Thing::Portal(life::Portal {
                from,
                to,
                from_floor,
                to_floor,
                both_ways,
            });
            let told = format!(
                "a portal from {},{} to {},{}{}",
                from[0],
                from[1],
                to[0],
                to[1],
                if both_ways { " and back" } else { "" }
            );
            place(
                doc,
                env,
                name,
                vec![thing],
                dry_run,
                request,
                told,
                &catalog,
            )
        }
        Request::LifeMove { ids, by, dry_run } => {
            let moving: HashSet<u32> = ids.iter().copied().collect();
            let mut moved = Vec::new();
            for &id in &ids {
                let thing = doc
                    .life()
                    .get(id)
                    .ok_or_else(|| format!("nothing of id {id}: see life_list"))?;
                moved.push((id, thing.moved((by[0], by[1]))));
            }
            let others: HashSet<GlobalCell> = doc
                .life()
                .placed
                .iter()
                .filter(|p| !moving.contains(&p.id))
                .flat_map(|p| p.thing.cells())
                .collect();
            for (_, thing) in &moved {
                for at in thing.cells() {
                    stand_on(doc, &*env, at, &others)?;
                }
            }
            doc.begin_as(name, env.author())
                .map_err(|e| format!("{e:#}"))?;
            doc.set_life(|life| {
                for (id, thing) in moved {
                    life.set(id, Some(thing));
                }
                true
            });
            let told = format!("moved {} things by {},{}", ids.len(), by[0], by[1]);
            let mut reply = conclude_told(doc, env, name, 0, dry_run, request, Some(told.clone()))?;
            reply.value["told"] = json!(told);
            Ok(reply)
        }
        Request::LifeDelete {
            ids,
            from,
            to,
            kind,
            dry_run,
        } => {
            let mut gone: Vec<u32> = ids.clone();
            if let Some(a) = from {
                let b = to.unwrap_or(a);
                gone.extend(
                    doc.life()
                        .within(cell_of(a), cell_of(b))
                        .into_iter()
                        .filter(|p| kind.as_deref().is_none_or(|k| p.thing.kind_name() == k))
                        .map(|p| p.id),
                );
            }
            gone.sort_unstable();
            gone.dedup();
            if let Some(missing) = gone.iter().find(|&&id| doc.life().get(id).is_none()) {
                return Err(format!("nothing of id {missing}: see life_list"));
            }
            if gone.is_empty() {
                return Err("name the things by ids, or give a region from..to".into());
            }
            doc.begin_as(name, env.author())
                .map_err(|e| format!("{e:#}"))?;
            doc.set_life(|life| {
                for &id in &gone {
                    life.set(id, None);
                }
                true
            });
            let told = format!("took away {} things", gone.len());
            let mut reply = conclude_told(doc, env, name, 0, dry_run, request, Some(told.clone()))?;
            reply.value["told"] = json!(told);
            reply.value["ids"] = json!(gone);
            Ok(reply)
        }
    }
}

/// The cells that the map's life stands on.
fn taken_cells(doc: &Doc) -> HashSet<GlobalCell> {
    doc.life()
        .placed
        .iter()
        .flat_map(|p| p.thing.cells())
        .collect()
}

/// Whether a thing may stand on `at`: in an area of the map, walkable, and not on another thing
/// of `taken`; else why not.
fn stand_on(
    doc: &Doc,
    env: &dyn Env,
    at: GlobalCell,
    taken: &HashSet<GlobalCell>,
) -> Result<(), String> {
    let sector = at
        .sector()
        .filter(|&s| doc.entry(s, env.world()).is_some())
        .ok_or_else(|| format!("cell {},{} lies in no area of the map", at.x, at.y))?;
    let reader = Cells::new(doc, env);
    let data = reader
        .cell(at)
        .ok_or_else(|| format!("area {},{} did not read", sector.0, sector.1))?;
    if !life::stands_on(&data) {
        return Err(format!("cell {},{} cannot be walked on", at.x, at.y));
    }
    if taken.contains(&at) {
        return Err(format!(
            "cell {},{} holds a thing of the map's life already",
            at.x, at.y
        ));
    }
    Ok(())
}

/// Places `things` in the map's life as one step, or tries it; the reply names each with its id.
#[expect(
    clippy::too_many_arguments,
    reason = "an operation's parts, as the others take them"
)]
fn place(
    doc: &mut Doc,
    env: &mut dyn Env,
    name: &str,
    things: Vec<life::Thing>,
    dry_run: bool,
    request: &Value,
    told: String,
    catalog: &life::Catalog,
) -> Result<Reply, String> {
    if things.is_empty() {
        return Err("no free cell there to place on".into());
    }
    doc.begin_as(name, env.author())
        .map_err(|e| format!("{e:#}"))?;
    let mut ids = Vec::new();
    doc.set_life(|life| {
        for thing in &things {
            ids.push(life.add(thing.clone()));
        }
        true
    });
    let placed: Vec<Value> = ids
        .iter()
        .zip(&things)
        .map(|(&id, thing)| {
            placed_json(
                &life::Placed {
                    id,
                    thing: thing.clone(),
                },
                Some(catalog),
            )
        })
        .collect();
    let mut reply = conclude_told(doc, env, name, 0, dry_run, request, Some(told.clone()))?;
    reply.value["told"] = json!(told);
    reply.value["placed"] = json!(placed);
    Ok(reply)
}

/// A thing of the map's life, for an agent.
fn placed_json(placed: &life::Placed, catalog: Option<&life::Catalog>) -> Value {
    let thing = &placed.thing;
    let mut value = json!({
        "id": placed.id,
        "kind": thing.kind_name(),
        "at": json_cell(thing.at()),
    });
    if let Some(kind) = thing.kind() {
        value["type"] = json!(kind);
    }
    if let Some(name) = catalog.and_then(|c| c.name(thing)) {
        value["name"] = json!(name);
    }
    match thing {
        life::Thing::Creature(c) => {
            value["level"] = json!(c.level);
            value["boss"] = json!(c.boss);
            value["hostile"] = json!(c.hostile);
        }
        life::Thing::Chest(c) => {
            value["items"] = json!(c.items);
            value["value"] = json!(c.value);
            value["randoms"] = json!(c.randoms);
        }
        life::Thing::Portal(p) => {
            value["to"] = json!(p.to);
            value["both_ways"] = json!(p.both_ways);
        }
        life::Thing::Item(_) => {}
    }
    value
}

/// The types of `catalog` that the map's life may place, of `kind`, by `query` and `foe`.
fn life_catalog(
    catalog: &life::Catalog,
    kind: Option<&str>,
    query: Option<&str>,
    foe: Option<bool>,
    (limit, offset): (usize, usize),
) -> Result<Reply, String> {
    let query = query.unwrap_or("");
    let wants = |k: &str| kind.is_none_or(|kind| kind == k);
    if let Some(kind) = kind
        && !["creature", "item", "chest"].contains(&kind)
    {
        return Err(format!("{kind}: the kinds are creature, item and chest"));
    }
    let limit = limit.clamp(1, 200);
    let mut value = json!({});
    if wants("creature") {
        let found: Vec<&life::CreatureType> = catalog
            .creatures
            .iter()
            .filter(|c| life::matches(&format!("{} {}", c.name, c.kind), query))
            .filter(|c| foe.is_none_or(|f| c.foe == f))
            .collect();
        value["creatures"] = json!({
            "total": found.len(),
            "types": found.iter().skip(offset).take(limit).map(|c| json!({
                "type": c.kind, "name": c.name, "class": c.class, "foe": c.foe,
                "flies": c.flies, "big": c.big,
            })).collect::<Vec<_>>(),
        });
    }
    for (key, list) in [("item", &catalog.items), ("chest", &catalog.chests)] {
        if !wants(key) {
            continue;
        }
        let found: Vec<&life::ItemType> = list
            .iter()
            .filter(|i| life::matches(&format!("{} {} {}", i.name, i.kind, i.group), query))
            .collect();
        value[format!("{key}s")] = json!({
            "total": found.len(),
            "types": found.iter().skip(offset).take(limit).map(|i| json!({
                "type": i.kind, "name": i.name, "group": i.group,
            })).collect::<Vec<_>>(),
        });
    }
    Ok(Reply::of(value))
}

/// A tile set, for an agent.
fn set_json(set: &crate::catalog::SheetUse, whole: bool) -> Value {
    let mut value = json!({
        "tile_set": set.sheet,
        "kind": match set.kind() { Kind::Ground => "ground", Kind::Blend => "blend", Kind::Decal => "decal" },
        "nature": NATURES[usize::from(set.nature)],
        "uses": set.ground + set.blended + set.decal,
        "colour": set.colour.map(describe::hex),
        "colour_name": set.colour.map(describe::name),
    });
    if whole {
        value["as_ground"] = json!(set.ground);
        value["as_blend"] = json!(set.blended);
        value["as_decal"] = json!(set.decal);
        value["pattern_tiles"] = json!(
            set.pattern
                .iter()
                .map(|&d| set.sheet * DIAMONDS + u32::from(d))
                .collect::<Vec<_>>()
        );
        value["pattern"] = json!("the tile on cell (x, y) is pattern_tiles[(y % 4) * 4 + x % 4]");
    }
    value
}

fn describe_json(env: &dyn Env) -> Value {
    let natures: Vec<Value> = (0u8..)
        .zip(NATURES)
        .map(|(n, name)| {
            json!({
                "number": n,
                "name": name,
                "letter": NATURE_LETTERS[usize::from(n)].to_string(),
                "colour": describe::hex(NATURE_COLOURS[usize::from(n)]),
                "paintable": !LIQUIDS.contains(&n),
            })
        })
        .collect();
    json!({
        "world": {
            "areas_per_side": crate::coords::GRID,
            "cells_per_area_side": 64,
            "areas": env.world().sectors.len(),
            "tile_sheets": env.world().sheets.len(),
        },
        "coordinates": "A cell is [x, y] of the whole world: x = area x * 64 + column, y = area y * 64 + row. An area (a sector of the game) is [x, y] of the 100 x 100 grid; cell [x, y] lies in area [x / 64, y / 64]. On the game's screen x runs down to the right and y down to the left.",
        "tiles": "A tile is sheet * 18 + diamond. A tile set (a sheet) is laid by its 4 x 4 pattern: tile_describe gives it. Blends lay a tile over the ground through a mask (tiles_list kind mask), or through its own alpha without one (a decal).",
        "natures": natures,
        "ways": {"walkable": "creatures walk it", "arrows": "blocked to walkers, arrows fly over (water, a fence)", "solid": "blocked to all (a wall, a rock)"},
        "layers": ["tiles", "blends", "blocked", "ground", "settlement"],
        "shapes": ["cells", "rectangle", "line", "polygon", "fill", "brush", "stroke"],
        "render_modes": ["tiles", "ground", "blocked", "heights", "light", "changes", "settlement", "objects"],
        "land": {
            "corners": "Heights and light belong to the corners between the cells, which the cells about a corner share, across the areas' borders; the land tools change the corners of the cells a shape covers, and with soft (up to 8) those up to soft corners beyond, less the farther.",
            "heights": format!("pixels at the game's zoom 1, in steps of {} from {} to {}; 0 the ground's level. A rise of 5 is gentle, 40 a steep bank: the world holds only gentle relief.", relief::STEP, relief::LOWEST, relief::HIGHEST),
            "light": format!("255 full light, darker in steps of {} down to {}: the ground's shading, which the night darkens further.", relief::LIGHT_STEP, relief::DARKEST),
            "standing": "Where creatures stand follows the ground they stood on; bridges and walkways above it stay.",
            "buildings": "keep_buildings (on by default) leaves the corners of buildings' cells and doors where they are.",
            "scenery": "Trees, rocks and other objects on a cell whose ground rises or sinks rise or sink with it.",
            "water": "water_paint lays a liquid of an area's slot 1 or 2 over cells (the ground type water A or B), digs its bed depth pixels deep and its banks half as deep, and makes it blocked with arrows flying over (or walkable, a ford); removing it leaves a ground type and fills its bed to the ground's level. Each area names the material of its two slots: material sets it in the areas painted.",
        },
        "objects": {
            "naming": "Static objects (trees, bushes, rocks, fences, ground details, buildings' parts) stand on cells; objects_list names each by its cell and its slot, its place among its cell's objects, which an edit of another object of the cell may change.",
            "types": "objects_catalog lists the types the tools place, the most used first, by query (English words, or the makers' mostly German names) and group, with a sheet of their pictures; a ground detail's type has variants, the squares of its picture.",
            "edits": "object_place places one object on a cell, or scatters types over a shape at a density (default 0.2) on the cells free for them; object_move and object_copy carry objects by whole cells; object_delete takes them away. Each is one step to undo.",
            "blocking": "An object placed blocks the cells its type blocks where it stands, its footprint (a tree its trunk's cell, solid; a fence its own, open to arrows); one taken away frees them unless another object's footprint holds them. block false, or unblock false, leaves the cells as they are.",
            "ground_decals": "A type's ground stamp, the decals that the world paints on the cells about its objects' feet (a tree's trunk base, roots and soil), is laid with an object, moved with it and taken off with it, unless another object's stamp holds a decal; ground_decals in objects_catalog counts them.",
            "height": "An object stands on its cell's ground: placed or carried, it follows the ground's height there, and it rises and sinks with the land under it.",
            "buildings": "A building's own objects (its anchor, its floors, a teleport) are left alone, and no object goes into a building's cells.",
        },
        "object_groups": Group::ALL.map(Group::name),
        "areas": {
            "properties": "Each area (sector) has an entry in the world's index: its music (a sound id with a name such as MUSIC_WOOD01), its region (the number that the regions' kills and the overview map follow), whether it is a dungeon (lit by a grey ramp at any hour), its ambience (the fliers over the camera and the ambient sound) and its weather (rain, fog, snow or butterflies, or none). areas_list gives the values the world's areas take, with an example of each; area_set sets them, or takes them all from an area (like).",
            "new": "area_create makes an area in an empty place of the grid: the next id, the properties and liquids of an area beside it (or like), its ground of one tile set laid by its pattern (default: the commonest of the area beside it), flat and fully lit, its border at the heights and light of the areas about it. An area beside no other is reachable only by a portal. area_delete takes away an area the map made (with confirm).",
            "pieces": "region_copy lays a copy of a rectangle of cells elsewhere; stamp_save keeps one as a named stamp, stamp_apply lays it, stamps_list and stamp_delete manage them. parts chooses what is laid: ground (tiles, decals, nature), heights, light, ways and objects, each true unless given false; the objects laid take the place of those of the cells laid over. A building comes whole, with its record and the inside layers of its floors, when the rectangle holds all of it; its doors, which the scripts place, do not come. A paste is refused over a building's cells, outside the world's areas, or where it would lay a building across an area's border.",
        },
        "life": {
            "what": "The map's life adds creatures (monsters and characters), items on the ground, chests and portals to the world, kept in the project's layer as life/placements.ron. The game makes them as the world's scripts make theirs when a game starts or loads: each creature once per game (killed, it stays dead), each item until taken, each chest until opened. Games of a map with life run only on this build of the game.",
            "tools": "life_catalog finds the types; creature_add, item_add, chest_add and portal_add place; life_list, life_move and life_delete name them by id. Each is one step to undo. A thing stands on a walkable cell of an area of the map, one thing a cell; validate tells a thing whose cell has since become blocked or whose area was taken away.",
            "levels": "A creature without a level takes its area's, by the hero's level as the game makes a script's; with one, it is held to its area's levels and scaled by the difficulty.",
        },
        "liquid_materials": (0u8..).zip(MATERIALS).map(|(n, m)| json!({"number": n, "name": m.name, "kind": m.kind, "clear": m.clear})).collect::<Vec<_>>(),
        "limits": {
            "cells_per_paint": MOST_CELLS,
            "cells_per_paint_confirmed": MOST_CONFIRMED,
            "objects_per_edit": MOST_OBJECTS,
            "objects_per_edit_confirmed": MOST_OBJECTS_CONFIRMED,
            "piece_side": pieces::MOST_SIDE,
            "region_side": schematic::MOST_SIDE,
            "listed": MOST_LISTED,
        },
        "rules": [
            "Every paint and land operation is one step to undo, in your name, recorded in the journal and kept unsaved until saved.",
            "Try an edit with dry_run first to see how many cells and areas it changes.",
            "Stairs, doors, teleports and entrances keep their codes; cells under water keep their nature, which water_paint alone changes.",
            "Every object edit is one step to undo too; try it with dry_run first.",
            "A save checks every area and backs up the files it replaces; a revert drops everyone's unsaved changes and needs confirm.",
        ],
        "you_are": env.author(),
        "agents_may_save": env.project().meta.agents_may_save,
    })
}

/// An area's properties, for an agent.
fn entry_json(env: &dyn Env, entry: Option<&opensacred_data::world::SectorEntry>) -> Value {
    let Some(entry) = entry else {
        return Value::Null;
    };
    json!({
        "id": entry.id,
        "music": entry.music,
        "music_name": env.music_name(entry.music),
        "region": entry.area,
        "dungeon": entry.dungeon,
        "weather": areas::weather_name(&entry.weather),
        "ambience": entry.nature,
        "file": entry.file,
    })
}

/// The values an area may take, as the world's areas take them, and the areas the map made.
fn areas_list(doc: &Doc, env: &dyn Env) -> Value {
    let world = doc.index(env.world());
    let choices = areas::choices(&world);
    let example = |at: At| json_area(at);
    json!({
        "music": choices.music.iter().map(|c| json!({
            "music": c.value, "name": env.music_name(c.value), "areas": c.uses, "example": example(c.example),
        })).collect::<Vec<_>>(),
        "regions": choices.regions.iter().map(|c| json!({
            "region": c.value, "areas": c.uses, "example": example(c.example),
        })).collect::<Vec<_>>(),
        "weathers": choices.weathers.iter().map(|c| json!({
            "weather": areas::weather_name(&c.value), "areas": c.uses, "example": example(c.example),
        })).collect::<Vec<_>>(),
        "ambiences": choices.natures.iter().map(|c| json!({
            "ambience": c.value, "areas": c.uses, "example": example(c.example),
        })).collect::<Vec<_>>(),
        "made_by_map": doc.made_areas(env.world()).into_iter().map(json_area).collect::<Vec<_>>(),
        "changed_by_map": doc.entries().keys().copied().map(json_area).collect::<Vec<_>>(),
        "next_id": areas::next_id(&world),
        "told": "area_set takes a music by number or name, a region by number, the weather of an example area (weather_from), dungeon and ambience (the fliers and the ambient sound); like takes all of them from an area",
    })
}

/// Makes area `at`, its properties and liquids those of `like` or of the first area beside it,
/// its ground of `tile_set` (else the commonest of that area) and `nature`.
#[expect(
    clippy::too_many_arguments,
    reason = "an operation's own arguments and those every edit takes"
)]
fn area_create(
    doc: &mut Doc,
    env: &mut dyn Env,
    at: At,
    like: Option<At>,
    tile_set: Option<u32>,
    nature: Option<NatureRef>,
    dry_run: bool,
    request: &Value,
) -> Result<Reply, String> {
    if at.0 >= crate::coords::GRID || at.1 >= crate::coords::GRID {
        return Err(format!(
            "area {},{} lies off the world's grid of {} x {}",
            at.0,
            at.1,
            crate::coords::GRID,
            crate::coords::GRID
        ));
    }
    let world = env.world().clone();
    if doc.entry(at, &world).is_some() {
        return Err(format!("area {},{} is there already", at.0, at.1));
    }
    let like = match like {
        Some(l) if doc.entry(l, &world).is_some() => Some(l),
        Some(l) => return Err(format!("no area {},{} to take after", l.0, l.1)),
        None => areas::about(at)
            .into_iter()
            .find(|&a| doc.entry(a, &world).is_some()),
    };
    let like_entry = like.and_then(|l| doc.entry(l, &world));
    let like_sector = like.and_then(|l| doc.sector(l).cloned().or_else(|| env.base(l)));
    let catalog = env.catalog().ok();
    let (art, ground) = match tile_set {
        Some(set) => {
            let sheet = catalog
                .as_ref()
                .and_then(|c| c.sheet(set))
                .ok_or_else(|| format!("the world uses no tile set {set}: see tiles_list"))?;
            (Art::of(sheet), sheet.nature)
        }
        None => {
            let (tile, nature) = like_sector
                .as_deref()
                .and_then(areas::commonest_ground)
                .ok_or("no area beside it to take its ground from: give tile_set")?;
            match catalog.as_ref().and_then(|c| c.sheet(tile / DIAMONDS)) {
                Some(sheet) => (Art::of(sheet), nature),
                None => (Art::exact(tile), nature),
            }
        }
    };
    let nature = match nature {
        Some(nature) => nature.resolve()?,
        None => ground,
    };
    if LIQUIDS.contains(&nature) {
        return Err("a new area's ground is no liquid's: lay water with water_paint after".into());
    }
    let id = areas::next_id(&doc.index(&world));
    let entry = areas::new_entry(at, id, like_entry.as_ref());
    let liquids = like_sector.as_ref().map_or([0, 1], |s| s.liquids);
    let sector = {
        let cells = Cells::new(doc, &*env);
        areas::new_sector(at, id, art, nature, liquids, &|c| cells.cell(c))
    };
    doc.begin_as("area_create", env.author())
        .map_err(|e| format!("{e:#}"))?;
    doc.create_sector(sector);
    doc.set_entry(at, &world, |e| {
        *e = Some(entry.clone());
        true
    });
    let told = match like {
        Some(l) => format!(
            "made area {},{} (id {id}), its properties like area {},{}'s",
            at.0, at.1, l.0, l.1
        ),
        None => format!("made area {},{} (id {id})", at.0, at.1),
    };
    let mut reply = conclude_told(
        doc,
        env,
        "area_create",
        4096,
        dry_run,
        request,
        Some(told.clone()),
    )?;
    reply.value["told"] = json!(told);
    reply.value["properties"] = entry_json(&*env, Some(&entry));
    reply.value["like"] = json!(like.map(json_area));
    reply.value["tile_set"] = json!(art.sheet);
    reply.value["nature"] = json!(NATURES[usize::from(nature)]);
    reply.value["reachable"] = json!(
        areas::about(at)
            .into_iter()
            .take(4)
            .any(|a| doc.entry(a, &world).is_some())
    );
    Ok(reply)
}

/// Lays `piece` with its first cell on `at` as the operation `name`, as one step.
#[expect(
    clippy::too_many_arguments,
    reason = "a paste's own arguments and those every edit takes"
)]
fn lay(
    doc: &mut Doc,
    env: &mut dyn Env,
    name: &str,
    piece: &pieces::Piece,
    at: GlobalCell,
    parts: Parts,
    dry_run: bool,
    request: &Value,
) -> Result<Reply, String> {
    let catalog = env.objects()?;
    doc.begin_as(name, env.author())
        .map_err(|e| format!("{e:#}"))?;
    let mut done = Pasted::default();
    if let Err(e) = pieces::paste(doc, &|a| env.base(a), &catalog, piece, at, parts, &mut done) {
        doc.abort();
        return Err(e);
    }
    let told = format!(
        "laid {} cells, {} objects and {} buildings at {},{}",
        done.cells, done.objects, done.buildings, at.x, at.y
    );
    let mut reply = conclude_told(
        doc,
        env,
        name,
        done.cells,
        dry_run,
        request,
        Some(told.clone()),
    )?;
    reply.value["told"] = json!(told);
    reply.value["laid"] = json!({
        "cells": done.cells,
        "objects": done.objects,
        "buildings": done.buildings,
        "objects_replaced": done.replaced,
        "size": piece.size,
    });
    Ok(reply)
}

fn area_info(doc: &Doc, env: &dyn Env, at: At) -> Result<Reply, String> {
    let entry = doc.entry(at, env.world());
    let Some(entry) = entry else {
        return Ok(Reply::of(json!({"area": json_area(at), "exists": false})));
    };
    let cells = Cells::new(doc, env);
    let sector = cells
        .sector(at)
        .ok_or_else(|| format!("area {},{} did not read", at.0, at.1))?;
    let mut natures: BTreeMap<&str, usize> = BTreeMap::new();
    let mut ways: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut doors, mut special, mut settlement, mut blends) = (0, 0, 0, 0);
    let (mut lowest, mut highest) = (i8::MAX, i8::MIN);
    for cell in &sector.cells {
        for &height in &cell.heights {
            (lowest, highest) = (lowest.min(height), highest.max(height));
        }
        *natures
            .entry(NATURES[usize::from(inspect::nature(cell))])
            .or_default() += 1;
        *ways.entry(way_name(Way::of(cell))).or_default() += 1;
        doors += usize::from(cell.flags & 0x4 != 0);
        special += usize::from(matches!(cell.ground & 0xF, 3 | 5..=10));
        settlement += usize::from(cell.flags & 0x2 != 0);
        blends += usize::from(!cell.overlays.is_empty());
    }
    let corner = GlobalCell::new(i64::from(at.0) * 64, i64::from(at.1) * 64);
    Ok(Reply::of(json!({
        "area": json_area(at),
        "exists": true,
        "id": entry.id,
        "music": entry.music,
        "music_name": env.music_name(entry.music),
        "region": entry.area,
        "dungeon": entry.dungeon,
        "weather": areas::weather_name(&entry.weather),
        "ambience": entry.nature,
        "made_by_map": doc.made(at, env.world()),
        "cells_from": json_cell(corner),
        "cells_to": json_cell(GlobalCell::new(corner.x + 63, corner.y + 63)),
        "unsaved": doc.dirty().contains(&at),
        "natures": natures,
        "ways": ways,
        "doors": doors,
        "special_cells": special,
        "settlement_cells": settlement,
        "cells_with_blends": blends,
        "heights": {"lowest": lowest, "highest": highest},
        "liquid_1": relief::material_name(sector.liquids[0]),
        "liquid_2": relief::material_name(sector.liquids[1]),
        "objects": sector.statics.len(),
        "buildings": sector.buildings.len(),
    })))
}

/// Whether `data` at `cell` matches `matching`.
fn matches(
    matching: &Match,
    natures: Option<u8>,
    cell: GlobalCell,
    data: &Cell,
    cells: &Cells,
) -> bool {
    natures.is_none_or(|n| inspect::nature(data) == n)
        && matching.way.is_none_or(|w| Way::of(data) == w.way())
        && matching.tile_set.is_none_or(|s| data.tile / DIAMONDS == s)
        && matching
            .settlement
            .is_none_or(|s| (data.flags & 0x2 != 0) == s)
        && matching.door.is_none_or(|d| (data.flags & 0x4 != 0) == d)
        && matching
            .special
            .is_none_or(|s| matches!(data.ground & 0xF, 3 | 5..=10) == s)
        && matching
            .blends
            .is_none_or(|b| !data.overlays.is_empty() == b)
        && matching
            .changed
            .is_none_or(|c| cells.saved(cell).is_some_and(|saved| saved != *data) == c)
}

fn cells_query(
    doc: &Doc,
    env: &dyn Env,
    region: Region,
    matching: &Match,
    limit: Option<usize>,
) -> Result<Reply, String> {
    let nature = matching
        .nature
        .as_ref()
        .map(NatureRef::resolve)
        .transpose()?;
    let limit = limit.unwrap_or(100).min(MOST_LISTED);
    let cells = Cells::new(doc, env);
    let (mut count, mut present) = (0usize, 0usize);
    let (mut x0, mut y0, mut x1, mut y1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
    let mut listed = Vec::new();
    for cell in region.cells() {
        let Some(data) = cells.cell(cell) else {
            continue;
        };
        present += 1;
        if !matches(matching, nature, cell, &data, &cells) {
            continue;
        }
        count += 1;
        (x0, y0, x1, y1) = (
            x0.min(cell.x),
            y0.min(cell.y),
            x1.max(cell.x),
            y1.max(cell.y),
        );
        if listed.len() < limit {
            listed.push(json_cell(cell));
        }
    }
    Ok(Reply::of(json!({
        "cells_in_region": present,
        "matching": count,
        "from": if count == 0 { Value::Null } else { json!([x0, y0]) },
        "to": if count == 0 { Value::Null } else { json!([x1, y1]) },
        "cells": listed,
        "truncated": count > listed.len(),
    })))
}

fn render(
    doc: &Doc,
    env: &mut dyn Env,
    region: Region,
    mode: RenderMode,
    format: Format,
    cell_pixels: Option<u32>,
) -> Result<Reply, String> {
    let catalog = if mode == RenderMode::Tiles {
        Some(env.catalog()?)
    } else {
        None
    };
    let kinds = if mode == RenderMode::Objects {
        Some(env.objects()?)
    } else {
        None
    };
    let cells = Cells::new(doc, &*env);
    // The group of the cell's object, a ground detail's only where it has no other; none for a
    // building's own; none at all for a cell without objects.
    let marker = |cell: GlobalCell| -> Option<Option<Group>> {
        let sector = cells.sector(cell.sector()?)?;
        let list = objects::in_cell(&sector.statics, u16::try_from(cell.index()).ok()?);
        let groups: Vec<Option<Group>> = list
            .iter()
            .map(|o| {
                if objects::locked(o) {
                    None
                } else {
                    Some(
                        kinds
                            .as_ref()
                            .and_then(|c| c.of_object(o))
                            .map_or(Group::Other, |t| t.group),
                    )
                }
            })
            .collect();
        groups
            .iter()
            .find(|g| **g != Some(Group::Detail))
            .or(groups.first())
            .copied()
    };
    let colour = |cell: GlobalCell| -> [u8; 4] {
        let Some(data) = cells.cell(cell) else {
            return [0, 0, 0, 255];
        };
        let nature = NATURE_COLOURS[usize::from(inspect::nature(&data))];
        let [r, g, b] = match mode {
            RenderMode::Tiles => catalog
                .as_ref()
                .and_then(|c| c.sheet(data.tile / DIAMONDS))
                .and_then(|s| s.colour)
                .unwrap_or([128, 128, 128]),
            RenderMode::Ground => nature,
            RenderMode::Blocked => match (data.flags & 0x4 != 0, Way::of(&data)) {
                (true, _) => [255, 215, 30],
                (false, Way::Walkable) => [60, 150, 60],
                (false, Way::ArrowsPass) => [60, 110, 220],
                (false, Way::Solid) => [200, 40, 40],
            },
            RenderMode::Heights => {
                let mean = data.heights.iter().map(|&h| i32::from(h)).sum::<i32>() / 4;
                let level = u8::try_from((mean + 128).clamp(0, 255)).unwrap_or(128);
                if relief::is_liquid(&data) {
                    [level / 3, level / 2, level]
                } else {
                    [level, level, level]
                }
            }
            RenderMode::Light => {
                let mean = data.light.iter().map(|&l| u32::from(l)).sum::<u32>() / 4;
                let level = u8::try_from(mean).unwrap_or(u8::MAX);
                [level, level, level / 2 + 64]
            }
            RenderMode::Changes => {
                if cells.saved(cell).is_some_and(|saved| saved != data) {
                    [255, 60, 200]
                } else {
                    nature.map(|v| v / 3)
                }
            }
            RenderMode::Settlement => {
                if data.flags & 0x2 != 0 {
                    [70, 140, 255]
                } else {
                    nature.map(|v| v / 3)
                }
            }
            RenderMode::Objects => match marker(cell) {
                Some(Some(group)) => group.colour(),
                Some(None) => [230, 40, 40],
                None => nature.map(|v| v / 3),
            },
        };
        [r, g, b, 255]
    };
    match format {
        Format::Png => {
            let (columns, rows) = region.size();
            let fitted = u32::try_from((1024 / columns.max(rows)).clamp(1, 16)).unwrap_or(4);
            let png = schematic::png(region, cell_pixels.unwrap_or(fitted), colour)
                .map_err(|e| format!("{e:#}"))?;
            let legend = match mode {
                RenderMode::Tiles => {
                    "each cell its tile set's average colour; yellow lines are the areas' borders"
                }
                RenderMode::Ground => {
                    "each cell its ground type's colour (describe lists them); yellow lines are the areas' borders"
                }
                RenderMode::Blocked => {
                    "green walkable, blue blocked with arrows flying over, red solid, yellow doors"
                }
                RenderMode::Heights => {
                    "grey by height: brighter is higher, mid grey the ground's level; liquids' beds blue"
                }
                RenderMode::Light => "by the ground's light: bright full light, darker shaded",
                RenderMode::Changes => {
                    "pink the cells that differ from what was saved, the rest dimmed"
                }
                RenderMode::Settlement => "blue a settlement's ground, the rest dimmed",
                RenderMode::Objects => {
                    "a cell's objects by group: dark green trees, light green plants, grey rocks, \
                     brown walls and fences, sand ground details, red buildings' parts and their \
                     own objects, purple other; the cells without objects dimmed"
                }
            };
            Ok(Reply {
                value: json!({
                    "from": json_cell(region.from),
                    "to": json_cell(region.to),
                    "legend": legend,
                    "orientation": "seen from straight above: x to the right, y down (the game's screen turns this 45 degrees)",
                }),
                images: vec![png],
            })
        }
        Format::Text => {
            let symbol = |cell: GlobalCell| -> char {
                let Some(data) = cells.cell(cell) else {
                    return ' ';
                };
                match mode {
                    RenderMode::Blocked => match (data.flags & 0x4 != 0, Way::of(&data)) {
                        (true, _) => 'D',
                        _ if matches!(data.ground & 0xF, 3 | 5..=10) => 'S',
                        (false, Way::Walkable) => '.',
                        (false, Way::ArrowsPass) => '=',
                        (false, Way::Solid) => '#',
                    },
                    RenderMode::Changes => {
                        if cells.saved(cell).is_some_and(|saved| saved != data) {
                            '*'
                        } else {
                            '.'
                        }
                    }
                    RenderMode::Settlement => {
                        if data.flags & 0x2 != 0 {
                            'S'
                        } else {
                            '.'
                        }
                    }
                    RenderMode::Heights => {
                        let mean = data.heights.iter().map(|&h| i32::from(h)).sum::<i32>() / 4;
                        if relief::is_liquid(&data) {
                            '~'
                        } else {
                            char::from_digit(
                                u32::try_from((mean + 100).clamp(0, 199) / 20).unwrap_or(5),
                                10,
                            )
                            .unwrap_or('?')
                        }
                    }
                    RenderMode::Light => {
                        let mean = data.light.iter().map(|&l| u32::from(l)).sum::<u32>() / 4;
                        char::from_digit(mean * 9 / 255, 10).unwrap_or('?')
                    }
                    RenderMode::Objects => match marker(cell) {
                        Some(Some(group)) => group.letter(),
                        Some(None) => 'H',
                        None => '.',
                    },
                    RenderMode::Tiles | RenderMode::Ground => {
                        NATURE_LETTERS[usize::from(inspect::nature(&data))]
                    }
                }
            };
            let legend = match mode {
                RenderMode::Blocked => {
                    ". walkable, = blocked with arrows over, # solid, D door, S stairs or another special code"
                }
                RenderMode::Changes => "* differs from what was saved, . does not",
                RenderMode::Settlement => "S a settlement's ground, . not",
                RenderMode::Heights => {
                    "0 to 9 by height, 5 the ground's level (a digit 20 pixels), ~ a liquid"
                }
                RenderMode::Light => "0 to 9 by the ground's light, 9 full light",
                RenderMode::Objects => {
                    "a cell's objects: T tree, p plant, R rock, W wall or fence, , ground detail, \
                     B building's part, H a building's own, o other, . none"
                }
                RenderMode::Tiles | RenderMode::Ground => {
                    "a letter a ground type: describe lists them"
                }
            };
            Ok(Reply::of(json!({
                "legend": legend,
                "map": schematic::text(region, symbol),
            })))
        }
    }
}

/// The tools an MCP client is offered: each operation's name, what it does, and its arguments'
/// schema.
pub fn tools() -> Vec<Value> {
    let cell = json!({"type": "array", "items": {"type": "integer"}, "minItems": 2, "maxItems": 2, "description": "[x, y] of a cell of the world"});
    let area = json!({"type": "array", "items": {"type": "integer", "minimum": 0, "maximum": 99}, "minItems": 2, "maxItems": 2, "description": "[x, y] of an area (sector) of the 100 x 100 grid"});
    let nature = json!({"oneOf": [{"type": "integer", "minimum": 0, "maximum": 15}, {"type": "string"}], "description": "a ground type's number or name (describe lists them)"});
    let way = json!({"type": "string", "enum": ["walkable", "arrows", "solid"]});
    let empty = json!({"type": "object", "properties": {}, "additionalProperties": false});
    let region = |extra: Value| {
        let mut properties = json!({"from": cell.clone(), "to": cell.clone()});
        if let (Some(props), Some(more)) = (properties.as_object_mut(), extra.as_object()) {
            props.extend(more.clone());
        }
        json!({"type": "object", "properties": properties, "required": ["from", "to"], "additionalProperties": false})
    };
    let shape = json!({
        "type": "object",
        "description": "The cells to paint. kind cells {cells}; rectangle {from, to}; line {from, to, width}; polygon {points}; fill {from} (the cells joined to it that are alike for this layer); brush {at, size}; stroke {points, size}.",
        "properties": {
            "kind": {"type": "string", "enum": ["cells", "rectangle", "line", "polygon", "fill", "brush", "stroke"]},
            "cells": {"type": "array", "items": cell.clone()},
            "from": cell.clone(), "to": cell.clone(), "at": cell.clone(),
            "points": {"type": "array", "items": cell.clone()},
            "width": {"type": "integer", "minimum": 1, "maximum": 15},
            "size": {"type": "integer", "minimum": 1, "maximum": 15},
        },
        "required": ["kind"],
    });
    let paint = json!({
        "type": "object",
        "description": "What to lay. tiles: tile_set (by its pattern) or tile, or look_from a cell; keep_blends. blends: tile_set or tile, mask (none for a decal), or erase. blocked: way. ground: nature. settlement: settlement true or false.",
        "properties": {
            "layer": {"type": "string", "enum": ["tiles", "blends", "blocked", "ground", "settlement"]},
            "tile_set": {"type": "integer"}, "tile": {"type": "integer"}, "look_from": cell.clone(),
            "keep_blends": {"type": "boolean"}, "mask": {"type": "integer"}, "erase": {"type": "boolean"},
            "way": way.clone(), "nature": nature.clone(), "settlement": {"type": "boolean"},
        },
        "required": ["layer"],
        "additionalProperties": false,
    });
    let tool = |name: &str, description: &str, schema: Value| json!({"name": name, "description": description, "inputSchema": schema});
    // A land operation's schema: its shape, its own arguments, and those every edit takes.
    let land = |own: Value, buildings: bool| {
        let mut properties = json!({
            "shape": shape.clone(),
            "soft": {"type": "integer", "minimum": 0, "maximum": 8, "description": "a soft edge: the corners up to this many beyond the shape, less the farther"},
            "dry_run": {"type": "boolean"},
            "confirm_large": {"type": "boolean"},
        });
        if buildings {
            properties["keep_buildings"] = json!({"type": "boolean", "description": "leave buildings' and doors' corners alone (default true)"});
        }
        if let (Some(props), Some(more)) = (properties.as_object_mut(), own.as_object()) {
            props.extend(more.clone());
        }
        json!({"type": "object", "properties": properties, "required": ["shape"], "additionalProperties": false})
    };
    let amount = json!({"type": "integer", "minimum": 1, "maximum": 250, "description": "pixels, in steps of 5 (default 5)"});
    let group = json!({"type": "string", "enum": Group::ALL.map(Group::name)});
    let parts = json!({
        "type": "object",
        "description": "What is laid of the piece, each true unless given false: ground (tiles, decals, nature), heights, light, ways (blocked cells, codes, settlement), objects (in place of those of the cells laid over). A building's cells are laid whole.",
        "properties": {"ground": {"type": "boolean"}, "heights": {"type": "boolean"}, "light": {"type": "boolean"}, "ways": {"type": "boolean"}, "objects": {"type": "boolean"}},
        "additionalProperties": false,
    });
    let select = json!({
        "type": "object",
        "description": "Which objects: objects, a list of {cell, slot} (objects_list gives them); and every object of a region from..to, of a type, group or query if given. A building's own objects are never taken.",
        "properties": {
            "objects": {"type": "array", "items": {"type": "object", "properties": {"cell": cell.clone(), "slot": {"type": "integer", "minimum": 0}}, "required": ["cell"], "additionalProperties": false}},
            "from": cell.clone(), "to": cell.clone(),
            "type": {"type": "integer"}, "group": group.clone(), "query": {"type": "string"},
        },
        "additionalProperties": false,
    });
    vec![
        tool(
            "describe",
            "What the map's world is and how to name things in it: coordinates, ground types with their letters and colours, blocked modes, layers, shapes, limits, rules. Call it first.",
            empty.clone(),
        ),
        tool(
            "project_status",
            "The map project: its unsaved areas, the steps to undo and redo, who holds it, whether agents may save, the last journal entries.",
            empty.clone(),
        ),
        tool(
            "area_info",
            "One area (sector) of 64 x 64 cells: whether it exists, music, region, dungeon, counts of its cells by ground type and way, doors, objects.",
            json!({"type": "object", "properties": {"area": area}, "required": ["area"], "additionalProperties": false}),
        ),
        tool(
            "cell_get",
            "One cell: its tile and blends, ground type, way, flags, heights, light, the objects in it, whether it changed since the save.",
            json!({"type": "object", "properties": {"cell": cell.clone()}, "required": ["cell"], "additionalProperties": false}),
        ),
        tool(
            "cells_query",
            "Find the cells of a region (at most 512 a side) that match every criterion given; answers how many, their bounds and the first ones.",
            region(
                json!({"match": {"type": "object", "properties": {"nature": nature.clone(), "way": way.clone(), "tile_set": {"type": "integer"}, "settlement": {"type": "boolean"}, "door": {"type": "boolean"}, "special": {"type": "boolean"}, "blends": {"type": "boolean"}, "changed": {"type": "boolean"}}, "additionalProperties": false}, "limit": {"type": "integer", "minimum": 0, "maximum": 500}}),
            ),
        ),
        tool(
            "objects_list",
            "The static objects (trees, rocks, fences, houses' parts) whose cells lie in a region, each with its cell and slot (which object_move, object_copy and object_delete take), its type, name and group; of a type, group or query if given.",
            region(
                json!({"limit": {"type": "integer", "minimum": 0, "maximum": 500}, "type": {"type": "integer"}, "group": group.clone(), "query": {"type": "string"}}),
            ),
        ),
        tool(
            "objects_catalog",
            "The types of objects the tools place, the most used first: by query (English words such as tree, bush, rock, fence, flower, barrel; or the makers' German names) and group; each with its uses, size, group and the cells it blocks. picture adds a sheet of their pictures (up to 48).",
            json!({"type": "object", "properties": {"query": {"type": "string"}, "group": group.clone(), "offset": {"type": "integer", "minimum": 0}, "limit": {"type": "integer", "minimum": 1, "maximum": 500}, "picture": {"type": "boolean"}}, "additionalProperties": false}),
        ),
        tool(
            "object_place",
            "Place an object of a type on a cell (at), or scatter types over a shape's cells at a density (default 0.2, the share of the free cells; seed for another pattern). It stands on the ground's height and blocks the cells its type blocks unless block is false. One step to undo; try it with dry_run.",
            json!({"type": "object", "properties": {"type": {"type": "integer"}, "variant": {"type": "integer", "minimum": 0, "description": "a ground detail's square"}, "types": {"type": "array", "items": {"oneOf": [{"type": "integer"}, {"type": "object", "properties": {"type": {"type": "integer"}, "variant": {"type": "integer"}}, "required": ["type"]}]}, "description": "types to scatter among"}, "at": cell.clone(), "shape": shape.clone(), "density": {"type": "number", "exclusiveMinimum": 0, "maximum": 1}, "seed": {"type": "integer", "minimum": 0}, "block": {"type": "boolean"}, "dry_run": {"type": "boolean"}, "confirm_large": {"type": "boolean"}}, "additionalProperties": false}),
        ),
        tool(
            "object_move",
            "Move objects by whole cells (by [dx, dy]: x to the right, y down), across areas; each follows the ground's height where it goes, frees the cells it blocked and blocks its new ones unless block is false. One step to undo.",
            json!({"type": "object", "properties": {"select": select.clone(), "by": cell.clone(), "block": {"type": "boolean"}, "dry_run": {"type": "boolean"}, "confirm_large": {"type": "boolean"}}, "required": ["select", "by"], "additionalProperties": false}),
        ),
        tool(
            "object_copy",
            "Copy objects by whole cells (by [dx, dy]), the copies blocking their cells as their types do unless block is false. One step to undo.",
            json!({"type": "object", "properties": {"select": select.clone(), "by": cell.clone(), "block": {"type": "boolean"}, "dry_run": {"type": "boolean"}, "confirm_large": {"type": "boolean"}}, "required": ["select", "by"], "additionalProperties": false}),
        ),
        tool(
            "object_delete",
            "Take objects away, freeing the cells they blocked that no other object holds unless unblock is false. One step to undo.",
            json!({"type": "object", "properties": {"select": select, "unblock": {"type": "boolean"}, "dry_run": {"type": "boolean"}, "confirm_large": {"type": "boolean"}}, "required": ["select"], "additionalProperties": false}),
        ),
        tool(
            "tiles_list",
            "The tile sets the world uses, the most used first: kind ground (by nature), blend, decal, or mask; filter by a colour's name (\"green\", \"dark\", \"sand\").",
            json!({"type": "object", "properties": {"kind": {"type": "string", "enum": ["ground", "blend", "decal", "mask"]}, "nature": nature.clone(), "colour": {"type": "string"}, "offset": {"type": "integer", "minimum": 0}, "limit": {"type": "integer", "minimum": 1, "maximum": 500}}, "additionalProperties": false}),
        ),
        tool(
            "tile_describe",
            "One tile set: its uses, ground type, colour and the 16 tiles of its 4 x 4 pattern.",
            json!({"type": "object", "properties": {"tile_set": {"type": "integer"}}, "required": ["tile_set"], "additionalProperties": false}),
        ),
        tool(
            "paint",
            "Paint cells: tiles, blends, blocked, ground type or settlement, over a shape. One step to undo. Try it with dry_run first; more than 65,536 cells needs confirm_large.",
            json!({"type": "object", "properties": {"paint": paint, "shape": shape.clone(), "dry_run": {"type": "boolean"}, "confirm_large": {"type": "boolean"}}, "required": ["paint", "shape"], "additionalProperties": false}),
        ),
        tool(
            "terrain_raise",
            "Raise the land under a shape by an amount of pixels (the corners of its cells, as one grid across areas). One step to undo.",
            land(json!({"amount": amount.clone()}), true),
        ),
        tool(
            "terrain_lower",
            "Lower the land under a shape by an amount of pixels. One step to undo.",
            land(json!({"amount": amount}), true),
        ),
        tool(
            "terrain_smooth",
            "Smooth the land under a shape: each corner toward the mean of those about it, by strength (default 0.5), passes times (default 1). One step to undo.",
            land(
                json!({"strength": {"type": "number", "exclusiveMinimum": 0, "maximum": 1}, "passes": {"type": "integer", "minimum": 1, "maximum": 10}}),
                true,
            ),
        ),
        tool(
            "terrain_flatten",
            "Bring the land under a shape to a height in pixels (default: its mean height). One step to undo.",
            land(
                json!({"height": {"type": "integer", "minimum": -125, "maximum": 125}}),
                true,
            ),
        ),
        tool(
            "light_paint",
            "Change the ground's light under a shape: light (a level, 255 full), darken or lighten (steps of 20), or smooth (a share). One step to undo.",
            land(
                json!({"light": {"type": "integer", "minimum": 0, "maximum": 255}, "darken": {"type": "integer", "minimum": 1, "maximum": 12}, "lighten": {"type": "integer", "minimum": 1, "maximum": 12}, "smooth": {"type": "number", "exclusiveMinimum": 0, "maximum": 1}}),
                false,
            ),
        ),
        tool(
            "water_paint",
            "Lay a liquid over a shape's cells (action add: its bed depth pixels deep, default 10; slot 1 or 2, the area's liquid; walkable for a ford; material sets the slot's material in the areas) or take it off (action remove: nature, the ground left, default grass). One step to undo.",
            land(
                json!({"action": {"type": "string", "enum": ["add", "remove"]}, "slot": {"type": "integer", "minimum": 1, "maximum": 2}, "depth": {"type": "integer", "minimum": 5, "maximum": 125}, "walkable": {"type": "boolean"}, "nature": nature.clone(), "material": {"oneOf": [{"type": "integer", "minimum": 0, "maximum": 13}, {"type": "string"}], "description": "a liquid material's number or name (describe lists them)"}}),
                true,
            ),
        ),
        tool(
            "areas_list",
            "The values the world's areas take, each with how many areas take it and an example: musics (with names), regions, weathers and ambiences; and the areas the map made or changed.",
            empty.clone(),
        ),
        tool(
            "area_create",
            "Make an area (sector, 64 x 64 cells) in an empty place of the 100 x 100 grid: its properties and liquids those of like or of an area beside it, its ground of tile_set (default: the commonest of that area's) and nature, flat and fully lit, meeting its neighbours without a step. One step to undo.",
            json!({"type": "object", "properties": {"area": area.clone(), "like": area.clone(), "tile_set": {"type": "integer"}, "nature": nature.clone(), "dry_run": {"type": "boolean"}}, "required": ["area"], "additionalProperties": false}),
        ),
        tool(
            "area_set",
            "Set an area's properties: like (take them all from another area), music (a number or a name from areas_list), region, weather_from (an area whose weather to take), dungeon, ambience. One step to undo.",
            json!({"type": "object", "properties": {"area": area.clone(), "like": area.clone(), "music": {"oneOf": [{"type": "integer"}, {"type": "string"}]}, "region": {"type": "integer", "minimum": 0, "maximum": 255}, "weather_from": area.clone(), "dungeon": {"type": "boolean"}, "ambience": {"type": "integer", "minimum": 0, "maximum": 255}, "dry_run": {"type": "boolean"}}, "required": ["area"], "additionalProperties": false}),
        ),
        tool(
            "area_delete",
            "Take away an area that the map made, its cells and objects with it. Needs confirm; one step to undo.",
            json!({"type": "object", "properties": {"area": area.clone(), "confirm": {"type": "boolean"}}, "required": ["area"], "additionalProperties": false}),
        ),
        tool(
            "region_copy",
            "Copy the rectangle of cells from..to (at most 256 a side) so that its first cell lies on at: the parts asked for, its objects, and the buildings whole in it (buildings, default true). One step to undo; try it with dry_run.",
            json!({"type": "object", "properties": {"from": cell.clone(), "to": cell.clone(), "at": cell.clone(), "parts": parts.clone(), "buildings": {"type": "boolean"}, "dry_run": {"type": "boolean"}}, "required": ["from", "to", "at"], "additionalProperties": false}),
        ),
        tool(
            "stamp_save",
            "Keep the rectangle of cells from..to as a named stamp of the project, with its objects and the buildings whole in it unless told otherwise; replace to keep it over one of that name.",
            json!({"type": "object", "properties": {"from": cell.clone(), "to": cell.clone(), "name": {"type": "string"}, "objects": {"type": "boolean"}, "buildings": {"type": "boolean"}, "replace": {"type": "boolean"}}, "required": ["from", "to", "name"], "additionalProperties": false}),
        ),
        tool(
            "stamps_list",
            "The project's stamps: each one's name, size, cells, objects and buildings, and where it was cut from.",
            empty.clone(),
        ),
        tool(
            "stamp_apply",
            "Lay a stamp so that its first cell lies on at, the parts asked for. One step to undo; try it with dry_run.",
            json!({"type": "object", "properties": {"name": {"type": "string"}, "at": cell.clone(), "parts": parts, "dry_run": {"type": "boolean"}}, "required": ["name", "at"], "additionalProperties": false}),
        ),
        tool(
            "stamp_delete",
            "Take a stamp away for good. Needs confirm.",
            json!({"type": "object", "properties": {"name": {"type": "string"}, "confirm": {"type": "boolean"}}, "required": ["name"], "additionalProperties": false}),
        ),
        tool(
            "life_catalog",
            "The types the map's life may place, by the names the game gives them: creatures (with their class, and foe: whether they attack the heroes as they are made), items that lie on the ground and may be taken (weapons, armour, rings, potions, amulets, runes...), and chests. Filter by kind (creature, item, chest), query words and foe.",
            json!({"type": "object", "properties": {"kind": {"type": "string", "enum": ["creature", "item", "chest"]}, "query": {"type": "string"}, "foe": {"type": "boolean"}, "limit": {"type": "integer", "minimum": 1, "maximum": 200}, "offset": {"type": "integer", "minimum": 0}}, "additionalProperties": false}),
        ),
        tool(
            "life_list",
            "The things the map's life places, each with its id, kind, type, name and cell: in a region from..to, or all; of a kind (creature, item, chest, portal).",
            json!({"type": "object", "properties": {"from": cell.clone(), "to": cell.clone(), "kind": {"type": "string", "enum": ["creature", "item", "chest", "portal"]}}, "additionalProperties": false}),
        ),
        tool(
            "creature_add",
            "Place a creature of a type from life_catalog on a walkable cell of the map, or a group of count (up to 30) on the free cells about it. level: its level before the difficulty's scaling, held to its area's levels (default: its area's, by the hero's). boss: a boss. hostile: true or false, else as its type is made (foe). heading: the way it faces in degrees. A creature placed is made once in each game; killed, it stays dead. One step to undo; try it with dry_run.",
            json!({"type": "object", "properties": {"type": {"type": "integer"}, "at": cell.clone(), "count": {"type": "integer", "minimum": 1, "maximum": 30}, "level": {"type": "integer", "minimum": 1, "maximum": 999}, "boss": {"type": "boolean"}, "hostile": {"type": "boolean"}, "heading": {"type": "integer", "minimum": 0, "maximum": 359}, "floor": {"type": "integer", "minimum": 0, "maximum": 255}, "seed": {"type": "integer", "minimum": 0}, "dry_run": {"type": "boolean"}}, "required": ["type", "at"], "additionalProperties": false}),
        ),
        tool(
            "item_add",
            "Lay an item of a type from life_catalog (kind item) on a walkable cell, made at its area's level as the game lays it. The hero may take it once in each game. One step to undo.",
            json!({"type": "object", "properties": {"type": {"type": "integer"}, "at": cell.clone(), "floor": {"type": "integer", "minimum": 0, "maximum": 255}, "dry_run": {"type": "boolean"}}, "required": ["type", "at"], "additionalProperties": false}),
        ),
        tool(
            "chest_add",
            "Set a chest (a type from life_catalog with kind chest, the first by default) on a walkable cell, and what it gives as it opens: items of the types listed, made at about the hero's level; a value, a run of random items and gold that it pays for, as the world's chests give (nothing in about one case of six); and randoms, a count of random items. It opens once in each game. One step to undo.",
            json!({"type": "object", "properties": {"type": {"type": "integer"}, "at": cell.clone(), "items": {"type": "array", "items": {"type": "integer"}}, "value": {"type": "integer", "minimum": 1}, "randoms": {"type": "integer", "minimum": 0, "maximum": 20}, "floor": {"type": "integer", "minimum": 0, "maximum": 255}, "dry_run": {"type": "boolean"}}, "required": ["at"], "additionalProperties": false}),
        ),
        tool(
            "portal_add",
            "A portal: the hero stepping on the cell from is put on the cell to, and back from to to from unless both_ways is false. Both cells walkable. Place an object on the cells to show it. One step to undo.",
            json!({"type": "object", "properties": {"from": cell.clone(), "to": cell.clone(), "both_ways": {"type": "boolean"}, "from_floor": {"type": "integer", "minimum": 0, "maximum": 255}, "to_floor": {"type": "integer", "minimum": 0, "maximum": 255}, "dry_run": {"type": "boolean"}}, "required": ["from", "to"], "additionalProperties": false}),
        ),
        tool(
            "life_move",
            "Move things of the map's life, by their ids from life_list, by whole cells; a portal's both ends. One step to undo.",
            json!({"type": "object", "properties": {"ids": {"type": "array", "items": {"type": "integer"}}, "by": cell.clone(), "dry_run": {"type": "boolean"}}, "required": ["ids", "by"], "additionalProperties": false}),
        ),
        tool(
            "life_delete",
            "Take things of the map's life away: by their ids, or those of a region from..to, of a kind. One step to undo.",
            json!({"type": "object", "properties": {"ids": {"type": "array", "items": {"type": "integer"}}, "from": cell.clone(), "to": cell.clone(), "kind": {"type": "string", "enum": ["creature", "item", "chest", "portal"]}, "dry_run": {"type": "boolean"}}, "additionalProperties": false}),
        ),
        tool(
            "undo",
            "Undo the last step, whoever made it.",
            empty.clone(),
        ),
        tool("redo", "Redo the last step undone.", empty.clone()),
        tool(
            "history",
            "The steps to undo and redo, and the journal's last entries: who did what.",
            json!({"type": "object", "properties": {"count": {"type": "integer", "minimum": 1, "maximum": 500}}, "additionalProperties": false}),
        ),
        tool(
            "validate",
            "Check the unsaved areas as a save would.",
            empty.clone(),
        ),
        tool(
            "save",
            "Save the unsaved areas into the map, where the game reads them; the files replaced are backed up.",
            empty.clone(),
        ),
        tool(
            "revert",
            "Drop every unsaved change, whoever made it, and the history. Needs confirm.",
            json!({"type": "object", "properties": {"confirm": {"type": "boolean"}}, "additionalProperties": false}),
        ),
        tool(
            "backups",
            "The saves' backups, the newest first.",
            empty.clone(),
        ),
        tool(
            "restore",
            "Put a backup's saved areas back. Needs confirm, and no unsaved changes.",
            json!({"type": "object", "properties": {"backup": {"type": "string"}, "confirm": {"type": "boolean"}}, "required": ["backup"], "additionalProperties": false}),
        ),
        tool(
            "diff",
            "What the unsaved changes change, area by area: how many cells, of which kind, and where.",
            empty.clone(),
        ),
        tool(
            "render",
            "A diagram map of a region (at most 512 cells a side) seen from above: by tiles, ground, blocked, heights, light, changes, settlement or objects; as a PNG picture or as text, a character a cell.",
            region(
                json!({"mode": {"type": "string", "enum": ["tiles", "ground", "blocked", "heights", "light", "changes", "settlement", "objects"]}, "format": {"type": "string", "enum": ["png", "text"]}, "cell_pixels": {"type": "integer", "minimum": 1, "maximum": 16}}),
            ),
        ),
        tool(
            "view",
            "A true view of the world about a cell as the game draws it, a PNG, with a tint over the cells if one is asked for (heights: raised warm, sunk blue). Needs the editor open (editor_open).",
            json!({"type": "object", "properties": {"at": cell.clone(), "zoom": {"type": "number", "minimum": 0.5, "maximum": 3}, "width": {"type": "integer", "minimum": 64, "maximum": 2048}, "height": {"type": "integer", "minimum": 64, "maximum": 2048}, "tint": {"type": "string", "enum": ["blocked", "ground", "heights", "special", "settlement"]}}, "required": ["at"], "additionalProperties": false}),
        ),
        tool(
            "playtest",
            "Start the game on the map, unsaved changes included, with a hero at an area; hidden unless visible.",
            json!({"type": "object", "properties": {"area": area.clone(), "visible": {"type": "boolean"}}, "required": ["area"], "additionalProperties": false}),
        ),
        tool(
            "game_cell",
            "Ask the game started by playtest what a cell is there: its ground and whether a hero can walk it. The cell's area must be near the hero's.",
            json!({"type": "object", "properties": {"cell": cell}, "required": ["cell"], "additionalProperties": false}),
        ),
    ]
}

#[cfg(test)]
mod tests;
