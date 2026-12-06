//! The world's coordinates (OpenSacred's docs/02 §5): a grid of 100 × 100 sectors of 64 × 64 cells, and a
//! cell's global column and row, by which the editor's tools cross sector borders.

use opensacred_data::world::SIDE;

/// Sectors per side of the world's grid.
pub const GRID: u32 = 100;

/// Cells per side of a sector, as a cell's coordinate.
#[expect(clippy::cast_possible_wrap, reason = "64 cells a side")]
const SECTOR: i64 = SIDE as i64;
/// Cells per side of a sector, as a screen's measure.
#[expect(clippy::cast_possible_truncation, reason = "64 cells a side")]
const ACROSS: u32 = SIDE as u32;

/// A cell of the world by its global column and row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GlobalCell {
    pub x: i64,
    pub y: i64,
}

impl GlobalCell {
    /// The cell in column `x` and row `y` of the world.
    pub fn new(x: i64, y: i64) -> Self {
        Self { x, y }
    }

    /// The sector that holds it, none outside the grid.
    pub fn sector(self) -> Option<(u32, u32)> {
        let of = |v: i64| {
            u32::try_from(v.div_euclid(SECTOR))
                .ok()
                .filter(|&s| s < GRID)
        };
        Some((of(self.x)?, of(self.y)?))
    }

    /// Its index among its sector's cells, row by row.
    pub fn index(self) -> usize {
        let column = self.x.rem_euclid(SECTOR);
        let row = self.y.rem_euclid(SECTOR);
        usize::try_from(row * SECTOR + column).unwrap_or(0)
    }

    /// The cell at the middle of sector `(x, y)`.
    pub fn middle_of((x, y): (u32, u32)) -> Self {
        Self::new(
            i64::from(x) * SECTOR + SECTOR / 2,
            i64::from(y) * SECTOR + SECTOR / 2,
        )
    }
}

/// Where the corner of the global cell `(x, y)` shows on the original's screen at zoom 1, in
/// pixels right and down from the world's corner: `48 (x − y)`, `24 (x + y)`.
pub fn to_screen((x, y): (f64, f64)) -> (f64, f64) {
    (48.0 * (x - y), 24.0 * (x + y))
}

/// The cell, as fractions of cells, whose corner shows at the screen's point `(x, y)` on flat
/// ground: [`to_screen`]'s inverse.
pub fn from_screen((x, y): (f64, f64)) -> (f64, f64) {
    ((x / 48.0 + y / 24.0) / 2.0, (y / 24.0 - x / 48.0) / 2.0)
}

/// The sector under the screen's point `(x, y)` on flat ground, none outside the grid.
pub fn sector_at_screen(at: (f64, f64)) -> Option<(u32, u32)> {
    let (x, y) = from_screen(at);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a cell of the world, floored"
    )]
    let cell = GlobalCell::new(x.floor() as i64, y.floor() as i64);
    cell.sector()
}

/// The corners of the cell `cell`'s diamond on the screen at zoom 1, raised by its corners'
/// `heights` in pixels: left, top, right and bottom, the order of a sector's cell
/// (`opensacred_data::world::Cell::heights`).
pub fn diamond(cell: GlobalCell, heights: [i8; 4]) -> [(f64, f64); 4] {
    #[expect(clippy::cast_precision_loss, reason = "a cell of the world")]
    let (x, y) = to_screen((cell.x as f64, cell.y as f64));
    let [left, top, right, bottom] = heights.map(f64::from);
    [
        (x - 48.0, y + 24.0 - left),
        (x, y - top),
        (x + 48.0, y + 24.0 - right),
        (x, y + 48.0 - bottom),
    ]
}

/// Whether the point `at` lies in the triangle `a`, `b`, `c`, its edges in.
fn in_triangle(at: (f64, f64), a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> bool {
    let side =
        |p: (f64, f64), q: (f64, f64)| (q.0 - p.0) * (at.1 - p.1) - (q.1 - p.1) * (at.0 - p.0);
    let (d1, d2, d3) = (side(a, b), side(b, c), side(c, a));
    let negative = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let positive = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(negative && positive)
}

/// The cell whose drawn diamond holds the screen's point `at` at zoom 1, the frontmost where
/// raised or lowered cells overlap; `heights` gives a cell's corner heights, none for a cell not
/// loaded. A cell's height moves it up or down the screen by at most 128 pixels, some five rows
/// of the diamonds, so the cells within six rows of the flat ground's are tried, the nearest the
/// viewer first.
pub fn pick_cell(
    at: (f64, f64),
    heights: impl Fn(GlobalCell) -> Option<[i8; 4]>,
) -> Option<GlobalCell> {
    let (x, y) = from_screen(at);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a diagonal of the world's cells, floored"
    )]
    let (down, across) = ((x + y).floor() as i64, (x - y).floor() as i64);
    for diagonal in (down - 6..=down + 6).rev() {
        for column_less_row in across - 1..=across + 1 {
            if (diagonal + column_less_row).rem_euclid(2) != 0 {
                continue;
            }
            let cell = GlobalCell::new(
                (diagonal + column_less_row) / 2,
                (diagonal - column_less_row) / 2,
            );
            let Some(raised) = heights(cell) else {
                continue;
            };
            let [left, top, right, bottom] = diamond(cell, raised);
            if in_triangle(at, left, top, right) || in_triangle(at, left, right, bottom) {
                return Some(cell);
            }
        }
    }
    None
}

