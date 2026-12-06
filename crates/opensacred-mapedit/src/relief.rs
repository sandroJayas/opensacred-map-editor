//! The land's tools: the corners' heights and light, which the cells about a corner share, edited
//! as one grid across the sectors' borders (OpenSacred's docs/02 §5.3), and the liquids laid over cells, their
//! beds dug under them and their banks about them (OpenSacred's docs/02 §5.2); and the original's liquid
//! materials, two of which a sector names.
//!
//! A corner is a point of the grid between the cells: corner `(x, y)` is the top corner of cell
//! `(x, y)`, the right one of the cell left of it, the bottom one of the cell above and left, and
//! the left one of the cell above. Heights keep the world's steps of 5 pixels within −125 to 125,
//! light its steps of 20 down from 255. A cell's standing heights (`heights2`, where a creature
//! stands) follow its drawn ground where they did, within 12.5 pixels, and stay where they did
//! not (a bridge, a walkway). The corners of a building's cells and of a door keep their heights
//! while the buildings are kept. A liquid's cell has the nature of its slot, `WATERA` or
//! `WATERB`, its heights its bed, its standing heights 0, the surface; a bank's corners sink half
//! as deep as the bed.

use std::collections::{HashMap, HashSet};

use opensacred_data::world::Cell;

use crate::catalog::LIQUIDS;
use crate::coords::GlobalCell;

/// The heights' step and bounds, in pixels at zoom 1, as the world has them.
pub const STEP: i32 = 5;
pub const HIGHEST: i32 = 125;
pub const LOWEST: i32 = -125;
/// The light's step and bounds: full light 255, darker by steps of 20.
pub const LIGHT_STEP: i32 = 20;
pub const FULL_LIGHT: i32 = 255;
pub const DARKEST: i32 = 15;
/// Pixels at zoom 1 a step of a standing height is: 2.5 units of the models' height, of
/// 1.7173 pixels each (OpenSacred's docs/02 §5.2, "The second heights").
const STANDING_PIXELS: f64 = 2.5 * 1.717_300_2;
/// How far a standing height may lie from its drawn ground and follow it still, in pixels: 99.2%
/// of the walkable cells off the liquids lie within (OpenSacred's docs/02 §5.2).
const FOLLOWS: f64 = 12.5;
/// The softest edge, in corners.
pub const MOST_SOFT: u8 = 8;

/// The cells' flags (OpenSacred's docs/02 §5.2, `+0x1E`): a building's structure, a door, unwalkable.
const STRUCTURE: u8 = 0x1;
const DOOR: u8 = 0x4;
const BLOCKED: u8 = 0x8;
/// The ground byte's low nibble of a cell blocked that arrows fly over.
const ARROWS_PASS: u8 = 2;
/// The nature of a bridge.
const BRIDGE: u8 = 7;

/// A cell's corners in their order.
const LEFT: usize = 0;
const TOP: usize = 1;
const RIGHT: usize = 2;
const BOTTOM: usize = 3;

/// One of the original's liquid materials.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Material {
    /// Its name here.
    pub name: &'static str,
    /// Its frames' series in `texture.pak`.
    pub series: &'static str,
    /// Water, lava or sulphur.
    pub kind: &'static str,
    /// Whether its bed shows through it.
    pub clear: bool,
}

const fn material(
    name: &'static str,
    series: &'static str,
    kind: &'static str,
    clear: bool,
) -> Material {
    Material {
        name,
        series,
        kind,
        clear,
    }
}

/// The original's 14 liquid materials in its order (`0x4189DF`, `opensacred-game`'s `liquids`);
/// a sector names one for each of its two slots.
pub const MATERIALS: [Material; 14] = [
    material("water", "b_water", "water", true),
    material("water 2", "b_water", "water", true),
    material("water c", "c_water", "water", true),
    material("water d", "d_water", "water", true),
    material("lava a", "a_lava", "lava", false),
    material("lava b", "b_lava", "lava", false),
    material("lava c", "c_lava", "lava", false),
    material("sulphur", "a_schwefel", "sulphur", false),
    material("lava d", "d_lava", "lava", false),
    material("swamp water", "e_water", "water", false),
    material("water f", "f_water", "water", true),
    material("water g", "g_water", "water", true),
    material("lava e", "e_lava", "lava", false),
    material("water drained by a quest", "b_water", "water", false),
];

