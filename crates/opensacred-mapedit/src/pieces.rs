//! Pieces of the map: a rectangle of cells cut out of the world with their objects, and laid
//! again elsewhere, as a copy, or later, as a stamp kept in the project's `stamps/`.
//!
//! A piece holds its cells whole (their tiles and decals, nature, heights, light, the ways they may
//! be walked), the objects standing on them, their places taken from their cells, and the
//! buildings that lie in it whole: no building crosses its sector's border, and its floors'
//! inside layers lie in its sector (a scan of the converted world of 2026-12-06), so a building
//! comes with its record, its layers, its cells and its objects, and is laid again in one sector.
//! A building's cell whose building the piece does not hold whole is left out, so that no cell
//! points to a building that is not there. A building is known by its anchor's cell, so a copy
//! takes a state of its own; its doors, which the scripts place, do not come with it.
//!
//! What a paste lays is chosen part by part: the ground (tiles, decals and nature), the heights,
//! the light, the ways and the objects, which take the place of those of the cells laid over; a
//! building's cells are laid whole, and the cells about the piece take the heights and the light
//! of the corners they share with it (`relief::meet`). A paste is refused where it would fall outside the world or
//! over a building's cells, or would lay a building across a sector's border.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use opensacred_data::world::{Building, Cell, Layer, StaticObject};
use serde::{Deserialize, Serialize};

use crate::coords::GlobalCell;
use crate::doc::{At, Doc};
use crate::objects::{self, Base, ObjectCatalog, Slot};
use crate::project::{Project, write_atomic};
use crate::relief;

/// The stamps' directory under a project, their files' extension, and their layout's version.
pub const STAMPS: &str = "stamps";
const EXTENSION: &str = "stamp";
const STAMP_VERSION: u32 = 1;
/// The most cells a side of a piece.
pub const MOST_SIDE: i64 = 256;
/// A cell's flags: a building's, a door's, a blocked one's, a settlement's.
const STRUCTURE: u8 = 0x1;
const SETTLEMENT: u8 = 0x2;
const BLOCKED: u8 = 0x8;

/// What a paste lays of a piece; each part laid unless told otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Parts {
    /// The tiles, the decals and the nature.
    pub ground: bool,
    /// The heights and where creatures stand.
    pub heights: bool,
    pub light: bool,
    /// The ways the cells may be walked: their codes, their blocked and settlement flags.
    pub ways: bool,
    /// The objects, in place of those of the cells laid over.
    pub objects: bool,
}

impl Default for Parts {
    fn default() -> Self {
        Self {
            ground: true,
            heights: true,
            light: true,
            ways: true,
            objects: true,
        }
    }
}

/// An object of a piece: its cell in the piece, the ground's height at its cell's middle when it
/// was cut, and the object, its place (and its attached objects') from its cell's top corner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PieceObject {
    pub at: [u32; 2],
    pub ground: i64,
    pub object: StaticObject,
}

/// A building of a piece: its anchor's cell in the piece, and its record, whose floors name the
/// piece's layers from 1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PieceBuilding {
    pub anchor: [u32; 2],
    pub building: Building,
}

/// A rectangle of cells cut out of the map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Piece {
    /// Its columns and rows.
    pub size: [u32; 2],
    /// Its cells, row by row; none where a cell is left out.
    pub cells: Vec<Option<Cell>>,
    pub objects: Vec<PieceObject>,
    pub buildings: Vec<PieceBuilding>,
    /// The inside layers of its buildings' floors, placed from its first cell.
    pub layers: Vec<Layer>,
    /// The cell it was cut from, its first.
    pub from: [i64; 2],
}

impl Piece {
    /// Its cells held, of all it covers.
    pub fn cells_held(&self) -> usize {
        self.cells.iter().filter(|c| c.is_some()).count()
    }

    /// The cell of its column `x` and row `y`, where it holds one.
    fn cell(&self, x: u32, y: u32) -> Option<&Cell> {
        let index = usize::try_from(y * self.size[0] + x).ok()?;
        self.cells.get(index)?.as_ref()
    }
}

/// The top corner of `cell` on the original's screen at zoom 1.
fn corner(cell: GlobalCell) -> (i64, i64) {
    (48 * (cell.x - cell.y), 24 * (cell.x + cell.y))
}

/// Moves `object` and those attached to it by `(dx, dy)` pixels.
fn shift(object: &mut StaticObject, dx: i64, dy: i64) {
    object.x = i32::try_from(i64::from(object.x) + dx).unwrap_or(object.x);
    object.y = i32::try_from(i64::from(object.y) + dy).unwrap_or(object.y);
    for child in &mut object.children {
        shift(child, dx, dy);
    }
}

