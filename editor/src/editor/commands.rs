//! The editor's console commands, `ed …`, by which it is also driven from afar (`remote`).

use bevy::prelude::*;
use clap::{Subcommand, ValueEnum};
use opensacred_data::world::DIAMONDS;
use opensacred_mapedit::catalog::{Art, Kind, LIQUIDS};
use opensacred_mapedit::coords::{self, GlobalCell};
use opensacred_mapedit::inspect;
use opensacred_mapedit::objects::{Group, Slot};
use opensacred_mapedit::paint::Way;
use opensacred_mapedit::relief;

use super::areas::{self, Property};
use super::camera::{Look, ZOOM};
use super::edits::{self, Edits};
use super::land;
use super::life::{self as lives, Kind as LifeKind, Lives};
use super::objects::{self, Chosen, Kinds, Search};
use super::overlays::{Overlays, Tint};
use super::pick::{Hover, Picked, Selection};
use super::playtest;
use super::stamps::{self, Clipboard};
use super::tiles::Tiles;
use super::tools::{self, LandMode, Layer, MOST_SIZE, ShadeMode, Tool, Tools, WaterMode};
use super::ui::{Names, describe};
use super::view::View;
use super::worldmap::Overview;
use crate::game::Data;
use crate::terrain;

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    On,
    Off,
}

impl Toggle {
    fn on(self) -> bool {
        self == Self::On
    }
}

/// How a cell may be walked, by its name in a command.
#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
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

/// A group of the objects' types, by its name in a command.
#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupName {
    Tree,
    Plant,
    Rock,
    Wall,
    Detail,
    Building,
    Other,
}

impl GroupName {
    fn group(self) -> Group {
        match self {
            Self::Tree => Group::Tree,
            Self::Plant => Group::Plant,
            Self::Rock => Group::Rock,
            Self::Wall => Group::Wall,
            Self::Detail => Group::Detail,
            Self::Building => Group::Building,
            Self::Other => Group::Other,
        }
    }
}

/// `pixels` to the heights' nearest step, from one step to `most`.
fn round_step(pixels: u8, most: i32) -> i32 {
    let step = relief::STEP;
    ((i32::from(pixels) + step / 2) / step * step).clamp(step, most)
}

/// `x,y` of a place of the world's grid.
fn parse_area(text: &str) -> Result<(u32, u32), String> {
    let (x, y) = text.split_once(',').ok_or("expected X,Y")?;
    let number = |s: &str| s.trim().parse::<u32>().map_err(|e| format!("{s}: {e}"));
    Ok((number(x)?, number(y)?))
}

/// A part of what a paste lays, by its name in a command.
#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartName {
    Ground,
    Heights,
    Light,
    Ways,
    Objects,
}

/// How a creature of the map's life takes sides, by its name in a command.
#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// As its type is made.
    Default,
    Hostile,
    Peaceful,
}

/// `x,y` of a cell of the world.
fn parse_cell(text: &str) -> Result<GlobalCell, String> {
    let (x, y) = text.split_once(',').ok_or("expected X,Y")?;
    let number = |s: &str| s.trim().parse::<i64>().map_err(|e| format!("{s}: {e}"));
    Ok(GlobalCell::new(number(x)?, number(y)?))
}