/// The material named `name` (its name or its number), none if there is none.
pub fn material_named(name: &str) -> Option<u8> {
    let wanted = name.trim().to_lowercase().replace(['_', '-'], " ");
    if let Ok(number) = wanted.parse::<u8>() {
        return (usize::from(number) < MATERIALS.len()).then_some(number);
    }
    (0u8..)
        .zip(MATERIALS)
        .find(|(_, m)| m.name == wanted)
        .map(|(n, _)| n)
}

/// The name of material `material`.
pub fn material_name(material: u8) -> &'static str {
    MATERIALS
        .get(usize::from(material))
        .map_or("unknown", |m| m.name)
}

/// A point of the grid between the cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Corner {
    pub x: i64,
    pub y: i64,
}

impl Corner {
    pub fn new(x: i64, y: i64) -> Self {
        Self { x, y }
    }

    /// The cells that share it, each with its place among the cell's corners (left, top, right,
    /// bottom).
    pub fn cells(self) -> [(GlobalCell, usize); 4] {
        [
            (GlobalCell::new(self.x, self.y), TOP),
            (GlobalCell::new(self.x - 1, self.y), RIGHT),
            (GlobalCell::new(self.x - 1, self.y - 1), BOTTOM),
            (GlobalCell::new(self.x, self.y - 1), LEFT),
        ]
    }

    /// The eight corners about it.
    fn around(self) -> impl Iterator<Item = Corner> {
        (-1..=1)
            .flat_map(move |dy| (-1..=1).map(move |dx| (dx, dy)))
            .filter(|&d| d != (0, 0))
            .map(move |(dx, dy)| Corner::new(self.x + dx, self.y + dy))
    }
}

/// The corners of `cell`: left, top, right, bottom.
pub fn corners(cell: GlobalCell) -> [Corner; 4] {
    [
        Corner::new(cell.x, cell.y + 1),
        Corner::new(cell.x, cell.y),
        Corner::new(cell.x + 1, cell.y),
        Corner::new(cell.x + 1, cell.y + 1),
    ]
}

/// The corners of `cells` at full strength, and those up to `soft` corners beyond them at less,
/// the farther the less; in rows.
pub fn reach(cells: &[GlobalCell], soft: u8) -> Vec<(Corner, f32)> {
    let soft = soft.min(MOST_SOFT);
    let mut strength: HashMap<Corner, f32> = HashMap::new();
    let mut ring: Vec<Corner> = Vec::new();
    for &cell in cells {
        for corner in corners(cell) {
            if strength.insert(corner, 1.0).is_none() {
                ring.push(corner);
            }
        }
    }
    for distance in 1..=soft {
        let share = 1.0 - f32::from(distance) / f32::from(soft + 1);
        let mut next = Vec::new();
        for corner in &ring {
            for near in corner.around() {
                if let std::collections::hash_map::Entry::Vacant(free) = strength.entry(near) {
                    free.insert(share);
                    next.push(near);
                }
            }
        }
        ring = next;
    }
    let mut reached: Vec<(Corner, f32)> = strength.into_iter().collect();
    reached.sort_unstable_by_key(|(c, _)| (c.y, c.x));
    reached
}

/// Whether `cell` lies under a liquid.
pub fn is_liquid(cell: &Cell) -> bool {
    LIQUIDS.contains(&(cell.ground >> 4))
}

/// Whether the land tools leave the corners of `cell` alone while the buildings are kept: a
/// building's cell or a door.
fn building(cell: &Cell) -> bool {
    cell.flags & (STRUCTURE | DOOR) != 0
}

/// Whether the ground carries a special code: a teleport, stairs, an entrance or an exit.
fn special(cell: &Cell) -> bool {
    matches!(cell.ground & 0xF, 3 | 5..=10)
}

/// `value` to the nearest multiple of `step`.
fn round_to(value: f64, step: i32) -> i32 {
    let step = f64::from(step);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a height or a light, rounded within an i8's or a u8's range"
    )]
    let rounded = ((value / step).round() * step) as i32;
    rounded
}