/// Whether what the sector `at` draws meets the rectangle of `half` pixels about the screen's
/// point `centre`: its cells' diamond, and as far past it as `reach` says, up, down, left and
/// right.
fn shows(at: (u32, u32), reach: [u16; 4], centre: (f64, f64), half: (f64, f64)) -> bool {
    let side = f64::from(ACROSS);
    let (x, y) = (f64::from(at.0) * side, f64::from(at.1) * side);
    let diamond = [(x, y), (x + side, y), (x + side, y + side), (x, y + side)].map(to_screen);
    let [up, down, left, right] = reach.map(f64::from);
    // The view grown by what the sector draws past its diamond, the other way about.
    let rectangle = [
        (centre.0 - half.0 - right, centre.1 - half.1 - down),
        (centre.0 + half.0 + left, centre.1 - half.1 - down),
        (centre.0 + half.0 + left, centre.1 + half.1 + up),
        (centre.0 - half.0 - right, centre.1 + half.1 + up),
    ];
    let span = |points: &[(f64, f64)], (ax, ay): (f64, f64)| {
        points
            .iter()
            .map(|(x, y)| x * ax + y * ay)
            .fold((f64::MAX, f64::MIN), |(low, high), v| {
                (low.min(v), high.max(v))
            })
    };
    // The two shapes are apart only along one of their edges' normals.
    [(1.0, 0.0), (0.0, 1.0), (1.0, 2.0), (1.0, -2.0)]
        .into_iter()
        .all(|axis| {
            let (low, high) = span(&diamond, axis);
            let (seen_low, seen_high) = span(&rectangle, axis);
            low <= seen_high && seen_low <= high
        })
}

