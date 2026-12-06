//! The editor's left panel: the tools, the brush's size, what the tools paint and its choices —
//! the tile sets' palette with their pictures, a page at a time and by nature, a set's single
//! tiles, the blends' masks, the ways a cell may be blocked, the natures and a settlement's
//! ground; how the land tools shape the heights, the light and the liquids, and the liquid
//! materials of the sector in the view's middle; the objects' types with their pictures, by a
//! search typed and by group, what a scatter places and the objects chosen; the area chosen and
//! its properties, or the empty place of the grid to make one on; what is copied, what a paste
//! lays of it, and the map's stamps; the life's kinds, its types by a search, how a creature or
//! a chest is placed, and the thing chosen; and what the tools still lack. It is built again
//! whenever what it shows changes.

use bevy::picking::events::{PointerClick, PointerOut, PointerOver};
use bevy::prelude::*;
use opensacred_data::world::DIAMONDS;
use opensacred_mapedit::catalog::{Art, Catalog, Kind, LIQUIDS, SheetUse};
use opensacred_mapedit::coords::GlobalCell;
use opensacred_mapedit::inspect::NATURES;
use opensacred_mapedit::objects::{Group, ObjectCatalog};
use opensacred_mapedit::paint::Way;
use opensacred_mapedit::pieces::Parts;
use opensacred_mapedit::relief::{self, MATERIALS};
use serde_json::json;

use super::areas::{self, About, Areas, Property};
use super::edits::Edits;
use super::land;
use super::life::{self as lives, COUNTS, Kind as LifeKind, Lives, Types, VALUES};
use super::objects::{self, Chosen, Kinds, Search};
use super::overlays::Overlays;
use super::pick::Panel;
use super::playtest::Told;
use super::stamps::{self, Clipboard};
use super::thumbs::{self, Thumb, Thumbs};
use super::tiles::Tiles;
use super::tools::{
    AMOUNTS, DENSITIES, Filter, LEVELS, LandMode, Layer, MOST_SIZE, ShadeMode, Tool, Tools,
    WaterMode,
};
use super::ui::{BAR, BUTTON, BUTTON_ON, FAINT, INK, text};
use crate::game::{AppState, Data};
use crate::sound;

/// The panel's width on the 768-pixel-high screen that the interface is scaled from.
pub const WIDTH: f32 = 300.0;
/// The tile sets a page, four a row, and their pictures' size.
const SETS: usize = 20;
const SET: Vec2 = Vec2::new(68.0, 34.0);
/// The masks a page, five a row, and their pictures' size.
const MASKS: usize = 50;
const MASK: Vec2 = Vec2::new(54.0, 27.0);
/// A single tile's picture, ten a row.
const DIAMOND: Vec2 = Vec2::new(24.0, 12.0);
/// The objects' types a page, four a row, and their pictures' side.
const KINDS: usize = 16;
const KIND: f32 = 64.0;
const CHOSEN: Color = Color::srgb(1.0, 0.85, 0.1);

/// The panel, and the node its content is built in.
#[derive(Component)]
struct Root;

/// What the panel shows, which builds it again when it changes.
#[derive(Clone, PartialEq, Debug)]
struct Shows {
    tool: Tool,
    layer: Layer,
    size: u8,
    art: Option<Art>,
    look: Option<GlobalCell>,
    keep_blends: bool,
    mask: Option<u32>,
    erase: bool,
    way: Way,
    nature: u8,
    settlement: bool,
    filter: Filter,
    page: usize,
    mask_page: usize,
    ready: bool,
    land: LandMode,
    amount: u8,
    soft: u8,
    keep_buildings: bool,
    shade: ShadeMode,
    level: u8,
    water: WaterMode,
    depth: u8,
    slot: usize,
    ford: bool,
    dry_nature: u8,
    /// The sector in the view's middle and its liquid materials, for the liquids' layer.
    here: Option<((u32, u32), [u8; 2])>,
    kinds: Vec<(u32, u16)>,
    density: u8,
    block: bool,
    remove: bool,
    group: Option<Group>,
    kind_page: usize,
    /// Whether the objects' types are read, the search and the objects chosen.
    objects_ready: bool,
    search: Search,
    chosen: usize,
    /// The area chosen, and what is copied and the stamps.
    area: Option<About>,
    stamps: StampsShow,
    /// The life's tools, whether its types are read, the thing chosen's line and how many things
    /// the map's life has.
    life: Option<(Lives, bool, Option<String>, usize)>,
}

/// What the stamps' layer shows: what is copied and where from, what a paste lays, the stamp's
/// name typed, the map's stamps and the one whose cross was clicked once.
#[derive(Clone, PartialEq, Debug, Default)]
struct StampsShow {
    held: Option<([u32; 2], usize, usize)>,
    from: String,
    parts: Parts,
    naming: bool,
    name: String,
    stamps: Vec<(String, [u32; 2])>,
    armed: Option<String>,
}

impl StampsShow {
    fn of(clipboard: &Clipboard) -> Self {
        Self {
            held: stamps::held(clipboard),
            from: clipboard.from.clone(),
            parts: clipboard.parts,
            naming: clipboard.naming,
            name: clipboard.name.clone(),
            stamps: clipboard
                .stamps
                .iter()
                .map(|s| (s.name.clone(), s.size))
                .collect(),
            armed: clipboard.armed.clone(),
        }
    }
}