#[derive(Subcommand, Debug, Clone, PartialEq)]
pub enum EdCommand {
    /// Look at the middle of sector X,Y
    Goto {
        #[arg(value_parser = crate::command::parse_position)]
        at: (u32, u32),
    },
    /// The view's zoom, 0.5 to 3: 2 shows twice the world
    Zoom { zoom: f32 },
    /// Where the editor looks, what it draws, its overlays and what the pointer and a click chose
    Info,
    /// What cell X,Y of the world is, loaded or not
    Cell {
        #[arg(value_parser = parse_cell)]
        at: GlobalCell,
    },
    /// Choose cell X,Y, as a click on it does, and look at it
    Select {
        #[arg(value_parser = parse_cell)]
        at: GlobalCell,
    },
    /// Tint the cells by what blocks them, their heights, their ground or their special codes
    Overlay { tint: Tint },
    /// Show or hide the cells' grid and the sectors' borders
    Grid { on: Toggle },
    /// Show the buildings' roofs, or take them off
    Roofs { on: Toggle },
    /// Show or hide the world overview
    Map { on: Toggle },
    /// Play the map from the sector in the view's middle, with the changes not saved
    Playtest,
    /// Choose the tool a click on the world uses
    Tool { tool: Tool },
    /// Choose what the tools paint
    Layer { layer: Layer },
    /// The brush's side in cells, 1 to 15
    Size { size: u8 },
    /// Choose tile set SHEET, laid by its pattern, or its one tile DIAMOND (0 to 17)
    Art { sheet: u32, diamond: Option<u32> },
    /// The blends' mask, a tile of a sheet of masks; none for a decal
    Mask { mask: Option<u32> },
    /// Whether the blocked brush opens cells, blocks them to walkers, or to all
    Way { way: WayName },
    /// The ground type the ground-type brush paints (0 to 15, water excepted)
    Nature { nature: u8 },
    /// Whether the settlement brush marks or clears
    Settlement { on: Toggle },
    /// What the heights' tools do
    Land { mode: LandMode },
    /// How far the heights' tools raise or lower, in pixels (5 to 125)
    Amount { pixels: u8 },
    /// The land tools' soft edge, in corners beyond the brush (0 to 8)
    Soft { corners: u8 },
    /// Whether the land tools leave the buildings' cells and doors alone
    Buildings { keep: Toggle },
    /// What the light's tools do, and the level `set` sets (15 to 255)
    Shade { mode: ShadeMode, level: Option<u8> },
    /// What the water's tools do: lay the sector's liquid SLOT (1 or 2), or take it off leaving
    /// ground type NATURE
    Water {
        mode: WaterMode,
        #[arg(long)]
        slot: Option<u8>,
        #[arg(long)]
        nature: Option<u8>,
    },
    /// How deep the water's bed is dug, in pixels (5 to 125)
    Depth { pixels: u8 },
    /// Whether the water laid may be walked, a ford
    Ford { on: Toggle },
    /// Set liquid SLOT (1 or 2) of the sector in the view's middle to material MATERIAL (0 to 13)
    Material { slot: u8, material: u8 },
    /// Search the objects' types for the palette, by WORDS and GROUP; lists the first found
    Objects {
        words: Vec<String>,
        #[arg(long)]
        group: Option<GroupName>,
    },
    /// Choose object type TYPE (its VARIANT for a ground detail) for the tools to place; --add mixes it in
    Object {
        kind: u32,
        variant: Option<u16>,
        #[arg(long)]
        add: bool,
    },
    /// The share of the free cells a scatter places objects on, in hundredths (1 to 100)
    Density { percent: u8 },
    /// Whether the objects placed block the cells their types block, and those taken away free them
    Block { on: Toggle },
    /// Whether the objects' tools take objects away instead of placing them
    Remove { on: Toggle },
    /// Choose the object in slot SLOT (0) of cell X,Y; --add adds it to those chosen
    Choose {
        #[arg(value_parser = parse_cell)]
        at: GlobalCell,
        slot: Option<usize>,
        #[arg(long)]
        add: bool,
    },
    /// Choose the objects of the cells from X,Y to TO; --add adds them to those chosen
    ChooseBox {
        #[arg(value_parser = parse_cell)]
        at: GlobalCell,
        #[arg(value_parser = parse_cell)]
        to: GlobalCell,
        #[arg(long)]
        add: bool,
    },
    /// The objects chosen
    Chosen,
    /// Take the objects chosen away, as one step
    TakeAway,
    /// Move the objects chosen by DX,DY cells, as one step
    Shift {
        #[arg(value_parser = parse_cell, allow_hyphen_values = true)]
        by: GlobalCell,
    },
    /// Copy the objects chosen by DX,DY cells, as one step; the copies are chosen after
    Copy {
        #[arg(value_parser = parse_cell, allow_hyphen_values = true)]
        by: GlobalCell,
    },
    /// Choose area X,Y of the grid, or the empty place there, and tell its properties
    Area {
        #[arg(value_parser = parse_area)]
        at: (u32, u32),
    },
    /// Make an area on the empty place chosen, like the area beside it or like area X,Y
    AreaNew {
        #[arg(long, value_parser = parse_area)]
        like: Option<(u32, u32)>,
    },
    /// Set the chosen area's properties: a music by number or name, a region, the weather of
    /// another area, an ambience, whether it is a dungeon
    AreaSet {
        #[arg(long)]
        music: Option<String>,
        #[arg(long)]
        region: Option<u8>,
        #[arg(long, value_parser = parse_area)]
        weather_from: Option<(u32, u32)>,
        #[arg(long)]
        ambience: Option<u8>,
        #[arg(long)]
        dungeon: Option<Toggle>,
    },
    /// Step the chosen area's property to the next value the world's areas take (--back the one
    /// before)
    AreaStep {
        property: Property,
        #[arg(long)]
        back: bool,
    },
    /// Take the chosen area away, which the map made, as one step
    AreaDelete,
    /// Copy the cells from X,Y to TO, their objects and the buildings wholly in them
    RegionCopy {
        #[arg(value_parser = parse_cell)]
        at: GlobalCell,
        #[arg(value_parser = parse_cell)]
        to: GlobalCell,
    },
    /// Paste what is copied with its top corner on cell X,Y, as one step
    Paste {
        #[arg(value_parser = parse_cell)]
        at: GlobalCell,
    },
    /// What a paste lays: the parts named, the others left
    Parts {
        #[arg(value_delimiter = ',')]
        parts: Vec<PartName>,
    },
    /// Keep what is copied as the map's stamp NAME (--replace one of that name)
    StampSave {
        name: String,
        #[arg(long)]
        replace: bool,
    },
    /// The map's stamps
    Stamps,
    /// Take the map's stamp NAME to paste
    Stamp { name: String },
    /// Take the map's stamp NAME away
    StampDelete { name: String },
    /// What the life's tools place: creature, item, chest or portal, and of which type
    Life {
        kind: LifeKind,
        kind_type: Option<u32>,
    },
    /// The life's types of the kind chosen that WORDS find, with their numbers, the palette's
    /// search set to them
    LifeFind { words: Vec<String> },
    /// How the life's tools place: a creature's group, level (0 its area's), boss and side; a
    /// chest's value and random items; whether a portal leads back
    LifeSet {
        #[arg(long)]
        count: Option<u8>,
        #[arg(long)]
        level: Option<u32>,
        #[arg(long)]
        boss: Option<Toggle>,
        #[arg(long)]
        side: Option<Side>,
        #[arg(long)]
        value: Option<i32>,
        #[arg(long)]
        randoms: Option<u32>,
        #[arg(long)]
        back: Option<Toggle>,
    },
    /// The things of the map's life
    LifeList,
    /// Take the thing of the map's life of id ID away, as one step
    LifeDelete { id: u32 },
    /// Do what the tool does at cell X,Y, as one step (a rectangle to cell TO)
    Paint {
        #[arg(value_parser = parse_cell)]
        at: GlobalCell,
        #[arg(value_parser = parse_cell)]
        to: Option<GlobalCell>,
    },
    /// Undo the last step
    Undo,
    /// Redo the last step undone
    Redo,
    /// Save the sectors changed into the project
    Save,
    /// Drop every change not saved
    Revert,
    /// The tile sets and masks the world uses, the most used first
    Tiles,
    /// Close the editor as the window's button does: at once with nothing to save, else asking
    Close,
}

