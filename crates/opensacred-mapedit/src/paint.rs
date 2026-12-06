//! What the editor's ground tools paint on a cell, and the cells a brush, a rectangle, a stroke
//! or a fill covers.
//!
//! A cell's ground byte keeps its low nibble's special codes (a stair, a teleport, an entrance)
//! and a door its flag, which only their own tools are to change; and a cell under a liquid keeps
//! its nature, which the water's surfaces follow (OpenSacred's docs/02 §5.2).

use std::collections::{HashSet, VecDeque};

use opensacred_data::world::{Cell, DIAMONDS, Overlay};
use serde::{Deserialize, Serialize};

use crate::catalog::{Art, LIQUIDS};
use crate::coords::GlobalCell;

/// The most overlays that a blend brush stacks on a cell: the world has up to 21, all but 0.1 %
/// of its cells 3 or fewer.
pub const MOST_BLENDS: usize = 8;

/// The cells' flags (OpenSacred's docs/02 §5.2, `+0x1E`).
const SETTLEMENT: u8 = 0x2;
const DOOR: u8 = 0x4;
const BLOCKED: u8 = 0x8;
/// The ground byte's low nibble of a solid cell, and of one blocked that arrows fly over.
const SOLID: u8 = 1;
const ARROWS_PASS: u8 = 2;

/// Whether a creature may walk a cell, and an arrow fly over it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Way {
    Walkable,
    /// Blocked to walkers, open to arrows: water, a fence.
    ArrowsPass,
    /// Blocked to all: a wall, a rock.
    Solid,
}

impl Way {
    /// What a cell's bytes make of it.
    pub fn of(cell: &Cell) -> Self {
        match cell.ground & 0xF {
            SOLID => Self::Solid,
            ARROWS_PASS => Self::ArrowsPass,
            _ if cell.flags & BLOCKED != 0 => Self::Solid,
            _ => Self::Walkable,
        }
    }
}

/// A cell's ground look: its tile, its overlays and its nature, as the eyedropper takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub tile: u32,
    pub overlays: Vec<Overlay>,
    pub nature: u8,
}

impl Look {
    pub fn of(cell: &Cell) -> Self {
        Self {
            tile: cell.tile,
            overlays: cell.overlays.clone(),
            nature: cell.ground >> 4,
        }
    }
}

/// What a tool paints on each cell it covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Paint {
    /// The ground tile of `art`, the cell's blends taken off unless kept, and the nature given.
    Ground {
        art: Art,
        nature: Option<u8>,
        keep_blends: bool,
    },
    /// A cell's whole look.
    Look(Look),
    /// An overlay of `art` over the ground, through `mask`, or through its own alpha without one.
    Blend {
        art: Art,
        mask: Option<u32>,
    },
    /// Takes the cell's overlays off.
    EraseBlends,
    Way(Way),
    Nature(u8),
    Settlement(bool),
}

fn is_liquid(nature: u8) -> bool {
    LIQUIDS.contains(&nature)
}

/// Whether the cell carries a special code or a door, which the way's brush leaves alone.
fn special(cell: &Cell) -> bool {
    matches!(cell.ground & 0xF, 3 | 5..=10) || cell.flags & DOOR != 0
}

/// Sets the cell's nature to `nature`, unless either is a liquid's.
fn set_nature(cell: &mut Cell, nature: u8) {
    if !is_liquid(nature) && !is_liquid(cell.ground >> 4) && nature < 16 {
        cell.ground = (nature << 4) | (cell.ground & 0xF);
    }
}

impl Paint {
    /// Paints the cell `at`, answering whether it changed.
    pub fn apply(&self, at: GlobalCell, cell: &mut Cell) -> bool {
        let before = cell.clone();
        match self {
            Self::Ground {
                art,
                nature,
                keep_blends,
            } => {
                cell.tile = art.tile_at(at);
                if !keep_blends {
                    cell.overlays.clear();
                }
                if let Some(nature) = nature {
                    set_nature(cell, *nature);
                }
            }
            Self::Look(look) => {
                cell.tile = look.tile;
                cell.overlays.clone_from(&look.overlays);
                set_nature(cell, look.nature);
            }
            Self::Blend { art, mask } => {
                let overlay = Overlay {
                    art: art.tile_at(at),
                    mask: *mask,
                };
                if cell.overlays.last() != Some(&overlay) && cell.overlays.len() < MOST_BLENDS {
                    cell.overlays.push(overlay);
                }
            }
            Self::EraseBlends => cell.overlays.clear(),
            Self::Way(way) => {
                if !special(cell) {
                    let low = match way {
                        Way::Walkable => 0,
                        Way::ArrowsPass => ARROWS_PASS,
                        Way::Solid => SOLID,
                    };
                    cell.ground = (cell.ground & 0xF0) | low;
                    if *way != Way::Solid {
                        cell.flags &= !BLOCKED;
                    }
                }
            }
            Self::Nature(nature) => set_nature(cell, *nature),
            Self::Settlement(on) => {
                if *on {
                    cell.flags |= SETTLEMENT;
                } else {
                    cell.flags &= !SETTLEMENT;
                }
            }
        }
        *cell != before
    }