/// The building `cell` of data `data` belongs to: its anchor's global cell.
fn anchor_of(cell: GlobalCell, data: &Cell) -> Option<GlobalCell> {
    (data.flags & STRUCTURE != 0).then(|| {
        GlobalCell::new(
            cell.x + i64::from(data.offsets[0]),
            cell.y + i64::from(data.offsets[1]),
        )
    })
}

/// The global cell of index `index` of sector `at`.
fn cell_in(at: At, index: usize) -> GlobalCell {
    let index = i64::try_from(index).unwrap_or(0);
    GlobalCell::new(
        i64::from(at.0) * 64 + index % 64,
        i64::from(at.1) * 64 + index / 64,
    )
}

/// Whether `cell` lies in the rectangle from `a` to `b`, corners included.
fn within(cell: GlobalCell, a: GlobalCell, b: GlobalCell) -> bool {
    (a.x..=b.x).contains(&cell.x) && (a.y..=b.y).contains(&cell.y)
}

/// Whether a layer's grid lies in the rectangle from `a` to `b`.
fn layer_within(layer: &Layer, a: GlobalCell, b: GlobalCell) -> bool {
    let first = GlobalCell::new(i64::from(layer.x), i64::from(layer.y));
    let last = GlobalCell::new(
        first.x + i64::from(layer.width) - 1,
        first.y + i64::from(layer.height) - 1,
    );
    within(first, a, b) && within(last, a, b)
}

/// The building of anchor `anchor` whole in the rectangle from `a` to `b`, with its sector's
/// layers: its record, if every cell of it, its anchor and its floors' layers lie in it.
fn whole_building(
    doc: &Doc,
    base: Base,
    anchor: GlobalCell,
    a: GlobalCell,
    b: GlobalCell,
) -> Option<(Building, Vec<Layer>)> {
    let at = anchor.sector()?;
    let sector = objects::sector_of(doc, base, at)?;
    let index = u16::try_from(anchor.index()).ok()?;
    let building = sector.buildings.iter().find(|b| b.cell == index)?;
    if !within(anchor, a, b) {
        return None;
    }
    for (i, data) in sector.cells.iter().enumerate() {
        let cell = cell_in(at, i);
        if anchor_of(cell, data) == Some(anchor) && !within(cell, a, b) {
            return None;
        }
    }
    let mut layers = Vec::new();
    for &floor in &building.floors {
        let layer = sector.layers.get(usize::from(floor).checked_sub(1)?)?;
        if !layer_within(layer, a, b) {
            return None;
        }
        layers.push(layer.clone());
    }
    Some((building.clone(), layers))
}