impl Shows {
    fn of(
        tools: &Tools,
        ready: bool,
        here: Option<((u32, u32), [u8; 2])>,
        (objects_ready, search, chosen): (bool, &Search, usize),
        (area, stamps): (Option<About>, StampsShow),
        life: Option<(Lives, bool, Option<String>, usize)>,
    ) -> Self {
        Self {
            life: life.filter(|_| tools.layer == Layer::Life),
            area: area.filter(|_| tools.layer == Layer::Areas),
            stamps: if tools.layer == Layer::Stamps {
                stamps
            } else {
                StampsShow::default()
            },
            kinds: tools.kinds.clone(),
            density: tools.density,
            block: tools.block,
            remove: tools.remove,
            group: tools.group,
            kind_page: tools.kind_page,
            objects_ready,
            search: search.clone(),
            chosen,
            land: tools.land,
            amount: tools.amount,
            soft: tools.soft,
            keep_buildings: tools.keep_buildings,
            shade: tools.shade,
            level: tools.level,
            water: tools.water,
            depth: tools.depth,
            slot: tools.slot,
            ford: tools.ford,
            dry_nature: tools.dry_nature,
            here: here.filter(|_| tools.layer == Layer::Water),
            tool: tools.tool,
            layer: tools.layer,
            size: tools.size,
            art: tools.art,
            look: tools.look.as_ref().map(|(at, _)| *at),
            keep_blends: tools.keep_blends,
            mask: tools.mask,
            erase: tools.erase,
            way: tools.way,
            nature: tools.nature,
            settlement: tools.settlement,
            filter: tools.filter,
            page: tools.page,
            mask_page: tools.mask_page,
            ready,
        }
    }
}

/// A node that does `act` at a click, outlined under the pointer.
fn clickable<'a>(
    parent: &'a mut ChildSpawnerCommands,
    bundle: impl Bundle,
    act: impl Fn(&mut World) + Clone + Send + Sync + 'static,
) -> EntityCommands<'a> {
    let mut node = parent.spawn((
        bundle,
        Panel,
        Pickable::default(),
        Outline::new(Val::Px(1.0), Val::ZERO, Color::NONE),
    ));
    node.observe(|over: On<PointerOver>, mut lit: Query<&mut Outline>| {
        if let Ok(mut outline) = lit.get_mut(over.entity) {
            outline.color = INK;
        }
    })
    .observe(|out: On<PointerOut>, mut lit: Query<&mut Outline>| {
        if let Ok(mut outline) = lit.get_mut(out.entity) {
            outline.color = Color::NONE;
        }
    })
    .observe(move |_: On<PointerClick>, mut commands: Commands| {
        let act = act.clone();
        commands.queue(move |world: &mut World| act(world));
    });
    node
}

/// A button labelled `label`, lit while `on`.
fn button(
    parent: &mut ChildSpawnerCommands,
    label: impl Into<String>,
    on: bool,
    act: impl Fn(&mut World) + Clone + Send + Sync + 'static,
) {
    clickable(
        parent,
        (
            Node {
                padding: UiRect::axes(Val::Px(5.0), Val::Px(2.0)),
                ..default()
            },
            BackgroundColor(if on { BUTTON_ON } else { BUTTON }),
        ),
        act,
    )
    .with_child(text(label.into(), INK));
}

/// Changes the tools by `change`.
fn tools(
    change: impl Fn(&mut Tools) + Clone + Send + Sync + 'static,
) -> impl Fn(&mut World) + Clone + Send + Sync + 'static {
    move |world: &mut World| change(&mut world.resource_mut::<Tools>())
}

/// A row of nodes that wraps.
fn row() -> Node {
    Node {
        flex_wrap: FlexWrap::Wrap,
        column_gap: Val::Px(3.0),
        row_gap: Val::Px(3.0),
        ..default()
    }
}

/// A section's title.
fn title(parent: &mut ChildSpawnerCommands, words: &str) {
    parent.spawn(text(words, FAINT));
}

/// The tile sets that the palette's filter lists.
fn listed(catalog: &Catalog, filter: Filter) -> Vec<&SheetUse> {
    match filter {
        Filter::Ground => catalog.grounds(None),
        Filter::Nature(nature) => catalog.grounds(Some(nature)),
        Filter::Blend => catalog.overlays(Kind::Blend),
        Filter::Decal => catalog.overlays(Kind::Decal),
    }
}

/// The page's buttons: back, where it is, on.
fn pages(
    parent: &mut ChildSpawnerCommands,
    page: usize,
    count: usize,
    turn: impl Fn(&mut Tools, usize) + Clone + Send + Sync + 'static,
) {
    let last = count.saturating_sub(1);
    parent.spawn(row()).with_children(|line| {
        let back = turn.clone();
        button(
            line,
            "<",
            false,
            tools(move |t| back(t, page.saturating_sub(1))),
        );
        line.spawn(text(format!("page {} of {}", page + 1, count.max(1)), INK));
        let on = turn.clone();
        button(
            line,
            ">",
            false,
            tools(move |t| on(t, (page + 1).min(last))),
        );
    });
}