/// A height in the world's steps and bounds.
fn height(value: f64) -> i8 {
    i8::try_from(round_to(value, STEP).clamp(LOWEST, HIGHEST)).unwrap_or(0)
}

/// A light in the world's steps down from full light, within its bounds.
fn light(value: f64) -> u8 {
    let steps = round_to(f64::from(FULL_LIGHT) - value, LIGHT_STEP);
    u8::try_from((FULL_LIGHT - steps).clamp(DARKEST, FULL_LIGHT)).unwrap_or(u8::MAX)
}

/// The standing height of a drawn ground `height` pixels high.
fn standing(height: i8) -> i8 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "at most 125 pixels, 29 steps"
    )]
    let steps = (f64::from(height) / STANDING_PIXELS).round() as i32;
    i8::try_from(steps).unwrap_or(0)
}

/// Whether a standing height `standing` stands on a drawn ground `height` pixels high.
fn stands_on(standing: i8, height: i8) -> bool {
    (f64::from(standing) * STANDING_PIXELS - f64::from(height)).abs() <= FOLLOWS
}

/// Makes `cell`'s standing heights follow its drawn heights where they changed from `before`'s
/// and stood on them; a liquid's, before or after, stay its surface's.
fn follow(cell: &mut Cell, before: &Cell) {
    if is_liquid(before) || is_liquid(cell) {
        return;
    }
    for k in 0..4 {
        if cell.heights[k] != before.heights[k] && stands_on(before.heights2[k], before.heights[k])
        {
            cell.heights2[k] = standing(cell.heights[k]);
        }
    }
}

/// What a land tool does to the corners it reaches, each by its strength.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Land {
    /// Raises the ground by pixels, lowers it below 0.
    Raise(i32),
    /// Brings the ground to a height in pixels.
    Flatten(i32),
    /// Brings each corner toward the mean of those about it, by a share from 0 to 1.
    Smooth(f32),
    /// Makes the light brighter by an amount, darker below 0.
    Brighten(i32),
    /// Brings the light to a level, 255 full.
    Light(u8),
    /// Brings each corner's light toward the mean of those about it, by a share.
    SmoothLight(f32),
}

impl Land {
    /// Whether it changes the heights, not the light.
    pub fn heights(self) -> bool {
        matches!(self, Self::Raise(_) | Self::Flatten(_) | Self::Smooth(_))
    }

    /// Whether a stroke does it once to a corner, from where the corner was when it began: all
    /// but smoothing, which a stroke repeats.
    pub fn once(self) -> bool {
        !matches!(self, Self::Smooth(_) | Self::SmoothLight(_))
    }

    /// What a fill spreads over: the cells of the same heights, or of the same light.
    pub fn region_key(self, cell: &Cell) -> u64 {
        let bytes = if self.heights() {
            cell.heights.map(i8::cast_unsigned)
        } else {
            cell.light
        };
        u64::from(u32::from_le_bytes(bytes))
    }
}

/// A corner's value in a cell: its height, or its light.
fn value(cell: &Cell, k: usize, heights: bool) -> f64 {
    if heights {
        f64::from(cell.heights[k])
    } else {
        f64::from(cell.light[k])
    }
}

/// The mean of a corner's values in the cells that share it, none where no cell is there.
fn mean(corner: Corner, now: &impl Fn(GlobalCell) -> Option<Cell>, heights: bool) -> Option<f64> {
    let values: Vec<f64> = corner
        .cells()
        .into_iter()
        .filter_map(|(cell, k)| now(cell).map(|data| value(&data, k, heights)))
        .collect();
    #[expect(clippy::cast_precision_loss, reason = "at most four values")]
    let count = values.len() as f64;
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / count)
}