/// Cuts the rectangle of cells from `a` to `b` (either corners) out of the map: its cells, with
/// the objects on them if `objects`, and the buildings whole in it if `buildings`.
pub fn cut(
    doc: &Doc,
    base: Base,
    a: GlobalCell,
    b: GlobalCell,
    objects: bool,
    buildings: bool,
) -> Result<Piece, String> {
    let (from, to) = (
        GlobalCell::new(a.x.min(b.x), a.y.min(b.y)),
        GlobalCell::new(a.x.max(b.x), a.y.max(b.y)),
    );
    let (columns, rows) = (to.x - from.x + 1, to.y - from.y + 1);
    if columns > MOST_SIDE || rows > MOST_SIDE {
        return Err(format!(
            "{columns} x {rows} cells: a piece is at most {MOST_SIDE} a side"
        ));
    }
    let size = [
        u32::try_from(columns).map_err(|e| e.to_string())?,
        u32::try_from(rows).map_err(|e| e.to_string())?,
    ];
    // The buildings whole in it, by their anchors.
    let mut whole: Vec<(GlobalCell, Building, Vec<Layer>)> = Vec::new();
    let mut partial: Vec<GlobalCell> = Vec::new();
    let mut cells = Vec::new();
    for y in from.y..=to.y {
        for x in from.x..=to.x {
            let cell = GlobalCell::new(x, y);
            let data = objects::cell_of(doc, base, cell);
            let data = match (data, data_anchor(cell, doc, base)) {
                (Some(data), Some(anchor)) => {
                    let known = whole.iter().any(|(at, ..)| *at == anchor);
                    if !known && !partial.contains(&anchor) {
                        match whole_building(doc, base, anchor, from, to).filter(|_| buildings) {
                            Some((building, layers)) => whole.push((anchor, building, layers)),
                            None => partial.push(anchor),
                        }
                    }
                    (!partial.contains(&anchor)).then_some(data)
                }
                (data, None) => data,
                (None, Some(_)) => None,
            };
            cells.push(data);
        }
    }
    let mut piece = Piece {
        size,
        cells,
        objects: Vec::new(),
        buildings: Vec::new(),
        layers: Vec::new(),
        from: [from.x, from.y],
    };
    for (anchor, mut building, layers) in whole.clone() {
        let first = u16::try_from(piece.layers.len()).unwrap_or(0);
        for (i, floor) in building.floors.iter_mut().enumerate() {
            *floor = first + u16::try_from(i).unwrap_or(0) + 1;
        }
        for mut layer in layers {
            layer.x = u32::try_from(i64::from(layer.x) - from.x).unwrap_or(0);
            layer.y = u32::try_from(i64::from(layer.y) - from.y).unwrap_or(0);
            piece.layers.push(layer);
        }
        piece.buildings.push(PieceBuilding {
            anchor: [
                u32::try_from(anchor.x - from.x).unwrap_or(0),
                u32::try_from(anchor.y - from.y).unwrap_or(0),
            ],
            building,
        });
    }
    let first = from.sector().ok_or("the piece begins outside the world")?;
    let last = to.sector().ok_or("the piece ends outside the world")?;
    for sy in first.1..=last.1 {
        for sx in first.0..=last.0 {
            let Some(sector) = objects::sector_of(doc, base, (sx, sy)) else {
                continue;
            };
            for object in &sector.statics {
                let cell = cell_in((sx, sy), usize::from(object.cell));
                if !within(cell, from, to) {
                    continue;
                }
                let (x, y) = (
                    u32::try_from(cell.x - from.x).unwrap_or(0),
                    u32::try_from(cell.y - from.y).unwrap_or(0),
                );
                let Some(data) = piece.cell(x, y) else {
                    continue;
                };
                let in_building = anchor_of(cell, data).is_some();
                let kept = if in_building {
                    buildings
                } else {
                    objects && !objects::locked(object)
                };
                if !kept {
                    continue;
                }
                let mut object = object.clone();
                let (cx, cy) = corner(cell);
                shift(&mut object, -cx, -cy);
                piece.objects.push(PieceObject {
                    at: [x, y],
                    ground: objects::ground_height(data),
                    object,
                });
            }
        }
    }
    Ok(piece)
}

/// The anchor of the building that the cell `cell` belongs to, as the map has it.
fn data_anchor(cell: GlobalCell, doc: &Doc, base: Base) -> Option<GlobalCell> {
    anchor_of(cell, &objects::cell_of(doc, base, cell)?)
}

/// What a paste laid.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pasted {
    pub cells: usize,
    pub objects: usize,
    pub buildings: usize,
    /// The objects of the cells laid over, taken away.
    pub replaced: usize,
}