/// The lines of what the cell `at` is, from the sector shown or read from the files.
fn cell_lines(world: &World, at: GlobalCell) -> Result<Vec<String>, String> {
    let sector = at.sector().ok_or("the cell is off the world")?;
    let data = match world.resource::<View>().sector(sector) {
        Some(shown) => shown.cells.get(at.index()).cloned(),
        None => {
            let shared = &world.resource::<Data>().0;
            terrain::read_sector(&shared.assets, &shared.world, sector)
                .map_err(|e| format!("{e:#}"))?
                .and_then(|read| read.cells.get(at.index()).cloned())
        }
    }
    .ok_or_else(|| format!("no sector {},{}", sector.0, sector.1))?;
    let mut lines = vec![format!(
        "cell {},{} of sector {},{}",
        at.x, at.y, sector.0, sector.1
    )];
    lines.extend(inspect::describe_cell(&data));
    Ok(lines)
}

/// Runs `command`, answering its lines.
pub fn execute(world: &mut World, command: EdCommand) -> Result<Vec<String>, String> {
    if !super::open(world) {
        return Err("the map editor is not open (--editor)".into());
    }
    match command {
        EdCommand::Goto { at } => {
            let zoom = world.resource::<Look>().zoom;
            let mut look = Look::sector(at);
            look.zoom = zoom;
            *world.resource_mut::<Look>() = look;
            world.resource_mut::<View>().moved();
            Ok(vec![format!("looking at sector {},{}", at.0, at.1)])
        }
        EdCommand::Zoom { zoom } => {
            world.resource_mut::<Look>().zoom = zoom.clamp(*ZOOM.start(), *ZOOM.end());
            world.resource_mut::<View>().moved();
            Ok(Vec::new())
        }
        EdCommand::Info => {
            let look = *world.resource::<Look>();
            let settled = if super::view::ready(world) {
                "ready"
            } else {
                "drawing"
            };
            let view = world.resource::<View>();
            let overlays = *world.resource::<Overlays>();
            let sector = coords::sector_at_screen((look.at.x, look.at.y))
                .map_or_else(|| "none".to_owned(), |(x, y)| format!("{x},{y}"));
            let mut lines = vec![
                format!(
                    "editor: sector {sector}, zoom {:.2}, {} sectors drawn, {} loading, {} failed, {settled}",
                    look.zoom,
                    view.shown(),
                    view.coming(),
                    view.failed()
                ),
                format!(
                    "overlays: tint {}, grid {}, roofs {}, overview {}",
                    overlays.tint.name(),
                    if overlays.grid { "on" } else { "off" },
                    if overlays.roofs { "on" } else { "off" },
                    if world.resource::<Overview>().shown {
                        "shown"
                    } else {
                        "hidden"
                    }
                ),
            ];
            let tools = world.resource::<Tools>();
            let edits = world.resource::<Edits>();
            let (undo, redo) = edits.doc.depth();
            lines.push(format!(
                "tools: {:?}, painting {:?}, size {}, art {}, mask {}; {} sectors not saved, {undo} to undo, {redo} to redo",
                tools.tool,
                tools.layer,
                tools.size,
                tools.art.map_or_else(|| "none".to_owned(), |a| match a.single() {
                    Some(tile) => format!("tile {tile}"),
                    None => format!("set {}", a.sheet),
                }),
                tools.mask.map_or_else(|| "none".to_owned(), |m| m.to_string()),
                edits.doc.dirty().len(),
            ));
            lines.push(format!(
                "land: {:?} by {} pixels, soft {}, buildings {}; light {:?} to {}; water {:?} liquid {}, bed {} pixels, {}",
                tools.land,
                tools.amount,
                tools.soft,
                if tools.keep_buildings { "kept" } else { "changed" },
                tools.shade,
                tools.level,
                tools.water,
                tools.slot + 1,
                tools.depth,
                if tools.ford { "a ford" } else { "blocked" },
            ));
            let kinds = world.resource::<Kinds>();
            lines.push(format!(
                "objects: {}; places {:?}, scatter {}%, {}, {}; {} chosen",
                match (&kinds.catalog, &kinds.failed) {
                    (Some(catalog), _) => format!("{} types", catalog.types.len()),
                    (None, Some(_)) => "types failed".to_owned(),
                    (None, None) => "reading the types".to_owned(),
                },
                tools.kinds,
                tools.density,
                if tools.block {
                    "blocking"
                } else {
                    "not blocking"
                },
                if tools.remove {
                    "taking away"
                } else {
                    "placing"
                },
                world.resource::<Chosen>().0.len(),
            ));
            if edits.closing {
                lines.push("asking whether to save before closing".to_owned());
            }
            let names = world.resource::<Names>();
            for (what, picked) in [
                ("under the pointer", &world.resource::<Hover>().0),
                ("chosen", &world.resource::<Selection>().0),
            ] {
                let told = describe(picked, view, names);
                if told.is_empty() {
                    lines.push(format!("{what}: nothing"));
                } else {
                    lines.push(format!("{what}:"));
                    lines.extend(told.into_iter().map(|line| format!("  {line}")));
                }
            }
            Ok(lines)
        }
        EdCommand::Cell { at } => cell_lines(world, at),
        EdCommand::Select { at } => {
            let lines = cell_lines(world, at)?;
            #[expect(clippy::cast_precision_loss, reason = "a cell of the world")]
            let (x, y) = coords::to_screen((at.x as f64 + 0.5, at.y as f64 + 0.5));
            world.resource_mut::<Look>().at = bevy::math::DVec2::new(x, y);
            world.resource_mut::<View>().moved();
            world.resource_mut::<Selection>().0 = Picked {
                cell: Some(at),
                object: None,
                ground: Some(at),
            };
            Ok(lines)
        }
        EdCommand::Overlay { tint } => {
            world.resource_mut::<Overlays>().tint = tint;
            Ok(Vec::new())
        }
        EdCommand::Grid { on } => {
            world.resource_mut::<Overlays>().grid = on.on();
            Ok(Vec::new())
        }
        EdCommand::Roofs { on } => {
            world.resource_mut::<Overlays>().roofs = on.on();
            Ok(Vec::new())
        }
        EdCommand::Map { on } => {
            world.resource_mut::<Overview>().shown = on.on();
            Ok(Vec::new())
        }
        EdCommand::Playtest => playtest::here(world).map(|line| vec![line]),
        EdCommand::Tool { tool } => {
            world.resource_mut::<Tools>().tool = tool;
            Ok(Vec::new())
        }
        EdCommand::Layer { layer } => {
            world.resource_scope(|world, mut tools: Mut<Tools>| {
                tools.set_layer(layer, &mut world.resource_mut::<Overlays>());
            });
            Ok(Vec::new())
        }
        EdCommand::Size { size } => {
            world.resource_mut::<Tools>().size = size.clamp(1, MOST_SIZE);
            Ok(Vec::new())
        }
        EdCommand::Art { sheet, diamond } => {
            let catalog = world
                .resource::<Tiles>()
                .catalog
                .clone()
                .ok_or("the tile sets are not read yet")?;
            let art = match diamond {
                Some(diamond) if diamond < DIAMONDS => Art::exact(sheet * DIAMONDS + diamond),
                Some(diamond) => return Err(format!("no diamond {diamond}: 0 to 17")),
                None => Art::of(
                    catalog
                        .sheet(sheet)
                        .ok_or_else(|| format!("the world uses no tile set {sheet}"))?,
                ),
            };
            let mut tools = world.resource_mut::<Tools>();
            tools.art = Some(art);
            tools.look = None;
            Ok(Vec::new())
        }
        EdCommand::Mask { mask } => {
            let mut tools = world.resource_mut::<Tools>();
            tools.mask = mask;
            tools.erase = false;
            Ok(Vec::new())
        }
        EdCommand::Way { way } => {
            world.resource_mut::<Tools>().way = way.way();
            Ok(Vec::new())
        }
        EdCommand::Nature { nature } => {
            if nature > 15 || opensacred_mapedit::catalog::LIQUIDS.contains(&nature) {
                return Err("a ground type 0 to 15, water excepted".into());
            }
            world.resource_mut::<Tools>().nature = nature;
            Ok(Vec::new())
        }
        EdCommand::Settlement { on } => {
            world.resource_mut::<Tools>().settlement = on.on();
            Ok(Vec::new())
        }
        EdCommand::Land { mode } => {
            world.resource_mut::<Tools>().land = mode;
            Ok(Vec::new())
        }
        EdCommand::Amount { pixels } => {
            let pixels = u8::try_from(round_step(pixels, relief::HIGHEST)).unwrap_or(5);
            world.resource_mut::<Tools>().amount = pixels;
            Ok(vec![format!("by {pixels} pixels")])
        }
        EdCommand::Soft { corners } => {
            world.resource_mut::<Tools>().soft = corners.min(relief::MOST_SOFT);
            Ok(Vec::new())
        }
        EdCommand::Buildings { keep } => {
            world.resource_mut::<Tools>().keep_buildings = keep.on();
            Ok(Vec::new())
        }
        EdCommand::Shade { mode, level } => {
            let mut tools = world.resource_mut::<Tools>();
            tools.shade = mode;
            if let Some(level) = level {
                tools.level = level;
            }
            Ok(Vec::new())
        }
        EdCommand::Water { mode, slot, nature } => {
            let mut tools = world.resource_mut::<Tools>();
            tools.water = mode;
            match slot {
                Some(slot @ 1..=2) => tools.slot = usize::from(slot - 1),
                Some(_) => return Err("a sector's liquid 1 or 2".into()),
                None => {}
            }
            match nature {
                Some(nature) if nature < 16 && !LIQUIDS.contains(&nature) => {
                    tools.dry_nature = nature;
                }
                Some(_) => return Err("a ground type 0 to 15, water excepted".into()),
                None => {}
            }
            Ok(Vec::new())
        }
        EdCommand::Depth { pixels } => {
            let pixels = u8::try_from(round_step(pixels, -relief::LOWEST)).unwrap_or(10);
            world.resource_mut::<Tools>().depth = pixels;
            Ok(vec![format!("a bed {pixels} pixels deep")])
        }
        EdCommand::Ford { on } => {
            world.resource_mut::<Tools>().ford = on.on();
            Ok(Vec::new())
        }
        EdCommand::Material { slot, material } => {
            let at = land::here(world).ok_or("the view's middle is off the world")?;
            if !(1..=2).contains(&slot) {
                return Err("a sector's liquid 1 or 2".into());
            }
            Ok(vec![land::set_material(
                world,
                at,
                usize::from(slot - 1),
                material,
            )])
        }
        EdCommand::Objects { words, group } => {
            let catalog = objects::catalog(world)?;
            let text = words.join(" ");
            world.resource_mut::<Search>().text.clone_from(&text);
            {
                let mut tools = world.resource_mut::<Tools>();
                tools.group = group.map(GroupName::group);
                tools.kind_page = 0;
            }
            let found = objects::listed(&catalog, &text, group.map(GroupName::group));
            let mut lines = vec![format!("{} types", found.len())];
            lines.extend(found.iter().take(12).map(|t| {
                format!(
                    "  {} {}: {} ({}, {} uses)",
                    t.kind,
                    t.variant,
                    t.label(),
                    t.group.name(),
                    t.uses
                )
            }));
            Ok(lines)
        }
        EdCommand::Object { kind, variant, add } => {
            let catalog = objects::catalog(world)?;
            let ty = catalog
                .get(kind, variant.unwrap_or(0))
                .ok_or_else(|| format!("no type {kind} the tools place: ed objects lists them"))?;
            let key = (ty.kind, ty.variant);
            let label = ty.label();
            let mut tools = world.resource_mut::<Tools>();
            if add {
                if !tools.kinds.contains(&key) {
                    tools.kinds.push(key);
                }
            } else {
                tools.kinds = vec![key];
            }
            tools.remove = false;
            Ok(vec![format!("places {label}")])
        }
        EdCommand::Density { percent } => {
            world.resource_mut::<Tools>().density = percent.clamp(1, 100);
            Ok(Vec::new())
        }
        EdCommand::Block { on } => {
            world.resource_mut::<Tools>().block = on.on();
            Ok(Vec::new())
        }
        EdCommand::Remove { on } => {
            world.resource_mut::<Tools>().remove = on.on();
            Ok(Vec::new())
        }
        EdCommand::Choose { at, slot, add } => {
            let slot = Slot {
                cell: at,
                slot: slot.unwrap_or(0),
            };
            let object = objects::object_at(world.resource::<View>(), slot)
                .cloned()
                .ok_or("no object there among the sectors shown")?;
            if opensacred_mapedit::objects::locked(&object) {
                return Err("a building's own object, which the tools leave alone".into());
            }
            objects::choose(world, slot, add);
            Ok(vec![format!(
                "{} objects chosen",
                world.resource::<Chosen>().0.len()
            )])
        }
        EdCommand::ChooseBox { at, to, add } => {
            let count = objects::choose_box(world, at, to, add);
            Ok(vec![format!("{count} objects chosen")])
        }
        EdCommand::Chosen => {
            let chosen = world.resource::<Chosen>().0.clone();
            let view = world.resource::<View>();
            let names = world.resource::<Names>();
            let mut lines = vec![format!("{} objects chosen", chosen.len())];
            lines.extend(chosen.iter().take(20).map(|slot| {
                let what = objects::object_at(view, *slot).map_or_else(
                    || "gone".to_owned(),
                    |o| format!("{} ({})", names.of(o.kind).unwrap_or("?"), o.kind),
                );
                format!(
                    "  {},{} slot {}: {what}",
                    slot.cell.x, slot.cell.y, slot.slot
                )
            }));
            Ok(lines)
        }
        EdCommand::TakeAway => objects::take_away(world).map(|line| vec![line]),
        EdCommand::Shift { by } => {
            objects::carry(world, (by.x, by.y), false).map(|line| vec![line])
        }
        EdCommand::Copy { by } => objects::carry(world, (by.x, by.y), true).map(|line| vec![line]),
        EdCommand::Area { at } => {
            if at.0 >= coords::GRID || at.1 >= coords::GRID {
                return Err("the place is off the world's grid".into());
            }
            Ok(vec![areas::choose(world, at)])
        }
        EdCommand::AreaNew { like } => areas::create(world, like).map(|line| vec![line]),
        EdCommand::AreaSet {
            music,
            region,
            weather_from,
            ambience,
            dungeon,
        } => {
            let mut fields = serde_json::Map::new();
            if let Some(music) = music {
                let value = music
                    .parse::<u32>()
                    .map_or_else(|_| serde_json::json!(music), |id| serde_json::json!(id));
                fields.insert("music".into(), value);
            }
            if let Some(region) = region {
                fields.insert("region".into(), region.into());
            }
            if let Some((x, y)) = weather_from {
                fields.insert("weather_from".into(), serde_json::json!([x, y]));
            }
            if let Some(ambience) = ambience {
                fields.insert("ambience".into(), ambience.into());
            }
            if let Some(dungeon) = dungeon {
                fields.insert("dungeon".into(), dungeon.on().into());
            }
            areas::set(world, serde_json::Value::Object(fields)).map(|line| vec![line])
        }
        EdCommand::AreaStep { property, back } => {
            areas::step(world, property, !back).map(|line| vec![line])
        }
        EdCommand::AreaDelete => areas::delete(world).map(|line| vec![line]),
        EdCommand::RegionCopy { at, to } => stamps::copy(world, at, to).map(|line| vec![line]),
        EdCommand::Paste { at } => stamps::paste(world, at).map(|line| vec![line]),
        EdCommand::Parts { parts } => {
            let has = |part| parts.contains(&part);
            world.resource_mut::<Clipboard>().parts = opensacred_mapedit::pieces::Parts {
                ground: has(PartName::Ground),
                heights: has(PartName::Heights),
                light: has(PartName::Light),
                ways: has(PartName::Ways),
                objects: has(PartName::Objects),
            };
            Ok(Vec::new())
        }
        EdCommand::StampSave { name, replace } => {
            stamps::save(world, &name, replace).map(|line| vec![line])
        }
        EdCommand::Stamps => {
            let listed = stamps::list(world)?;
            let mut lines = vec![format!("{} stamps", listed.len())];
            lines.extend(listed.iter().map(|s| {
                format!(
                    "  {}: {} x {} cells, {} objects, {} buildings",
                    s.name, s.size[0], s.size[1], s.objects, s.buildings
                )
            }));
            Ok(lines)
        }
        EdCommand::Stamp { name } => stamps::take(world, &name).map(|line| vec![line]),
        EdCommand::StampDelete { name } => stamps::delete(world, &name).map(|line| vec![line]),
        EdCommand::Life { kind, kind_type } => {
            let catalog = lives::catalog(world).ok();
            let mut state = world.resource_mut::<Lives>();
            state.kind = kind;
            state.page = 0;
            state.from = None;
            if let Some(kind_type) = kind_type {
                let known = catalog.as_deref().is_none_or(|c| match kind {
                    LifeKind::Creature => c.creature(kind_type).is_some(),
                    LifeKind::Item => c.item(kind_type).is_some(),
                    LifeKind::Chest => c.chest(kind_type).is_some(),
                    LifeKind::Portal => true,
                });
                if !known {
                    return Err(format!("no {kind:?} type {kind_type} that the game places"));
                }
                match kind {
                    LifeKind::Creature => state.creature = Some(kind_type),
                    LifeKind::Item => state.item = Some(kind_type),
                    LifeKind::Chest => state.chest = Some(kind_type),
                    LifeKind::Portal => {}
                }
            }
            Ok(Vec::new())
        }
        EdCommand::LifeFind { words } => {
            let catalog = lives::catalog(world)?;
            let search = words.join(" ");
            let kind = {
                let mut state = world.resource_mut::<Lives>();
                state.search.clone_from(&search);
                state.page = 0;
                state.kind
            };
            let found = lives::listed(&catalog, kind, &search);
            let mut lines = vec![format!("{} types", found.len())];
            lines.extend(found.iter().take(15).map(|(kind, name, foe)| {
                let foe = if *foe == Some(true) { ", a foe" } else { "" };
                format!("  {kind}: {name}{foe}")
            }));
            Ok(lines)
        }
        EdCommand::LifeSet {
            count,
            level,
            boss,
            side,
            value,
            randoms,
            back,
        } => {
            let mut state = world.resource_mut::<Lives>();
            if let Some(count) = count {
                state.count = count.clamp(1, 30);
            }
            if let Some(level) = level {
                state.level = (level > 0).then_some(level);
            }
            if let Some(boss) = boss {
                state.boss = boss.on();
            }
            if let Some(side) = side {
                state.hostile = match side {
                    Side::Default => None,
                    Side::Hostile => Some(true),
                    Side::Peaceful => Some(false),
                };
            }
            if let Some(value) = value {
                state.value = value.max(0);
            }
            if let Some(randoms) = randoms {
                state.randoms = randoms.min(20);
            }
            if let Some(back) = back {
                state.both_ways = back.on();
            }
            Ok(Vec::new())
        }
        EdCommand::LifeList => {
            let catalog = lives::catalog(world).ok();
            let life = world.resource::<Edits>().doc.life();
            let mut lines = vec![format!("{} things", life.placed.len())];
            lines.extend(
                life.placed
                    .iter()
                    .map(|p| format!("  {}", lives::describe(p.id, &p.thing, catalog.as_deref()))),
            );
            Ok(lines)
        }
        EdCommand::LifeDelete { id } => {
            world.resource_mut::<Lives>().chosen = Some(id);
            lives::delete(world).map(|line| vec![line])
        }
        EdCommand::Paint { at, to } => tools::click(world, at, to).map(|line| vec![line]),
        EdCommand::Undo => Ok(vec![edits::undo(world, false)]),
        EdCommand::Redo => Ok(vec![edits::undo(world, true)]),
        EdCommand::Save => edits::save(world).map(|line| vec![line]),
        EdCommand::Revert => Ok(vec![edits::revert(world)]),
        EdCommand::Close => Ok(vec![edits::close_asked(world)]),
        EdCommand::Tiles => {
            let catalog = world
                .resource::<Tiles>()
                .catalog
                .clone()
                .ok_or("the tile sets are not read yet")?;
            let mut lines = vec![format!(
                "{} tile sets, {} masks",
                catalog.sheets.len(),
                catalog.masks.len()
            )];
            for nature in catalog.natures() {
                let sets = catalog.grounds(Some(nature));
                let first: Vec<String> = sets.iter().take(6).map(|s| s.sheet.to_string()).collect();
                lines.push(format!(
                    "  {}: {} sets, the most used {}",
                    inspect::NATURES[usize::from(nature)],
                    sets.len(),
                    first.join(", ")
                ));
            }
            for (kind, name) in [(Kind::Blend, "blend art"), (Kind::Decal, "decals")] {
                let sets = catalog.overlays(kind);
                let first: Vec<String> = sets.iter().take(6).map(|s| s.sheet.to_string()).collect();
                lines.push(format!(
                    "  {name}: {} sets, the most used {}",
                    sets.len(),
                    first.join(", ")
                ));
            }
            let masks: Vec<String> = catalog
                .masks
                .iter()
                .take(8)
                .map(|m| m.mask.to_string())
                .collect();
            lines.push(format!("  masks, the most used: {}", masks.join(", ")));
            Ok(lines)
        }
    }
}