    /// What a fill from a cell spreads over: the cells that share this with it.
    pub fn region_key(&self, cell: &Cell) -> u64 {
        match self {
            Self::Ground { .. } | Self::Look(_) | Self::Blend { .. } | Self::EraseBlends => {
                u64::from(cell.tile / DIAMONDS)
            }
            Self::Way(_) => Way::of(cell) as u64,
            Self::Nature(_) => u64::from(cell.ground >> 4),
            Self::Settlement(_) => u64::from(cell.flags & SETTLEMENT),
        }
    }
}

/// The cells of a square brush `size` cells across about `centre` (a diamond on the screen).
pub fn square(centre: GlobalCell, size: u8) -> Vec<GlobalCell> {
    let size = i64::from(size.max(1));
    let low = -(size - 1) / 2;
    let mut cells = Vec::new();
    for dy in low..low + size {
        for dx in low..low + size {
            cells.push(GlobalCell::new(centre.x + dx, centre.y + dy));
        }
    }
    cells
}

/// The cells of the rectangle with corners `a` and `b`.
pub fn rectangle(a: GlobalCell, b: GlobalCell) -> Vec<GlobalCell> {
    let mut cells = Vec::new();
    for y in a.y.min(b.y)..=a.y.max(b.y) {
        for x in a.x.min(b.x)..=a.x.max(b.x) {
            cells.push(GlobalCell::new(x, y));
        }
    }
    cells
}

/// The cells of a line from `a` to `b`, so that a quick stroke leaves no gaps.
pub fn line(a: GlobalCell, b: GlobalCell) -> Vec<GlobalCell> {
    let (dx, dy) = ((b.x - a.x).abs(), -(b.y - a.y).abs());
    let (sx, sy) = ((b.x - a.x).signum(), (b.y - a.y).signum());
    let mut error = dx + dy;
    let mut at = a;
    let mut cells = vec![at];
    while at != b {
        let twice = 2 * error;
        if twice >= dy {
            error += dy;
            at.x += sx;
        }
        if twice <= dx {
            error += dx;
            at.y += sy;
        }
        cells.push(at);
    }
    cells
}