/// Lays `piece` with its first cell on `at`, its `parts`, within the gesture under way; the
/// objects of the cells laid over are taken away where it lays objects.
pub fn paste(
    doc: &mut Doc,
    base: Base,
    catalog: &ObjectCatalog,
    piece: &Piece,
    at: GlobalCell,
    parts: Parts,
    done: &mut Pasted,
) -> Result<(), String> {
    let target = |x: u32, y: u32| GlobalCell::new(at.x + i64::from(x), at.y + i64::from(y));
    // Every cell it lays must lie in the world, and on no building's.
    for y in 0..piece.size[1] {
        for x in 0..piece.size[0] {
            if piece.cell(x, y).is_none() {
                continue;
            }
            let cell = target(x, y);
            let Some(there) = objects::cell_of(doc, base, cell) else {
                return Err(format!(
                    "cell {},{} lies outside the world's areas: the piece does not fit there",
                    cell.x, cell.y
                ));
            };
            if there.flags & STRUCTURE != 0 {
                return Err(format!(
                    "cell {},{} belongs to a building, which a paste does not lay over",
                    cell.x, cell.y
                ));
            }
        }
    }
    // A building in one sector, with its floors.
    for building in &piece.buildings {
        let anchor = target(building.anchor[0], building.anchor[1]);
        let sector = anchor.sector().ok_or("outside the world")?;
        let fits = (0..piece.size[1])
            .flat_map(|y| (0..piece.size[0]).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                piece.cell(x, y).is_some_and(|data| {
                    let cell =
                        GlobalCell::new(piece.from[0] + i64::from(x), piece.from[1] + i64::from(y));
                    anchor_of(cell, data).is_some_and(|a| {
                        a.x - piece.from[0] == i64::from(building.anchor[0])
                            && a.y - piece.from[1] == i64::from(building.anchor[1])
                    })
                })
            })
            .all(|(x, y)| target(x, y).sector() == Some(sector))
            && building.building.floors.iter().all(|&floor| {
                piece
                    .layers
                    .get(usize::from(floor).saturating_sub(1))
                    .is_some_and(|layer| {
                        let first = target(layer.x, layer.y);
                        let last = target(
                            layer.x + layer.width.saturating_sub(1),
                            layer.y + layer.height.saturating_sub(1),
                        );
                        first.sector() == Some(sector) && last.sector() == Some(sector)
                    })
            });
        if !fits {
            return Err(format!(
                "the building whose anchor would be cell {},{} would cross an area's border: \
                 move the paste so that it lies in one area",
                anchor.x, anchor.y
            ));
        }
    }
    // The objects of the cells laid over go where it lays objects.
    if parts.objects {
        let mut slots = Vec::new();
        for y in 0..piece.size[1] {
            for x in 0..piece.size[0] {
                if piece.cell(x, y).is_none() {
                    continue;
                }
                let cell = target(x, y);
                let Some(sector) = cell.sector().and_then(|s| objects::sector_of(doc, base, s))
                else {
                    continue;
                };
                let index = u16::try_from(cell.index()).unwrap_or(0);
                for (slot, object) in objects::in_cell(&sector.statics, index).iter().enumerate() {
                    if !objects::locked(object) {
                        slots.push(Slot { cell, slot });
                    }
                }
            }
        }
        done.replaced = slots.len();
        if !slots.is_empty() {
            let mut gone = objects::Done::default();
            objects::remove(doc, base, catalog, &slots, false, &mut gone)?;
        }
    }
    // The cells.
    let mut laid_cells = Vec::new();
    for y in 0..piece.size[1] {
        for x in 0..piece.size[0] {
            let Some(data) = piece.cell(x, y) else {
                continue;
            };
            laid_cells.push(target(x, y));
            let laid = doc.paint(target(x, y), base, |cell| {
                if data.flags & STRUCTURE != 0 {
                    *cell = data.clone();
                    return true;
                }
                if parts.ground {
                    cell.tile = data.tile;
                    cell.overlays.clone_from(&data.overlays);
                    cell.ground = (data.ground & 0xF0) | (cell.ground & 0x0F);
                }
                if parts.heights {
                    cell.heights = data.heights;
                    cell.heights2 = data.heights2;
                }
                if parts.light {
                    cell.light = data.light;
                }
                if parts.ways {
                    cell.ground = (cell.ground & 0xF0) | (data.ground & 0x0F);
                    let kept = BLOCKED | SETTLEMENT;
                    cell.flags = (cell.flags & !kept) | (data.flags & kept);
                }
                true
            });
            if laid {
                done.cells += 1;
            }
        }
    }
    // The cells about them share their corners, and the objects on them follow the land.
    let met = relief::meet(&laid_cells, &|c| objects::cell_of(doc, base, c));
    objects::put_land(doc, base, met);
    // The objects, each on its cell's ground there.
    for item in &piece.objects {
        let Some(data) = piece.cell(item.at[0], item.at[1]) else {
            continue;
        };
        let in_building = data.flags & STRUCTURE != 0;
        if !parts.objects && !in_building {
            continue;
        }
        let cell = target(item.at[0], item.at[1]);
        let Some(sector) = cell.sector() else {
            continue;
        };
        let mut object = item.object.clone();
        let (cx, cy) = corner(cell);
        let rise = if parts.heights || in_building {
            0
        } else {
            objects::cell_of(doc, base, cell).map_or(0, |c| objects::ground_height(&c))
                - item.ground
        };
        shift(&mut object, cx, cy - rise);
        object.cell = u16::try_from(cell.index()).unwrap_or(0);
        doc.set_statics(sector, base, |list| {
            objects::insert(list, object);
            true
        });
        done.objects += 1;
    }
    // The buildings, their records and their floors' layers.
    for building in &piece.buildings {
        let anchor = target(building.anchor[0], building.anchor[1]);
        let Some(sector) = anchor.sector() else {
            continue;
        };
        let index = u16::try_from(anchor.index()).unwrap_or(0);
        doc.set_buildings(sector, base, |buildings, layers| {
            let mut record = building.building.clone();
            for floor in &mut record.floors {
                let Some(layer) = piece.layers.get(usize::from(*floor).saturating_sub(1)) else {
                    continue;
                };
                let mut layer = layer.clone();
                let placed = target(layer.x, layer.y);
                layer.x = u32::try_from(placed.x).unwrap_or(0);
                layer.y = u32::try_from(placed.y).unwrap_or(0);
                layers.push(layer);
                // Its floor names its layer from 1.
                *floor = u16::try_from(layers.len()).unwrap_or(0);
            }
            record.cell = index;
            let place = buildings.partition_point(|b| b.cell < index);
            buildings.insert(place, record);
            true
        });
        done.buildings += 1;
    }
    Ok(())
}