/// The cells that `land` changes over the corners `reached`, each with its strength, and what
/// they become. `now` gives a cell as it is; `start` as it was when the stroke began, whence the
/// tools that a stroke does once start. The corners of a building's cells keep their heights
/// while `keep_buildings`.
pub fn land(
    land: Land,
    reached: &[(Corner, f32)],
    now: &impl Fn(GlobalCell) -> Option<Cell>,
    start: &impl Fn(GlobalCell) -> Option<Cell>,
    keep_buildings: bool,
) -> Vec<(GlobalCell, Cell)> {
    let heights = land.heights();
    let mut edited: HashMap<GlobalCell, Cell> = HashMap::new();
    for &(corner, strength) in reached {
        let strength = f64::from(strength);
        let sharing: Vec<(GlobalCell, usize, Cell)> = corner
            .cells()
            .into_iter()
            .filter_map(|(cell, k)| now(cell).map(|data| (cell, k, data)))
            .collect();
        if sharing.is_empty()
            || (heights && keep_buildings && sharing.iter().any(|(_, _, data)| building(data)))
        {
            continue;
        }
        // Smoothing brings the corner, as one, toward the mean of the corners about it.
        let smoothed = match land {
            Land::Smooth(share) | Land::SmoothLight(share) => {
                let Some(here) = mean(corner, now, heights) else {
                    continue;
                };
                let about: Vec<f64> = std::iter::once(here)
                    .chain(corner.around().filter_map(|c| mean(c, now, heights)))
                    .collect();
                #[expect(clippy::cast_precision_loss, reason = "at most nine values")]
                let average = about.iter().sum::<f64>() / about.len() as f64;
                Some(here + (average - here) * f64::from(share) * strength)
            }
            _ => None,
        };
        for (cell, k, data) in sharing {
            let from =
                start(cell).map_or_else(|| value(&data, k, heights), |s| value(&s, k, heights));
            let target = match land {
                Land::Raise(by) => from + f64::from(round_to(f64::from(by) * strength, STEP)),
                Land::Flatten(to) => from + (f64::from(to) - from) * strength,
                Land::Brighten(by) => {
                    from + f64::from(round_to(f64::from(by) * strength, LIGHT_STEP))
                }
                Land::Light(to) => from + (f64::from(to) - from) * strength,
                Land::Smooth(_) | Land::SmoothLight(_) => smoothed.unwrap_or(from),
            };
            let entry = edited.entry(cell).or_insert_with(|| data.clone());
            if heights {
                entry.heights[k] = height(target);
            } else {
                entry.light[k] = light(target);
            }
        }
    }
    finish(edited, now)
}

/// The cells about the cells `laid`, which a paste laid whole, that share a corner with them,
/// each such corner's height and light made the laid cell's there, their standing heights
/// following; a building's cell keeps its heights. `now` gives a cell as it is, a laid one as it
/// was laid. So the cells laid meet the land about them without a step.
pub fn meet(
    laid: &[GlobalCell],
    now: &impl Fn(GlobalCell) -> Option<Cell>,
) -> Vec<(GlobalCell, Cell)> {
    let inside: HashSet<GlobalCell> = laid.iter().copied().collect();
    let mut edited: HashMap<GlobalCell, Cell> = HashMap::new();
    for &cell in laid {
        let Some(data) = now(cell) else {
            continue;
        };
        for (k, corner) in corners(cell).into_iter().enumerate() {
            for (other, j) in corner.cells() {
                if inside.contains(&other) {
                    continue;
                }
                let Some(current) = now(other) else {
                    continue;
                };
                let entry = edited.entry(other).or_insert_with(|| current.clone());
                if !building(&current) {
                    entry.heights[j] = data.heights[k];
                }
                entry.light[j] = data.light[k];
            }
        }
    }
    finish(edited, now)
}

/// The cells of `edited` that differ from `now`, their standing heights following, in rows.
fn finish(
    edited: HashMap<GlobalCell, Cell>,
    now: &impl Fn(GlobalCell) -> Option<Cell>,
) -> Vec<(GlobalCell, Cell)> {
    let mut changed: Vec<(GlobalCell, Cell)> = edited
        .into_iter()
        .filter_map(|(cell, mut data)| {
            let before = now(cell)?;
            follow(&mut data, &before);
            (data != before).then_some((cell, data))
        })
        .collect();
    changed.sort_unstable_by_key(|(c, _)| (c.y, c.x));
    changed
}

/// What the liquids' tool does to the cells it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Water {
    /// Lays the liquid of slot `slot` (0 its sector's first, 1 its second) over the cells, its
    /// bed `depth` pixels deep, the cells walkable (a ford) or blocked with arrows flying over.
    Add {
        slot: usize,
        depth: i32,
        walkable: bool,
    },
    /// Takes the liquid off the cells, their nature `nature`, its bed filled up to the ground's
    /// level where no liquid stays beside it.
    Remove { nature: u8 },
}