/// The sectors that a view of `half` pixels about the screen's point `centre` shows, the nearest
/// its middle first: those for which `reach` tells how far they draw past their cells, none for
/// a place of the grid without a sector.
pub fn sectors_in_view(
    centre: (f64, f64),
    half: (f64, f64),
    reach: impl Fn((u32, u32)) -> Option<[u16; 4]>,
) -> Vec<(u32, u32)> {
    let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
        .map(|(x, y)| from_screen((centre.0 + x * half.0, centre.1 + y * half.1)));
    let side = f64::from(ACROSS);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a sector of the grid, held within it"
    )]
    let sector = |cell: f64| (cell / side).floor().clamp(0.0, f64::from(GRID - 1)) as u32;
    let bounds = |pick: fn(&(f64, f64)) -> f64| {
        corners
            .iter()
            .map(pick)
            .fold((f64::MAX, f64::MIN), |(low, high), v| {
                (low.min(v), high.max(v))
            })
    };
    let (columns, rows) = (bounds(|c| c.0), bounds(|c| c.1));
    // The tallest that a sector draws is some 2,000 pixels, a sector and more.
    let around = 2;
    let mut found: Vec<((u32, u32), f64)> = Vec::new();
    for x in sector(columns.0).saturating_sub(around)..=(sector(columns.1) + around).min(GRID - 1) {
        for y in sector(rows.0).saturating_sub(around)..=(sector(rows.1) + around).min(GRID - 1) {
            let at = (x, y);
            let Some(reach) = reach(at) else {
                continue;
            };
            if shows(at, reach, centre, half) {
                let middle = GlobalCell::middle_of(at);
                #[expect(clippy::cast_precision_loss, reason = "a cell of the world")]
                let (mx, my) = to_screen((middle.x as f64, middle.y as f64));
                // Upright distances count double, the diamonds half as high as wide.
                let away = (mx - centre.0).hypot(2.0 * (my - centre.1));
                found.push((at, away));
            }
        }
    }
    found.sort_by(|a, b| a.1.total_cmp(&b.1));
    found.into_iter().map(|(at, _)| at).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_point_goes_back_to_its_cell() {
        let (x, y) = to_screen((3265.5, 2718.25));
        let (cx, cy) = from_screen((x, y));
        assert!((cx - 3265.5).abs() < 1e-9 && (cy - 2718.25).abs() < 1e-9);
        assert_eq!(sector_at_screen((x, y)), Some((51, 42)));
    }

    /// The point at the middle of the cell `cell`'s flat diamond.
    fn middle(cell: GlobalCell) -> (f64, f64) {
        let (x, y) = to_screen((cell.x as f64 + 0.5, cell.y as f64 + 0.5));
        (x, y)
    }

    #[test]
    fn a_point_on_flat_ground_picks_its_cell() {
        let flat = |_| Some([0; 4]);
        for cell in [GlobalCell::new(3265, 2718), GlobalCell::new(0, 5)] {
            assert_eq!(pick_cell(middle(cell), flat), Some(cell));
        }
        // Just inside the top corner and the right corner.
        let cell = GlobalCell::new(10, 20);
        let (x, y) = to_screen((10.0, 20.0));
        assert_eq!(pick_cell((x, y + 1.0), flat), Some(cell));
        assert_eq!(pick_cell((x + 47.0, y + 24.0), flat), Some(cell));
        assert_eq!(pick_cell(middle(cell), |_| None), None);
    }

    #[test]
    fn a_raised_cell_in_front_covers_those_behind_it() {
        let behind = GlobalCell::new(10, 20);
        // Two rows nearer the viewer, raised by 50 pixels, which is two rows up the screen.
        let front = GlobalCell::new(11, 21);
        let heights = |cell: GlobalCell| Some(if cell == front { [50; 4] } else { [0; 4] });
        assert_eq!(pick_cell(middle(behind), heights), Some(front));
        // Where it stood on flat ground, its neighbours in front show now.
        assert_ne!(pick_cell(middle(front), heights), Some(front));
        // The ground lowered, a cell shows below where it lies.
        let low = |_| Some([-50; 4]);
        let (x, y) = middle(behind);
        assert_eq!(pick_cell((x, y + 50.0), low), Some(behind));
    }

    #[test]
    fn a_cells_diamond_rises_by_its_corners() {
        let [left, top, right, bottom] = diamond(GlobalCell::new(1, 0), [5, 10, -5, 0]);
        assert_eq!(top, (48.0, 14.0));
        assert_eq!(left, (0.0, 43.0));
        assert_eq!(right, (96.0, 53.0));
        assert_eq!(bottom, (48.0, 72.0));
    }

    #[test]
    fn a_view_shows_the_sectors_it_meets_the_nearest_first() {
        let middle = GlobalCell::middle_of((51, 42));
        let centre = to_screen((middle.x as f64, middle.y as f64));
        // A view far within the sector's diamond, which nothing else draws past.
        let flat = |_| Some([0; 4]);
        assert_eq!(
            sectors_in_view(centre, (100.0, 100.0), flat),
            vec![(51, 42)]
        );
        // A wider one takes the neighbours, its own first.
        let wide = sectors_in_view(centre, (4000.0, 2000.0), flat);
        assert_eq!(wide.first(), Some(&(51, 42)));
        assert!(
            wide.contains(&(52, 42)) && wide.contains(&(51, 41)),
            "{wide:?}"
        );
        assert!(!wide.contains(&(56, 42)), "{wide:?}");
    }

    #[test]
    fn a_tall_sector_below_the_view_shows_and_a_missing_one_never() {
        let middle = GlobalCell::middle_of((51, 42));
        let centre = to_screen((middle.x as f64, middle.y as f64));
        // The sector below on the screen, a step along both axes, draws high up.
        let below = (52, 43);
        let tall = sectors_in_view(centre, (100.0, 100.0), |at| {
            Some(if at == below { [2000, 0, 0, 0] } else { [0; 4] })
        });
        assert!(tall.contains(&below), "{tall:?}");
        let none = sectors_in_view(centre, (100.0, 100.0), |_| None);
        assert!(none.is_empty());
    }

    #[test]
    fn a_cell_lies_in_its_sector_at_its_index() {
        let cell = GlobalCell::new(3265, 2718);
        assert_eq!(cell.sector(), Some((51, 42)));
        assert_eq!(cell.index(), 30 * 64 + 1);
        assert_eq!(GlobalCell::new(0, 0).sector(), Some((0, 0)));
        assert_eq!(GlobalCell::new(6399, 6399).index(), 4095);
    }

    #[test]
    fn a_cell_outside_the_grid_has_no_sector() {
        assert_eq!(GlobalCell::new(-1, 0).sector(), None);
        assert_eq!(GlobalCell::new(0, 6400).sector(), None);
    }

    #[test]
    fn a_sectors_middle_is_in_it() {
        assert_eq!(GlobalCell::middle_of((51, 42)), GlobalCell::new(3296, 2720));
        assert_eq!(GlobalCell::middle_of((51, 42)).sector(), Some((51, 42)));
    }
}