/// The project's stamps' directory.
pub fn stamps_dir(project: &Project) -> PathBuf {
    project.root().join(STAMPS)
}

/// A stamp's name, checked: letters, digits, spaces, `-` and `_`, 1 to 40 of them.
pub fn stamp_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > 40
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
    {
        bail!("a stamp's name of 1 to 40 letters, digits, spaces, - and _");
    }
    Ok(name.to_owned())
}

/// A stamp's file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StampFile {
    version: u32,
    name: String,
    /// Seconds since 1970.
    made: u64,
    piece: Piece,
}

/// A stamp of the project, as a list tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StampInfo {
    pub name: String,
    pub size: [u32; 2],
    pub cells: usize,
    pub objects: usize,
    pub buildings: usize,
    pub from: [i64; 2],
    pub made: u64,
}

/// The file of the stamp `name` in `dir`.
fn stamp_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.{EXTENSION}"))
}

/// Keeps `piece` as the project's stamp `name`, over one of that name only if `replace`.
pub fn save_stamp(project: &Project, name: &str, piece: &Piece, replace: bool) -> Result<()> {
    let name = stamp_name(name)?;
    let path = stamp_path(&stamps_dir(project), &name);
    if path.exists() && !replace {
        bail!("a stamp {name:?} is kept already: give replace to keep this one in its place");
    }
    let file = StampFile {
        version: STAMP_VERSION,
        name: name.clone(),
        made: crate::history::now(),
        piece: piece.clone(),
    };
    let raw = postcard::to_stdvec(&file).map_err(|e| anyhow!("encoding a stamp: {e}"))?;
    write_atomic(&path, &miniz_oxide::deflate::compress_to_vec(&raw, 6))
        .with_context(|| format!("writing {}", path.display()))
}

/// The stamp file at `path`.
fn read_stamp(path: &Path) -> Result<StampFile> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let raw = miniz_oxide::inflate::decompress_to_vec(&bytes)
        .map_err(|e| anyhow!("inflating {}: {e:?}", path.display()))?;
    let file: StampFile =
        postcard::from_bytes(&raw).map_err(|e| anyhow!("decoding {}: {e}", path.display()))?;
    if file.version != STAMP_VERSION {
        bail!("{}: a stamp of version {}", path.display(), file.version);
    }
    Ok(file)
}

/// The project's stamp `name`.
pub fn load_stamp(project: &Project, name: &str) -> Result<Piece> {
    let name = stamp_name(name)?;
    let path = stamp_path(&stamps_dir(project), &name);
    if !path.exists() {
        bail!("no stamp {name:?}: stamps_list names them");
    }
    Ok(read_stamp(&path)?.piece)
}

/// The project's stamps, by name.
pub fn list_stamps(project: &Project) -> Result<Vec<StampInfo>> {
    let dir = stamps_dir(project);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Ok(Vec::new());
    };
    let mut stamps = Vec::new();
    for path in entries.filter_map(Result::ok).map(|e| e.path()) {
        if path.extension().is_none_or(|e| e != EXTENSION) {
            continue;
        }
        let file = read_stamp(&path)?;
        stamps.push(StampInfo {
            name: file.name,
            size: file.piece.size,
            cells: file.piece.cells_held(),
            objects: file.piece.objects.len(),
            buildings: file.piece.buildings.len(),
            from: file.piece.from,
            made: file.made,
        });
    }
    stamps.sort_by_key(|s| s.name.to_lowercase());
    Ok(stamps)
}

/// Takes the project's stamp `name` away.
pub fn delete_stamp(project: &Project, name: &str) -> Result<()> {
    let name = stamp_name(name)?;
    let path = stamp_path(&stamps_dir(project), &name);
    if !path.exists() {
        bail!("no stamp {name:?}");
    }
    fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))
}

#[cfg(test)]
mod tests;