impl Water {
    /// What a fill spreads over: the cells of the same nature, or of the same liquid.
    pub fn region_key(self, cell: &Cell) -> u64 {
        match self {
            Self::Add { .. } => u64::from(cell.ground >> 4),
            Self::Remove { .. } => (u64::from(is_liquid(cell)) << 4) | u64::from(cell.ground >> 4),
        }
    }
}

/// Whether the liquids' tool leaves `cell` alone: a special code, a bridge, a bridge's cell over
/// a liquid (standing above its surface), and a building's or a door while they are kept.
fn kept(cell: &Cell, keep_buildings: bool) -> bool {
    special(cell)
        || cell.ground >> 4 == BRIDGE
        || (is_liquid(cell) && cell.heights2.iter().any(|&h| !stands_on(h, 0)))
        || (keep_buildings && building(cell))
}

/// The cells that `water` changes over `cells`, and what they become, `now` giving a cell as it
/// is; a building's cells and their banks stay while `keep_buildings`.
pub fn water(
    water: Water,
    cells: &[GlobalCell],
    now: &impl Fn(GlobalCell) -> Option<Cell>,
    keep_buildings: bool,
) -> Vec<(GlobalCell, Cell)> {
    let mut edited: HashMap<GlobalCell, Cell> = HashMap::new();
    let mut touched: Vec<GlobalCell> = Vec::new();
    for &cell in cells {
        let Some(data) = now(cell) else {
            continue;
        };
        if kept(&data, keep_buildings) {
            continue;
        }
        let mut wet = data.clone();
        match water {
            Water::Add { slot, walkable, .. } => {
                let nature = LIQUIDS[slot.min(1)];
                let code = if walkable { 0 } else { ARROWS_PASS };
                wet.ground = (nature << 4) | code;
                if walkable {
                    wet.flags &= !BLOCKED;
                }
                wet.heights2 = [0; 4];
            }
            Water::Remove { nature } => {
                if !is_liquid(&data) {
                    continue;
                }
                wet.ground = (nature.min(15) << 4) | (data.ground & 0xF);
                if !special(&data) {
                    wet.ground &= 0xF0;
                }
            }
        }
        edited.insert(cell, wet);
        touched.push(cell);
    }
    let read = |cell: GlobalCell, edited: &HashMap<GlobalCell, Cell>| {
        edited.get(&cell).cloned().or_else(|| now(cell))
    };
    let mut seen: HashSet<Corner> = HashSet::new();
    for &cell in &touched {
        for corner in corners(cell) {
            if !seen.insert(corner) {
                continue;
            }
            let sharing: Vec<(GlobalCell, usize, Cell)> = corner
                .cells()
                .into_iter()
                .filter_map(|(c, k)| read(c, &edited).map(|data| (c, k, data)))
                .collect();
            if keep_buildings && sharing.iter().any(|(_, _, data)| building(data)) {
                continue;
            }
            let liquid = sharing.iter().filter(|(_, _, d)| is_liquid(d)).count();
            let level = match water {
                Water::Add { depth, .. } => {
                    let depth = depth.clamp(STEP, -LOWEST);
                    let deep = if liquid == sharing.len() {
                        -depth
                    } else {
                        -round_to(f64::from(depth) / 2.0, STEP).max(STEP)
                    };
                    Some(deep)
                }
                // A bank of a liquid left keeps its height.
                Water::Remove { .. } if liquid > 0 => None,
                Water::Remove { .. } => Some(0),
            };
            let Some(level) = level else {
                continue;
            };
            for (c, k, data) in sharing {
                let current = i32::from(data.heights[k]);
                let wanted = match water {
                    Water::Add { .. } => current.min(level),
                    Water::Remove { .. } => current.max(level),
                };
                if wanted != current {
                    let entry = edited.entry(c).or_insert(data);
                    entry.heights[k] = height(f64::from(wanted));
                }
            }
        }
    }
    // The cells that came out of a liquid stand on their ground where they stood on its surface.
    if let Water::Remove { .. } = water {
        for cell in &touched {
            let (Some(before), Some(data)) = (now(*cell), edited.get_mut(cell)) else {
                continue;
            };
            for k in 0..4 {
                if stands_on(before.heights2[k], 0) {
                    data.heights2[k] = standing(data.heights[k]);
                }
            }
        }
    }
    finish(edited, now)
}