/// The cells joined to `start` by their sides through cells of the same key, `key` none where a
/// cell is not there to paint; at most `most` cells, and whether it stopped there.
pub fn fill(
    start: GlobalCell,
    key: impl Fn(GlobalCell) -> Option<u64>,
    most: usize,
) -> (Vec<GlobalCell>, bool) {
    let Some(wanted) = key(start) else {
        return (Vec::new(), false);
    };
    let mut seen: HashSet<GlobalCell> = HashSet::from([start]);
    let mut queue = VecDeque::from([start]);
    let mut cells = Vec::new();
    while let Some(at) = queue.pop_front() {
        if cells.len() >= most {
            return (cells, true);
        }
        cells.push(at);
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let next = GlobalCell::new(at.x + dx, at.y + dy);
            if !seen.contains(&next) && key(next) == Some(wanted) {
                seen.insert(next);
                queue.push_back(next);
            }
        }
    }
    (cells, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::tests::cell;

    #[test]
    fn the_ground_brush_lays_the_pattern_and_keeps_a_liquids_nature() {
        let mut pattern = [0u8; 16];
        pattern[5] = 9;
        let paint = Paint::Ground {
            art: Art { sheet: 3, pattern },
            nature: Some(4),
            keep_blends: false,
        };
        let mut grass = cell(0, 0x31);
        grass.overlays.push(Overlay { art: 1, mask: None });
        assert!(paint.apply(GlobalCell::new(5, 9), &mut grass));
        assert_eq!(grass.tile, 3 * DIAMONDS + 9);
        assert!(grass.overlays.is_empty());
        // The nature changed, the low nibble kept.
        assert_eq!(grass.ground, 0x41);
        let mut water = cell(0, 0x90);
        paint.apply(GlobalCell::new(0, 0), &mut water);
        assert_eq!((water.tile, water.ground), (3 * DIAMONDS, 0x90));
        // Painting it again changes nothing.
        assert!(!paint.apply(GlobalCell::new(5, 9), &mut grass));
    }

    #[test]
    fn blends_stack_up_to_their_most_and_do_not_repeat() {
        let paint = Paint::Blend {
            art: Art::exact(40),
            mask: Some(60 * DIAMONDS),
        };
        let mut ground = cell(0, 0x40);
        assert!(paint.apply(GlobalCell::new(0, 0), &mut ground));
        assert!(!paint.apply(GlobalCell::new(0, 0), &mut ground));
        assert_eq!(ground.overlays.len(), 1);
        for k in 0..20 {
            Paint::Blend {
                art: Art::exact(k),
                mask: None,
            }
            .apply(GlobalCell::new(0, 0), &mut ground);
        }
        assert_eq!(ground.overlays.len(), MOST_BLENDS);
        assert!(Paint::EraseBlends.apply(GlobalCell::new(0, 0), &mut ground));
        assert!(ground.overlays.is_empty());
    }

    #[test]
    fn the_way_brush_blocks_and_opens_cells_but_not_their_special_codes() {
        let mut open = cell(0, 0x40);
        assert!(Paint::Way(Way::Solid).apply(GlobalCell::default(), &mut open));
        assert!(!crate::inspect::walkable(&open));
        assert_eq!(Way::of(&open), Way::Solid);
        Paint::Way(Way::ArrowsPass).apply(GlobalCell::default(), &mut open);
        assert_eq!((open.ground, Way::of(&open)), (0x42, Way::ArrowsPass));
        let mut flagged = cell(0, 0x40);
        flagged.flags = BLOCKED;
        assert_eq!(Way::of(&flagged), Way::Solid);
        Paint::Way(Way::Walkable).apply(GlobalCell::default(), &mut flagged);
        assert!(crate::inspect::walkable(&flagged));
        // A stair and a door stay as they are.
        let mut stair = cell(0, 0x45);
        assert!(!Paint::Way(Way::Solid).apply(GlobalCell::default(), &mut stair));
        let mut door = cell(0, 0x41);
        door.flags = DOOR;
        assert!(!Paint::Way(Way::Walkable).apply(GlobalCell::default(), &mut door));
    }

    #[test]
    fn the_nature_and_settlement_brushes_change_their_bits_alone() {
        let mut ground = cell(7, 0x42);
        assert!(Paint::Nature(11).apply(GlobalCell::default(), &mut ground));
        assert_eq!(ground.ground, 0xB2);
        assert!(!Paint::Nature(9).apply(GlobalCell::default(), &mut ground));
        assert!(Paint::Settlement(true).apply(GlobalCell::default(), &mut ground));
        assert_eq!(ground.flags, SETTLEMENT);
        assert!(Paint::Settlement(false).apply(GlobalCell::default(), &mut ground));
        assert_eq!(ground.flags, 0);
    }

    #[test]
    fn shapes_cover_their_cells() {
        assert_eq!(
            square(GlobalCell::new(5, 5), 1),
            vec![GlobalCell::new(5, 5)]
        );
        let three = square(GlobalCell::new(5, 5), 3);
        assert_eq!(three.len(), 9);
        assert!(three.contains(&GlobalCell::new(4, 4)) && three.contains(&GlobalCell::new(6, 6)));
        assert_eq!(square(GlobalCell::new(0, 0), 2).len(), 4);
        assert_eq!(
            rectangle(GlobalCell::new(3, 1), GlobalCell::new(1, 2)).len(),
            6
        );
        let stroke = line(GlobalCell::new(0, 0), GlobalCell::new(5, -2));
        assert_eq!(stroke.first(), Some(&GlobalCell::new(0, 0)));
        assert_eq!(stroke.last(), Some(&GlobalCell::new(5, -2)));
        // Each cell touches the one before.
        for pair in stroke.windows(2) {
            assert!((pair[1].x - pair[0].x).abs() <= 1 && (pair[1].y - pair[0].y).abs() <= 1);
        }
    }

    #[test]
    fn a_fill_spreads_through_cells_of_its_key_alone() {
        // A ring of key 1 around a pond of key 2, in a world of 10 × 10 cells.
        let key = |at: GlobalCell| {
            if !(0..10).contains(&at.x) || !(0..10).contains(&at.y) {
                None
            } else if (3..6).contains(&at.x) && (3..6).contains(&at.y) {
                Some(2)
            } else {
                Some(1)
            }
        };
        let (pond, cut) = fill(GlobalCell::new(4, 4), key, 1000);
        assert_eq!((pond.len(), cut), (9, false));
        let (land, _) = fill(GlobalCell::new(0, 0), key, 1000);
        assert_eq!(land.len(), 91);
        let (some, cut) = fill(GlobalCell::new(0, 0), key, 10);
        assert_eq!((some.len(), cut), (10, true));
        assert!(fill(GlobalCell::new(-1, 0), key, 10).0.is_empty());
    }
}