/// The tile sets' palette, a set's tiles and the tiles' options.
fn tiles_section(
    body: &mut ChildSpawnerCommands,
    shown: &Tools,
    catalog: &Catalog,
    pictures: &mut impl FnMut(Thumb) -> Handle<Image>,
) {
    if let Some((at, look)) = &shown.look {
        body.spawn(text(
            format!(
                "Laying the look of cell {},{}: its tile and {} blends",
                at.x,
                at.y,
                look.overlays.len()
            ),
            CHOSEN,
        ));
        button(
            body,
            "Stop laying the look",
            false,
            tools(|t| t.look = None),
        );
    }
    title(body, "Tile sets, the most used first");
    body.spawn(row()).with_children(|line| {
        let mut filter = |label: String, wanted: Filter| {
            let on = shown.filter == wanted;
            button(
                line,
                label,
                on,
                tools(move |t| {
                    t.filter = wanted;
                    t.page = 0;
                }),
            );
        };
        filter("All".into(), Filter::Ground);
        for nature in catalog.natures() {
            let name = NATURES.get(usize::from(nature)).copied().unwrap_or("?");
            filter(name.into(), Filter::Nature(nature));
        }
        filter("Blend art".into(), Filter::Blend);
        filter("Decals".into(), Filter::Decal);
    });
    let sets = listed(catalog, shown.filter);
    let count = sets.len().div_ceil(SETS);
    let page = shown.page.min(count.saturating_sub(1));
    body.spawn(row()).with_children(|grid| {
        for set in sets.iter().skip(page * SETS).take(SETS) {
            let art = Art::of(set);
            let chosen = shown.art.is_some_and(|a| a.sheet == set.sheet) && shown.look.is_none();
            clickable(
                grid,
                (
                    Node {
                        width: Val::Px(SET.x),
                        height: Val::Px(SET.y),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    ImageNode::new(pictures(Thumb::Block(art))),
                    BorderColor::all(if chosen { CHOSEN } else { Color::NONE }),
                ),
                tools(move |t| {
                    t.art = Some(art);
                    t.look = None;
                    if matches!(t.tool, Tool::Select | Tool::Pick) {
                        t.tool = Tool::Brush;
                    }
                }),
            );
        }
    });
    pages(body, page, count, |t, page| t.page = page);
    if let Some(art) = shown.art.filter(|_| shown.look.is_none()) {
        let set = catalog.sheet(art.sheet);
        let what = match art.single() {
            Some(tile) if set.is_some_and(|s| s.pattern.iter().any(|&d| d != s.pattern[0])) => {
                format!("Set {}: its tile {} alone", art.sheet, tile % DIAMONDS)
            }
            _ => format!("Set {}: laid by its 4 x 4 pattern", art.sheet),
        };
        body.spawn(text(what, CHOSEN));
        if let Some(set) = set {
            let whole = Art::of(set);
            button(
                body,
                "Its pattern",
                art == whole,
                tools(move |t| t.art = Some(whole)),
            );
        }
        body.spawn(row()).with_children(|grid| {
            for diamond in 0..DIAMONDS {
                let tile = art.sheet * DIAMONDS + diamond;
                let chosen = art.single() == Some(tile);
                clickable(
                    grid,
                    (
                        Node {
                            width: Val::Px(DIAMOND.x),
                            height: Val::Px(DIAMOND.y),
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        ImageNode::new(pictures(Thumb::Diamond(tile))),
                        BorderColor::all(if chosen { CHOSEN } else { Color::NONE }),
                    ),
                    tools(move |t| t.art = Some(Art::exact(tile))),
                );
            }
        });
    }
    let keep = shown.keep_blends;
    button(
        body,
        if keep {
            "Keeps the cells' blends"
        } else {
            "Takes the cells' blends off"
        },
        keep,
        tools(move |t| t.keep_blends = !keep),
    );
}

/// The blends' masks and options.
fn blends_section(
    body: &mut ChildSpawnerCommands,
    shown: &Tools,
    catalog: &Catalog,
    pictures: &mut impl FnMut(Thumb) -> Handle<Image>,
) {
    let art = match shown.art {
        Some(art) => format!("Blends in set {} (chosen under Tiles)", art.sheet),
        None => "Choose the tile set to blend in under Tiles".to_owned(),
    };
    body.spawn(text(art, if shown.art.is_some() { CHOSEN } else { INK }));
    body.spawn(row()).with_children(|line| {
        let erase = shown.erase;
        button(
            line,
            "Erase blends",
            erase,
            tools(move |t| t.erase = !erase),
        );
        button(
            line,
            "No mask (a decal)",
            shown.mask.is_none() && !erase,
            tools(|t| {
                t.mask = None;
                t.erase = false;
            }),
        );
    });
    title(body, "Masks, the most used first");
    let count = catalog.masks.len().div_ceil(MASKS);
    let page = shown.mask_page.min(count.saturating_sub(1));
    body.spawn(row()).with_children(|grid| {
        for mask in catalog.masks.iter().skip(page * MASKS).take(MASKS) {
            let tile = mask.mask;
            let chosen = shown.mask == Some(tile) && !shown.erase;
            clickable(
                grid,
                (
                    Node {
                        width: Val::Px(MASK.x),
                        height: Val::Px(MASK.y),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    ImageNode::new(pictures(Thumb::Mask(tile))),
                    BorderColor::all(if chosen { CHOSEN } else { Color::NONE }),
                ),
                tools(move |t| {
                    t.mask = Some(tile);
                    t.erase = false;
                }),
            );
        }
    });
    pages(body, page, count, |t, page| t.mask_page = page);
}

/// The land tools' soft edge and whether they keep the buildings.
fn edge_rows(body: &mut ChildSpawnerCommands, shown: &Tools, buildings: bool) {
    body.spawn(row()).with_children(|line| {
        line.spawn(text("Soft edge", INK));
        for soft in [0, 1, 2, 4, 8] {
            let label = if soft == 0 {
                "none".to_owned()
            } else {
                soft.to_string()
            };
            button(
                line,
                label,
                shown.soft == soft,
                tools(move |t| t.soft = soft),
            );
        }
    });
    if buildings {
        let keep = shown.keep_buildings;
        button(
            body,
            if keep {
                "Leaves buildings and doors alone"
            } else {
                "Changes buildings' cells too"
            },
            keep,
            tools(move |t| t.keep_buildings = !keep),
        );
    }
}

/// A row of the amounts in pixels, `chosen` lit, `set` choosing one.
fn pixels_row(
    body: &mut ChildSpawnerCommands,
    title: &str,
    chosen: u8,
    set: impl Fn(&mut Tools, u8) + Clone + Send + Sync + 'static,
) {
    body.spawn(row()).with_children(|line| {
        line.spawn(text(title, INK));
        for amount in AMOUNTS {
            let set = set.clone();
            button(
                line,
                format!("{amount}"),
                chosen == amount,
                tools(move |t| set(t, amount)),
            );
        }
        line.spawn(text("pixels", INK));
    });
}

/// The heights' tools and their choices.
fn heights_section(body: &mut ChildSpawnerCommands, shown: &Tools) {
    body.spawn(row()).with_children(|line| {
        for (mode, label) in [
            (LandMode::Raise, "Raise"),
            (LandMode::Lower, "Lower"),
            (LandMode::Smooth, "Smooth"),
            (LandMode::Flatten, "Flatten"),
        ] {
            button(
                line,
                label,
                shown.land == mode,
                tools(move |t| t.land = mode),
            );
        }
    });
    match shown.land {
        LandMode::Raise | LandMode::Lower => {
            pixels_row(body, "By", shown.amount, |t, amount| t.amount = amount);
            body.spawn(text(
                "A stroke moves the land once, from where it was.",
                FAINT,
            ));
        }
        LandMode::Smooth => {
            body.spawn(text(
                "Each pass of the brush brings the land toward the corners about it.",
                FAINT,
            ));
        }
        LandMode::Flatten => {
            body.spawn(text(
                "Brings the land to the height of the cell where the stroke begins.",
                FAINT,
            ));
        }
    }
    edge_rows(body, shown, true);
    body.spawn(text(
        format!(
            "Heights stay within {} to {} pixels, in steps of {}. Where creatures stand follows \
             the ground; bridges stay. Trees, rocks and other scenery stay where they are.",
            relief::LOWEST,
            relief::HIGHEST,
            relief::STEP
        ),
        FAINT,
    ));
}

/// The light's tools and their choices.
fn light_section(body: &mut ChildSpawnerCommands, shown: &Tools) {
    body.spawn(row()).with_children(|line| {
        for (mode, label) in [
            (ShadeMode::Darken, "Darken"),
            (ShadeMode::Lighten, "Lighten"),
            (ShadeMode::Set, "Set a level"),
            (ShadeMode::Smooth, "Smooth"),
        ] {
            button(
                line,
                label,
                shown.shade == mode,
                tools(move |t| t.shade = mode),
            );
        }
    });
    if shown.shade == ShadeMode::Set {
        body.spawn(row()).with_children(|line| {
            for level in LEVELS {
                let grey = f32::from(level) / 255.0;
                clickable(
                    line,
                    (
                        Node {
                            width: Val::Px(36.0),
                            height: Val::Px(18.0),
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(grey, grey, grey)),
                        BorderColor::all(if shown.level == level {
                            CHOSEN
                        } else {
                            Color::NONE
                        }),
                    ),
                    tools(move |t| t.level = level),
                );
            }
        });
    }
    edge_rows(body, shown, false);
    body.spawn(text(
        format!(
            "255 is full light; a stroke darkens or lightens a step of {}. The night darkens \
             the ground further in the game.",
            relief::LIGHT_STEP
        ),
        FAINT,
    ));
}

/// The liquids' tools, their choices and the materials of the sector in the view's middle.
fn water_section(
    body: &mut ChildSpawnerCommands,
    shown: &Tools,
    here: Option<((u32, u32), [u8; 2])>,
) {
    body.spawn(row()).with_children(|line| {
        for (mode, label) in [(WaterMode::Add, "Add"), (WaterMode::Remove, "Remove")] {
            button(
                line,
                label,
                shown.water == mode,
                tools(move |t| t.water = mode),
            );
        }
    });
    match shown.water {
        WaterMode::Add => {
            pixels_row(body, "Bed", shown.depth, |t, depth| t.depth = depth);
            body.spawn(row()).with_children(|line| {
                for slot in 0..2 {
                    let name = here.map_or("", |(_, liquids)| relief::material_name(liquids[slot]));
                    button(
                        line,
                        format!("Liquid {} {name}", slot + 1),
                        shown.slot == slot,
                        tools(move |t| t.slot = slot),
                    );
                }
            });
            let ford = shown.ford;
            button(
                body,
                if ford {
                    "Walkable, a ford"
                } else {
                    "Blocked, arrows fly over"
                },
                ford,
                tools(move |t| t.ford = !ford),
            );
        }
        WaterMode::Remove => {
            title(body, "The ground left");
            body.spawn(row()).with_children(|line| {
                for (nature, name) in (0u8..).zip(NATURES) {
                    if LIQUIDS.contains(&nature) {
                        continue;
                    }
                    button(
                        line,
                        name,
                        shown.dry_nature == nature,
                        tools(move |t| t.dry_nature = nature),
                    );
                }
            });
        }
    }
    edge_rows(body, shown, true);
    if let Some((at, liquids)) = here {
        title(
            body,
            &format!("Sector {},{} in the view's middle", at.0, at.1),
        );
        for (slot, material) in liquids.into_iter().enumerate() {
            let count = u8::try_from(MATERIALS.len()).unwrap_or(14);
            body.spawn(row()).with_children(|line| {
                line.spawn(text(
                    format!("Liquid {}: {}", slot + 1, relief::material_name(material)),
                    INK,
                ));
                let back = (material + count - 1) % count;
                let on = (material + 1) % count;
                button(line, "<", false, move |world: &mut World| {
                    let told = land::set_material(world, at, slot, back);
                    world.resource_mut::<super::playtest::Told>().0 = told;
                });
                button(line, ">", false, move |world: &mut World| {
                    let told = land::set_material(world, at, slot, on);
                    world.resource_mut::<super::playtest::Told>().0 = told;
                });
            });
        }
    }
    body.spawn(text(
        "The bed is dug as deep as chosen, its banks half as deep; removing fills it to the \
         ground's level. A sector's liquids 1 and 2 name its water, lava or swamp.",
        FAINT,
    ));
}

/// Runs `act` on the world, telling its line on the status line.
fn telling(
    act: impl Fn(&mut World) -> Result<String, String> + Clone + Send + Sync + 'static,
) -> impl Fn(&mut World) + Clone + Send + Sync + 'static {
    move |world: &mut World| {
        let line = act(world).unwrap_or_else(|e| e);
        world.resource_mut::<Told>().0 = line;
    }
}

/// The objects' types with their pictures, a search and a group at a time, what a scatter places,
/// and the objects chosen.
fn objects_section(
    body: &mut ChildSpawnerCommands,
    shown: &Tools,
    catalog: &ObjectCatalog,
    (search, chosen): (&Search, usize),
    pictures: &mut impl FnMut(Thumb) -> Handle<Image>,
) {
    body.spawn(row()).with_children(|line| {
        let words = if search.typing {
            format!("Search: {}_  (Enter ends)", search.text)
        } else if search.text.is_empty() {
            "Search: all types (click to type)".to_owned()
        } else {
            format!("Search: {} (click to type)", search.text)
        };
        button(line, words, search.typing, |world: &mut World| {
            let mut search = world.resource_mut::<Search>();
            search.typing = !search.typing;
        });
        if !search.text.is_empty() {
            button(line, "Clear", false, |world: &mut World| {
                world.resource_mut::<Search>().text.clear();
                world.resource_mut::<Tools>().kind_page = 0;
            });
        }
    });
    body.spawn(row()).with_children(|line| {
        button(
            line,
            "All",
            shown.group.is_none(),
            tools(|t| {
                t.group = None;
                t.kind_page = 0;
            }),
        );
        for group in Group::ALL {
            button(
                line,
                group.label(),
                shown.group == Some(group),
                tools(move |t| {
                    t.group = Some(group);
                    t.kind_page = 0;
                }),
            );
        }
    });
    let found = objects::listed(catalog, &search.text, shown.group);
    title(
        body,
        &format!(
            "{} types, the most used first; Shift-click mixes",
            found.len()
        ),
    );
    let count = found.len().div_ceil(KINDS);
    let page = shown.kind_page.min(count.saturating_sub(1));
    body.spawn(row()).with_children(|grid| {
        for ty in found.iter().skip(page * KINDS).take(KINDS) {
            let key = (ty.kind, ty.variant);
            let chosen = shown.kinds.contains(&key);
            let border = BorderColor::all(if chosen { CHOSEN } else { Color::NONE });
            let node = Node {
                width: Val::Px(KIND),
                height: Val::Px(KIND),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            };
            let act = move |world: &mut World| {
                let shift = world
                    .resource::<ButtonInput<KeyCode>>()
                    .any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
                let mut tools = world.resource_mut::<Tools>();
                if !shift {
                    tools.kinds = vec![key];
                } else if let Some(i) = tools.kinds.iter().position(|k| *k == key) {
                    tools.kinds.remove(i);
                } else {
                    tools.kinds.push(key);
                }
                tools.remove = false;
                if matches!(tools.tool, Tool::Select | Tool::Pick) {
                    tools.tool = Tool::Brush;
                }
            };
            match ty.picture() {
                Some((picture, region)) => {
                    let image = ImageNode::new(pictures(Thumb::Object(picture, region)));
                    clickable(grid, (node, image, border), act);
                }
                None => {
                    clickable(grid, (node, BackgroundColor(BUTTON), border), act)
                        .with_child(text(ty.label(), INK));
                }
            }
        }
    });
    pages(body, page, count, |t, page| t.kind_page = page);
    let names: Vec<String> = shown
        .kinds
        .iter()
        .filter_map(|&(kind, variant)| catalog.get(kind, variant))
        .map(|t| format!("{} ({})", t.label(), t.kind))
        .collect();
    if names.is_empty() {
        body.spawn(text("Click a picture to choose what to place", INK));
    } else {
        let mut words = format!("Places {}", names.join(", "));
        if words.chars().count() > 120 {
            words = words.chars().take(117).collect::<String>() + "...";
        }
        body.spawn(text(words, CHOSEN));
    }
    body.spawn(row()).with_children(|line| {
        line.spawn(text("Scatter:", INK));
        for density in DENSITIES {
            button(
                line,
                format!("{density}%"),
                shown.density == density,
                tools(move |t| t.density = density),
            );
        }
    });
    body.spawn(row()).with_children(|line| {
        let block = shown.block;
        button(
            line,
            if block {
                "Blocks cells as its type does"
            } else {
                "Leaves the cells alone"
            },
            block,
            tools(move |t| t.block = !block),
        );
        let remove = shown.remove;
        button(
            line,
            "Take away instead",
            remove,
            tools(move |t| t.remove = !remove),
        );
    });
    if chosen > 0 {
        body.spawn(text(format!("{chosen} objects chosen"), CHOSEN));
        body.spawn(row()).with_children(|line| {
            button(line, "Take away", false, telling(objects::take_away));
            button(
                line,
                "Copy",
                false,
                telling(|world| objects::carry(world, (1, 1), true)),
            );
            button(line, "Let go", false, |world: &mut World| {
                world.resource_mut::<Chosen>().0.clear();
            });
        });
        body.spawn(row()).with_children(|line| {
            line.spawn(text("Move a cell:", INK));
            for (label, by) in [
                ("left", (-1, 1)),
                ("right", (1, -1)),
                ("up", (-1, -1)),
                ("down", (1, 1)),
            ] {
                button(
                    line,
                    label,
                    false,
                    telling(move |world| objects::carry(world, by, false)),
                );
            }
        });
    }
    body.spawn(text(
        "Inspect (V): click an object, Shift-click more, drag over the ground for a box, drag a \
         chosen one to move it. Delete takes the chosen away, Cmd-D copies them. Brush (P) \
         places one a cell, larger scatters; Rectangle and Fill scatter.",
        FAINT,
    ));
}

/// The area chosen and its properties, each stepped through the values the world's areas take,
/// or the empty place of the grid chosen and the button that makes an area on it.
fn areas_section(body: &mut ChildSpawnerCommands, about: Option<&About>) {
    let Some(about) = about else {
        body.spawn(text(
            "Click an area, or an empty place of the grid, to choose it.",
            INK,
        ));
        return;
    };
    let (x, y) = about.at;
    let Some(entry) = &about.entry else {
        body.spawn(text(format!("No area at {x},{y}"), CHOSEN));
        body.spawn(row()).with_children(|line| {
            button(
                line,
                "Create an area here",
                false,
                telling(|world| areas::create(world, None)),
            );
        });
        body.spawn(text(
            "It takes the music, the region and the weather of the area beside it, and its \
             commonest ground; flat and fully lit, it meets the land about it.",
            FAINT,
        ));
        return;
    };
    let made = if about.made { ", made by this map" } else { "" };
    body.spawn(text(format!("Area {x},{y}, id {}{made}", entry.id), CHOSEN));
    let music = about.music_label();
    for (label, value, property) in [
        ("Music", music, Property::Music),
        ("Region", entry.area.to_string(), Property::Region),
        (
            "Weather",
            opensacred_mapedit::areas::weather_name(&entry.weather),
            Property::Weather,
        ),
        (
            "Ambience (fliers, sound)",
            entry.nature.to_string(),
            Property::Ambience,
        ),
    ] {
        body.spawn(row()).with_children(|line| {
            button(
                line,
                "<",
                false,
                telling(move |world| areas::step(world, property, false)),
            );
            button(
                line,
                ">",
                false,
                telling(move |world| areas::step(world, property, true)),
            );
            line.spawn(text(format!("{label}: {value}"), INK));
        });
    }
    body.spawn(row()).with_children(|line| {
        let dungeon = entry.dungeon;
        button(
            line,
            if dungeon {
                "A dungeon: a grey light at every hour"
            } else {
                "Outdoors: the day's light"
            },
            dungeon,
            telling(move |world| areas::set(world, json!({ "dungeon": !dungeon }))),
        );
    });
    if about.made {
        body.spawn(row()).with_children(|line| {
            button(line, "Take this area away", false, telling(areas::delete));
        });
    }
    body.spawn(text(
        "The values step through those the world's areas take. Each change is a step to undo; \
         Save writes them into the map's index of the world.",
        FAINT,
    ));
}

/// A part of what a paste lays: its label, whether it is laid, and what turns it.
type Flip = (&'static str, bool, fn(&mut Parts));

/// What is copied, what a paste lays of it, the stamp's name, and the map's stamps.
fn stamps_section(body: &mut ChildSpawnerCommands, shown: &StampsShow) {
    match shown.held {
        Some(([width, height], objects, buildings)) => body.spawn(text(
            format!(
                "Copied {width} x {height} cells, {objects} objects, {buildings} buildings, from \
                 {}",
                shown.from
            ),
            CHOSEN,
        )),
        None => body.spawn(text(
            "Nothing copied: drag the Rectangle (U) over cells to copy them.",
            INK,
        )),
    };
    title(body, "A paste lays");
    body.spawn(row()).with_children(|line| {
        let parts = shown.parts;
        let flips: [Flip; 5] = [
            ("Ground", parts.ground, |p| p.ground = !p.ground),
            ("Heights", parts.heights, |p| p.heights = !p.heights),
            ("Light", parts.light, |p| p.light = !p.light),
            ("Ways", parts.ways, |p| p.ways = !p.ways),
            ("Objects", parts.objects, |p| p.objects = !p.objects),
        ];
        for (label, on, flip) in flips {
            button(line, label, on, move |world: &mut World| {
                flip(&mut world.resource_mut::<Clipboard>().parts);
            });
        }
    });
    if shown.held.is_some() {
        body.spawn(row()).with_children(|line| {
            let words = if shown.naming {
                format!("Stamp's name: {}_  (Enter keeps it)", shown.name)
            } else {
                "Keep as a stamp (click to name it)".to_owned()
            };
            button(line, words, shown.naming, |world: &mut World| {
                let mut clipboard = world.resource_mut::<Clipboard>();
                clipboard.naming = !clipboard.naming;
            });
        });
    }
    title(
        body,
        &format!(
            "{} stamps of this map: click one to take it",
            shown.stamps.len()
        ),
    );
    body.spawn(row()).with_children(|line| {
        for (name, [width, height]) in &shown.stamps {
            let taken = name.clone();
            button(
                line,
                format!("{name} ({width}x{height})"),
                false,
                telling(move |world| stamps::take(world, &taken)),
            );
            let armed = shown.armed.as_deref() == Some(name.as_str());
            let gone = name.clone();
            button(
                line,
                if armed { "Delete?" } else { "x" },
                armed,
                telling(move |world| {
                    if world.resource::<Clipboard>().armed.as_deref() == Some(gone.as_str()) {
                        stamps::delete(world, &gone)
                    } else {
                        world.resource_mut::<Clipboard>().armed = Some(gone.clone());
                        Ok(format!(
                            "click Delete? to take stamp {gone:?} away; it cannot be undone"
                        ))
                    }
                }),
            );
        }
    });
    body.spawn(text(
        "Rectangle (U): drag over cells to copy them, up to 256 a side, with their objects and \
         the buildings wholly in them. Brush (P): click to paste, the copy's top corner on the \
         cell. Each paste is a step to undo.",
        FAINT,
    ));
}

/// What the panes of the objects, the areas, the stamps and the life show.
type Panes<'w> = (
    Res<'w, Kinds>,
    Res<'w, Search>,
    Res<'w, Chosen>,
    Res<'w, Areas>,
    Res<'w, Clipboard>,
    Res<'w, Edits>,
    Option<Res<'w, sound::Index>>,
    Res<'w, Lives>,
    Res<'w, Types>,
);

/// The life's types a page.
const LIFE_TYPES: usize = 14;

/// The life's kinds, its types found by the search a page at a time, how a creature or a chest is
/// placed, a portal's first cell, and the thing chosen.
fn life_section(
    body: &mut ChildSpawnerCommands,
    (shown, catalog): (&Lives, Option<&opensacred_mapedit::life::Catalog>),
    (chosen, count): (Option<&str>, usize),
) {
    let life = |change: fn(&mut Lives)| {
        move |world: &mut World| change(&mut world.resource_mut::<Lives>())
    };
    body.spawn(row()).with_children(|line| {
        for kind in LifeKind::ALL {
            button(
                line,
                kind.label(),
                shown.kind == kind,
                move |world: &mut World| {
                    let mut lives = world.resource_mut::<Lives>();
                    lives.kind = kind;
                    lives.page = 0;
                    lives.from = None;
                },
            );
        }
    });
    if shown.kind == LifeKind::Portal {
        let words = match shown.from {
            Some(from) => format!("From {},{}: click the cell it leads to", from.x, from.y),
            None => "Brush (P): click the portal's cell, then the cell it leads to".to_owned(),
        };
        body.spawn(text(words, CHOSEN));
        body.spawn(row()).with_children(|line| {
            let back = shown.both_ways;
            button(line, "Leads back too", back, move |world: &mut World| {
                world.resource_mut::<Lives>().both_ways = !back
            });
        });
        body.spawn(text(
            "Place an object on its cells (Objects, 9) to show where it is.",
            FAINT,
        ));
    } else {
        body.spawn(row()).with_children(|line| {
            let words = if shown.typing {
                format!("Search: {}_  (Enter ends)", shown.search)
            } else if shown.search.is_empty() {
                "Search: all (click to type)".to_owned()
            } else {
                format!("Search: {} (click to type)", shown.search)
            };
            button(line, words, shown.typing, life(|l| l.typing = !l.typing));
            if !shown.search.is_empty() {
                button(
                    line,
                    "Clear",
                    false,
                    life(|l| {
                        l.search.clear();
                        l.page = 0;
                    }),
                );
            }
        });
        match catalog {
            None => {
                body.spawn(text("Reading the game's creatures and items...", INK));
            }
            Some(catalog) => {
                let found = lives::listed(catalog, shown.kind, &shown.search);
                let pages = found.len().div_ceil(LIFE_TYPES).max(1);
                let page = shown.page.min(pages - 1);
                title(body, &format!("{} types", found.len()));
                let chosen_type = match shown.kind {
                    LifeKind::Creature => shown.creature,
                    LifeKind::Item => shown.item,
                    LifeKind::Chest => shown.chest,
                    LifeKind::Portal => None,
                };
                body.spawn(row()).with_children(|grid| {
                    for (kind, name, foe) in found.iter().skip(page * LIFE_TYPES).take(LIFE_TYPES) {
                        let label = match foe {
                            Some(true) => format!("{name} (foe)"),
                            _ => name.clone(),
                        };
                        let (kind, of) = (*kind, shown.kind);
                        button(
                            grid,
                            label,
                            chosen_type == Some(kind),
                            move |world: &mut World| {
                                let mut lives = world.resource_mut::<Lives>();
                                match of {
                                    LifeKind::Creature => lives.creature = Some(kind),
                                    LifeKind::Item => lives.item = Some(kind),
                                    LifeKind::Chest => lives.chest = Some(kind),
                                    LifeKind::Portal => {}
                                }
                            },
                        );
                    }
                });
                if pages > 1 {
                    body.spawn(row()).with_children(|line| {
                        line.spawn(text(format!("Page {} of {pages}", page + 1), INK));
                        button(line, "<", false, move |world: &mut World| {
                            world.resource_mut::<Lives>().page = page.saturating_sub(1);
                        });
                        button(line, ">", false, move |world: &mut World| {
                            world.resource_mut::<Lives>().page = (page + 1).min(pages - 1);
                        });
                    });
                }
            }
        }
    }
    if shown.kind == LifeKind::Creature {
        body.spawn(row()).with_children(|line| {
            line.spawn(text("Group:", INK));
            for count in COUNTS {
                button(
                    line,
                    count.to_string(),
                    shown.count == count,
                    move |world: &mut World| {
                        world.resource_mut::<Lives>().count = count;
                    },
                );
            }
        });
        body.spawn(row()).with_children(|line| {
            line.spawn(text("Level:", INK));
            for level in lives::LEVELS {
                let label = level.map_or_else(|| "its area's".to_owned(), |l| l.to_string());
                button(
                    line,
                    label,
                    shown.level == level,
                    move |world: &mut World| {
                        world.resource_mut::<Lives>().level = level;
                    },
                );
            }
        });
        body.spawn(row()).with_children(|line| {
            for (label, hostile) in [
                ("As its type", None),
                ("Hostile", Some(true)),
                ("Peaceful", Some(false)),
            ] {
                button(
                    line,
                    label,
                    shown.hostile == hostile,
                    move |world: &mut World| {
                        world.resource_mut::<Lives>().hostile = hostile;
                    },
                );
            }
            let boss = shown.boss;
            button(line, "Boss", boss, move |world: &mut World| {
                world.resource_mut::<Lives>().boss = !boss;
            });
        });
    }
    if shown.kind == LifeKind::Chest {
        body.spawn(row()).with_children(|line| {
            line.spawn(text("Value:", INK));
            for value in VALUES {
                button(
                    line,
                    value.to_string(),
                    shown.value == value,
                    move |world: &mut World| {
                        world.resource_mut::<Lives>().value = value;
                    },
                );
            }
        });
        body.spawn(row()).with_children(|line| {
            line.spawn(text("Random items:", INK));
            for randoms in 0..=3u32 {
                button(
                    line,
                    randoms.to_string(),
                    shown.randoms == randoms,
                    move |world: &mut World| {
                        world.resource_mut::<Lives>().randoms = randoms;
                    },
                );
            }
        });
    }
    title(body, &format!("{count} things in this map's life"));
    if let Some(chosen) = chosen {
        body.spawn(text(chosen, CHOSEN));
        body.spawn(row()).with_children(|line| {
            button(line, "Take away", false, telling(lives::delete));
            button(line, "Let go", false, life(|l| l.chosen = None));
        });
    }
    body.spawn(text(
        "Brush (P): click to place. Inspect (V): click a thing to choose it; Delete takes it \
         away. Each is a step to undo. A creature is made once in each game and stays dead; \
         an item until taken, a chest until opened.",
        FAINT,
    ));
}

/// Builds the panel's content again when what it shows changes.
fn build(
    mut commands: Commands,
    roots: Query<Entity, With<Root>>,
    (tools_now, tiles, data): (Res<Tools>, Res<Tiles>, Res<Data>),
    (mut thumbs, mut images): (ResMut<Thumbs>, ResMut<Assets<Image>>),
    (look, view): (Res<super::camera::Look>, Res<super::view::View>),
    (kinds, search, chosen, areas_now, clipboard, edits, sound, lives_now, types): Panes,
    mut built: Local<Option<Shows>>,
) {
    let here = opensacred_mapedit::coords::sector_at_screen((look.at.x, look.at.y))
        .and_then(|at| view.sector(at).map(|s| (at, s.liquids)));
    let shows = Shows::of(
        &tools_now,
        tiles.catalog.is_some(),
        here,
        (
            kinds.catalog.is_some() || kinds.failed.is_some(),
            &search,
            chosen.0.len(),
        ),
        (
            areas::about_of(&areas_now, &data, &edits.doc, sound.as_deref()),
            StampsShow::of(&clipboard),
        ),
        Some((
            lives_now.clone(),
            types.catalog.is_some(),
            lives_now.chosen.and_then(|id| {
                edits
                    .doc
                    .life()
                    .get(id)
                    .map(|thing| lives::describe(id, thing, types.catalog.as_deref()))
            }),
            edits.doc.life().placed.len(),
        )),
    );
    if built.as_ref() == Some(&shows) {
        return;
    }
    let (shows_area, shows_stamps, shows_life) =
        (shows.area.clone(), shows.stamps.clone(), shows.life.clone());
    *built = Some(shows);
    let Ok(root) = roots.single() else {
        return;
    };
    let shared = thumbs::shared(&data);
    let mut pictures = |thumb: Thumb| thumbs.get(thumb, &mut images, &shared);
    let shown = tools_now.clone();
    commands.entity(root).despawn_children();
    commands.entity(root).with_children(|body| {
        title(body, "Tools");
        body.spawn(row()).with_children(|line| {
            for tool in Tool::ALL {
                button(
                    line,
                    tool.label(),
                    shown.tool == tool,
                    tools(move |t| t.tool = tool),
                );
            }
        });
        body.spawn(row()).with_children(|line| {
            let size = shown.size;
            line.spawn(text(format!("Brush {size} x {size} cells ([ and ])"), INK));
            button(
                line,
                "-",
                false,
                tools(move |t| t.size = size.saturating_sub(1).max(1)),
            );
            button(
                line,
                "+",
                false,
                tools(move |t| t.size = (size + 1).min(MOST_SIZE)),
            );
        });
        title(body, "Paints");
        body.spawn(row()).with_children(|line| {
            for layer in Layer::ALL {
                button(
                    line,
                    layer.label(),
                    shown.layer == layer,
                    move |world: &mut World| {
                        world.resource_scope(|world, mut tools: Mut<Tools>| {
                            tools.set_layer(layer, &mut world.resource_mut::<Overlays>());
                        });
                    },
                );
            }
        });
        match (shown.layer, &tiles.catalog) {
            (Layer::Tiles | Layer::Blends, None) => {
                let words = tiles.failed.as_ref().map_or_else(
                    || "Reading the world's tile sets...".to_owned(),
                    |e| format!("The tile sets did not read: {e}"),
                );
                body.spawn(text(words, INK));
            }
            (Layer::Tiles, Some(catalog)) => {
                tiles_section(body, &shown, catalog, &mut pictures);
            }
            (Layer::Blends, Some(catalog)) => {
                blends_section(body, &shown, catalog, &mut pictures);
            }
            (Layer::Blocked, _) => {
                body.spawn(row()).with_children(|line| {
                    for (way, label) in [
                        (Way::Walkable, "Walkable"),
                        (Way::ArrowsPass, "Blocked, arrows fly over"),
                        (Way::Solid, "Solid"),
                    ] {
                        button(line, label, shown.way == way, tools(move |t| t.way = way));
                    }
                });
                body.spawn(text(
                    "Stairs, doors, teleports and entrances keep their codes.",
                    FAINT,
                ));
            }
            (Layer::Ground, _) => {
                body.spawn(row()).with_children(|line| {
                    for (nature, name) in (0u8..).zip(NATURES) {
                        if LIQUIDS.contains(&nature) {
                            continue;
                        }
                        button(
                            line,
                            name,
                            shown.nature == nature,
                            tools(move |t| t.nature = nature),
                        );
                    }
                });
                body.spawn(text("Water's ground changes with Water (8).", FAINT));
            }
            (Layer::Settlement, _) => {
                body.spawn(row()).with_children(|line| {
                    button(
                        line,
                        "Mark as a settlement",
                        shown.settlement,
                        tools(|t| t.settlement = true),
                    );
                    button(
                        line,
                        "Clear",
                        !shown.settlement,
                        tools(|t| t.settlement = false),
                    );
                });
            }
            (Layer::Heights, _) => heights_section(body, &shown),
            (Layer::Light, _) => light_section(body, &shown),
            (Layer::Water, _) => water_section(body, &shown, here),
            (Layer::Objects, _) => match &kinds.catalog {
                Some(catalog) => objects_section(
                    body,
                    &shown,
                    catalog,
                    (&search, chosen.0.len()),
                    &mut pictures,
                ),
                None => {
                    let words = kinds.failed.as_ref().map_or_else(
                        || "Reading the world's objects...".to_owned(),
                        |e| format!("The objects' types did not read: {e}"),
                    );
                    body.spawn(text(words, INK));
                }
            },
            (Layer::Areas, _) => areas_section(body, shows_area.as_ref()),
            (Layer::Stamps, _) => stamps_section(body, &shows_stamps),
            (Layer::Life, _) => {
                if let Some((lives_shown, _, chosen_line, count)) = &shows_life {
                    life_section(
                        body,
                        (lives_shown, types.catalog.as_deref()),
                        (chosen_line.as_deref(), *count),
                    );
                }
            }
        }
        if let Some(lacking) = shown.lacking() {
            body.spawn(text(lacking, CHOSEN));
        }
        body.spawn(text(
            "Cmd-Z undo, Shift-Cmd-Z redo, Cmd-S save.\nOption-click: take a cell's look.\n\
             Move: arrows, WASD, right-drag, two fingers.\nZoom: wheel, pinch.",
            FAINT,
        ));
    });
}

fn spawn(mut commands: Commands) {
    commands.spawn((
        Root,
        Panel,
        Node {
            position_type: PositionType::Absolute,
            top: Val::Px(26.0),
            left: Val::Px(0.0),
            bottom: Val::Px(24.0),
            width: Val::Px(WIDTH),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(5.0),
            padding: UiRect::all(Val::Px(7.0)),
            overflow: Overflow::clip(),
            ..default()
        },
        BackgroundColor(BAR),
        GlobalZIndex(500),
        Pickable::default(),
    ));
}

pub struct PalettePlugin;

impl Plugin for PalettePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn)
            .add_systems(Update, build.run_if(in_state(AppState::Editor)));
    }
}