/// The mean height of the corners of `cells`, in the world's steps, none without cells.
pub fn mean_height(cells: &[GlobalCell], now: &impl Fn(GlobalCell) -> Option<Cell>) -> Option<i32> {
    let mut seen: HashSet<Corner> = HashSet::new();
    let mut values = Vec::new();
    for &cell in cells {
        for corner in corners(cell) {
            if seen.insert(corner)
                && let Some(mean) = mean(corner, now, true)
            {
                values.push(mean);
            }
        }
    }
    #[expect(clippy::cast_precision_loss, reason = "a region's corners")]
    let count = values.len() as f64;
    (!values.is_empty()).then(|| i32::from(height(values.iter().sum::<f64>() / count)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::tests::cell;

    /// A flat world of grass, 20 × 20 cells from (−10, −10).
    fn world() -> HashMap<GlobalCell, Cell> {
        let mut cells = HashMap::new();
        for y in -10..10 {
            for x in -10..10 {
                cells.insert(GlobalCell::new(x, y), cell(0, 0x40));
            }
        }
        cells
    }

    fn reader(world: &HashMap<GlobalCell, Cell>) -> impl Fn(GlobalCell) -> Option<Cell> + '_ {
        |cell| world.get(&cell).cloned()
    }

    fn put(world: &mut HashMap<GlobalCell, Cell>, changed: Vec<(GlobalCell, Cell)>) {
        world.extend(changed);
    }

    /// Whether every corner's cells agree on its height.
    fn shared(world: &HashMap<GlobalCell, Cell>) -> bool {
        world.keys().all(|&at| {
            corners(at).into_iter().all(|corner| {
                let values: Vec<i8> = corner
                    .cells()
                    .into_iter()
                    .filter_map(|(c, k)| world.get(&c).map(|d| d.heights[k]))
                    .collect();
                values.windows(2).all(|w| w[0] == w[1])
            })
        })
    }

    #[test]
    fn a_cells_corners_are_shared_by_the_cells_about_them() {
        let at = GlobalCell::new(3, -7);
        for (k, corner) in corners(at).into_iter().enumerate() {
            assert!(corner.cells().contains(&(at, k)));
            for (other, place) in corner.cells() {
                assert_eq!(corners(other)[place], corner);
            }
        }
        assert_eq!(corners(at)[TOP], Corner::new(3, -7));
        assert_eq!(corners(at)[BOTTOM], Corner::new(4, -6));
        assert_eq!(corners(at)[LEFT], Corner::new(3, -6));
        assert_eq!(corners(at)[RIGHT], Corner::new(4, -7));
    }

    #[test]
    fn a_soft_edge_reaches_further_and_weaker() {
        let hard = reach(&[GlobalCell::new(0, 0)], 0);
        assert_eq!(hard.len(), 4);
        assert!(hard.iter().all(|&(_, s)| s == 1.0));
        let soft = reach(&[GlobalCell::new(0, 0)], 2);
        // 2 × 2 corners, then 4 × 4, then 6 × 6.
        assert_eq!(soft.len(), 36);
        let at = |x, y| {
            soft.iter()
                .find(|(c, _)| *c == Corner::new(x, y))
                .unwrap()
                .1
        };
        assert_eq!(at(1, 1), 1.0);
        assert!((at(2, 2) - 2.0 / 3.0).abs() < 1e-6);
        assert!((at(-2, 3) - 1.0 / 3.0).abs() < 1e-6);
    }

    #[test]
    fn raising_lifts_the_corners_as_one_and_the_ground_one_stands_on() {
        let mut world = world();
        // A bridge's cell, whose standing heights lie above its ground.
        world.get_mut(&GlobalCell::new(1, 0)).unwrap().heights2 = [9; 4];
        let reached = reach(&[GlobalCell::new(0, 0), GlobalCell::new(1, 0)], 1);
        let changed = land(
            Land::Raise(20),
            &reached,
            &reader(&world),
            &reader(&world),
            true,
        );
        put(&mut world, changed);
        assert!(shared(&world));
        let raised = &world[&GlobalCell::new(0, 0)];
        assert_eq!(raised.heights, [20; 4]);
        // 20 pixels are some 4.7 steps of the standing heights.
        assert_eq!(raised.heights2, [5; 4]);
        assert_eq!(world[&GlobalCell::new(1, 0)].heights2, [9; 4]);
        // The soft edge half as high, in the steps of 5.
        assert_eq!(world[&GlobalCell::new(-1, 0)].heights[LEFT], 10);
        assert_eq!(world[&GlobalCell::new(-3, 0)].heights, [0; 4]);
        // Lowering past the lowest stops there.
        let changed = land(
            Land::Raise(-400),
            &reach(&[GlobalCell::new(5, 5)], 0),
            &reader(&world),
            &reader(&world),
            true,
        );
        put(&mut world, changed);
        assert_eq!(world[&GlobalCell::new(5, 5)].heights, [-125; 4]);
    }

    #[test]
    fn a_stroke_raises_a_corner_once_from_where_it_began() {
        let mut world = world();
        let start = world.clone();
        let reached = reach(&[GlobalCell::new(0, 0)], 0);
        for _ in 0..3 {
            let changed = land(
                Land::Raise(10),
                &reached,
                &reader(&world),
                &reader(&start),
                true,
            );
            put(&mut world, changed);
        }
        assert_eq!(world[&GlobalCell::new(0, 0)].heights, [10; 4]);
    }

    #[test]
    fn a_buildings_corners_stay_unless_let_go() {
        let mut world = world();
        world.get_mut(&GlobalCell::new(2, 2)).unwrap().flags = STRUCTURE;
        let reached = reach(&[GlobalCell::new(1, 1), GlobalCell::new(2, 2)], 0);
        let now = world.clone();
        let kept = land(
            Land::Raise(10),
            &reached,
            &reader(&now),
            &reader(&now),
            true,
        );
        put(&mut world, kept);
        assert_eq!(world[&GlobalCell::new(2, 2)].heights, [0; 4]);
        // The corner the building shares with the cell beside it stays too.
        assert_eq!(world[&GlobalCell::new(1, 1)].heights, [10, 10, 10, 0]);
        let now = world.clone();
        let let_go = land(
            Land::Raise(10),
            &reached,
            &reader(&now),
            &reader(&now),
            false,
        );
        put(&mut world, let_go);
        assert_eq!(world[&GlobalCell::new(2, 2)].heights, [10; 4]);
    }

    /// Sets every cell's share of `corner` to `height`.
    fn lift(world: &mut HashMap<GlobalCell, Cell>, corner: Corner, height: i8) {
        for (c, k) in corner.cells() {
            world.get_mut(&c).unwrap().heights[k] = height;
        }
    }

    #[test]
    fn flattening_and_smoothing_bring_the_land_level() {
        let mut world = world();
        for corner in corners(GlobalCell::new(0, 0)) {
            lift(&mut world, corner, 40);
        }
        let mean = mean_height(&[GlobalCell::new(0, 0)], &reader(&world));
        assert_eq!(mean, Some(40));
        let now = world.clone();
        let flat = land(
            Land::Flatten(-15),
            &reach(&[GlobalCell::new(0, 0), GlobalCell::new(1, 0)], 0),
            &reader(&now),
            &reader(&now),
            true,
        );
        put(&mut world, flat);
        assert_eq!(world[&GlobalCell::new(0, 0)].heights, [-15; 4]);
        assert_eq!(world[&GlobalCell::new(1, 0)].heights, [-15; 4]);
        assert!(shared(&world));
        // A spike smoothed sinks toward the land about it.
        let mut world = self::world();
        lift(&mut world, Corner::new(0, 0), 90);
        let now = world.clone();
        let smooth = land(
            Land::Smooth(1.0),
            &reach(&[GlobalCell::new(0, 0)], 0),
            &reader(&now),
            &reader(&now),
            true,
        );
        put(&mut world, smooth);
        assert_eq!(world[&GlobalCell::new(0, 0)].heights[TOP], 10);
        assert!(shared(&world));
    }

    #[test]
    fn the_light_keeps_its_steps() {
        let mut world = world();
        let reached = reach(&[GlobalCell::new(0, 0)], 0);
        let now = world.clone();
        put(
            &mut world,
            land(
                Land::Brighten(-40),
                &reached,
                &reader(&now),
                &reader(&now),
                true,
            ),
        );
        assert_eq!(world[&GlobalCell::new(0, 0)].light, [215; 4]);
        let now = world.clone();
        put(
            &mut world,
            land(
                Land::Light(100),
                &reached,
                &reader(&now),
                &reader(&now),
                true,
            ),
        );
        // 100 lies nearest the step 95.
        assert_eq!(world[&GlobalCell::new(0, 0)].light, [95; 4]);
        let now = world.clone();
        put(
            &mut world,
            land(Land::Light(0), &reached, &reader(&now), &reader(&now), true),
        );
        assert_eq!(world[&GlobalCell::new(0, 0)].light, [15; 4]);
        assert_eq!(world[&GlobalCell::new(0, 0)].heights, [0; 4]);
    }

    #[test]
    fn water_digs_its_bed_and_banks_and_goes_again() {
        let mut world = world();
        world.get_mut(&GlobalCell::new(5, 5)).unwrap().ground = 0x45;
        let pond = crate::paint::rectangle(GlobalCell::new(0, 0), GlobalCell::new(5, 5));
        let add = Water::Add {
            slot: 0,
            depth: 10,
            walkable: false,
        };
        let changed = water(add, &pond, &reader(&world), true);
        put(&mut world, changed);
        let middle = &world[&GlobalCell::new(2, 2)];
        assert_eq!(
            (middle.ground, middle.heights, middle.heights2),
            (0x92, [-10; 4], [0; 4])
        );
        // The bank's corners half as deep, the land beside them sloping down to them, its
        // standing heights with it.
        let edge = &world[&GlobalCell::new(0, 2)];
        assert_eq!(edge.heights, [-5, -5, -10, -10]);
        let land_beside = &world[&GlobalCell::new(-1, 2)];
        assert_eq!(land_beside.ground, 0x40);
        assert_eq!(land_beside.heights, [0, 0, -5, -5]);
        assert_eq!(land_beside.heights2, [0, 0, -1, -1]);
        // The stairs' cell stays dry.
        assert_eq!(world[&GlobalCell::new(5, 5)].ground, 0x45);
        assert!(shared(&world));
        // Taken off, the pond is grass again and its bed level.
        let gone = water(Water::Remove { nature: 4 }, &pond, &reader(&world), true);
        put(&mut world, gone);
        let middle = &world[&GlobalCell::new(2, 2)];
        assert_eq!(
            (middle.ground, middle.heights, middle.heights2),
            (0x40, [0; 4], [0; 4])
        );
        assert_eq!(world[&GlobalCell::new(-1, 2)].heights, [0; 4]);
        assert!(shared(&world));
    }

    #[test]
    fn water_taken_off_part_of_a_pond_keeps_its_banks() {
        let mut world = world();
        let pond = crate::paint::rectangle(GlobalCell::new(0, 0), GlobalCell::new(3, 0));
        let add = Water::Add {
            slot: 1,
            depth: 20,
            walkable: true,
        };
        let wet = water(add, &pond, &reader(&world), true);
        put(&mut world, wet);
        assert_eq!(world[&GlobalCell::new(1, 0)].ground, 0xA0);
        let half = [GlobalCell::new(2, 0), GlobalCell::new(3, 0)];
        let dried = water(Water::Remove { nature: 11 }, &half, &reader(&world), true);
        put(&mut world, dried);
        let dry = &world[&GlobalCell::new(2, 0)];
        assert_eq!(dry.ground, 0xB0);
        // The corners it shares with the water left stay at the bank's depth.
        assert_eq!(dry.heights, [-10, -10, 0, 0]);
        assert!(shared(&world));
        assert_eq!(material_named("Lava_B"), Some(5));
        assert_eq!(material_named("9"), Some(9));
        assert_eq!(material_named("14"), None);
        assert_eq!(material_name(7), "sulphur");
    }
}
