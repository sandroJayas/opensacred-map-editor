//! Diagram maps of a region of cells, drawn without the game for those that check their work by
//! looking: seen from straight above, a column of cells to the right and a row down, each cell a
//! square of a colour by what it shows (its tile set's colour, its ground's nature, whether it
//! is blocked, its height, whether it changed), the sectors' borders marked; as a PNG, or as text,
//! a character a cell.

use anyhow::{Result, anyhow, bail};

use crate::coords::GlobalCell;

/// The most cells a side of a region drawn.
pub const MOST_SIDE: i64 = 512;
/// Cells per side of a sector, as a coordinate.
const SECTOR: i64 = 64;

/// A rectangle of cells, its corners included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    pub from: GlobalCell,
    pub to: GlobalCell,
}

impl Region {
    /// The region between two corners, in either order, at most [`MOST_SIDE`] cells a side.
    pub fn new(a: GlobalCell, b: GlobalCell) -> Result<Self> {
        let from = GlobalCell::new(a.x.min(b.x), a.y.min(b.y));
        let to = GlobalCell::new(a.x.max(b.x), a.y.max(b.y));
        let region = Self { from, to };
        let (width, height) = region.size();
        if width > MOST_SIDE || height > MOST_SIDE {
            bail!("a region of {width} x {height} cells: at most {MOST_SIDE} a side");
        }
        Ok(region)
    }

    /// Its columns and rows.
    pub fn size(&self) -> (i64, i64) {
        (self.to.x - self.from.x + 1, self.to.y - self.from.y + 1)
    }

    /// Its cells, row by row.
    pub fn cells(&self) -> impl Iterator<Item = GlobalCell> + '_ {
        (self.from.y..=self.to.y)
            .flat_map(move |y| (self.from.x..=self.to.x).map(move |x| GlobalCell::new(x, y)))
    }
}

/// The region drawn as a PNG, `pixels` a side a cell, each cell of the colour `colour` gives it,
/// the sectors' borders darkened.
pub fn png(region: Region, pixels: u32, colour: impl Fn(GlobalCell) -> [u8; 4]) -> Result<Vec<u8>> {
    let (columns, rows) = region.size();
    let side = i64::from(pixels.clamp(1, 16));
    let (width, height) = (columns * side, rows * side);
    let as_u32 = |v: i64| u32::try_from(v).map_err(|_| anyhow!("an image of {v} pixels"));
    let mut image = vec![0u8; usize::try_from(width * height * 4)?];
    for cell in region.cells() {
        let rgba = colour(cell);
        let (cx, cy) = (cell.x - region.from.x, cell.y - region.from.y);
        for dy in 0..side {
            for dx in 0..side {
                let border = (dx == 0 && cell.x.rem_euclid(SECTOR) == 0)
                    || (dy == 0 && cell.y.rem_euclid(SECTOR) == 0);
                let mut pixel = rgba;
                if border {
                    pixel = [255, 220, 40, 255];
                }
                let at = usize::try_from(((cy * side + dy) * width + cx * side + dx) * 4)?;
                image[at..at + 4].copy_from_slice(&pixel);
            }
        }
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, as_u32(width)?, as_u32(height)?);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&image)?;
    }
    Ok(out)
}

/// The region as text: a header that tells its corners, then a line a row, its number first and
/// a character a cell, as `symbol` gives it.
pub fn text(region: Region, symbol: impl Fn(GlobalCell) -> char) -> String {
    let (columns, rows) = region.size();
    let mut out = format!(
        "cells {},{} to {},{}: {columns} columns (x, to the right) by {rows} rows (y, down); \
         a character a cell, a line a row, the row's y first\n",
        region.from.x, region.from.y, region.to.x, region.to.y
    );
    for y in region.from.y..=region.to.y {
        out.push_str(&format!("{y:>6} "));
        for x in region.from.x..=region.to.x {
            out.push(symbol(GlobalCell::new(x, y)));
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_region_draws_a_square_a_cell_with_the_sectors_borders() {
        let region = Region::new(GlobalCell::new(66, 2), GlobalCell::new(62, 0)).unwrap();
        assert_eq!(region.size(), (5, 3));
        let bytes = png(region, 2, |cell| [u8::try_from(cell.x).unwrap(), 0, 0, 255]).unwrap();
        let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut pixels).unwrap();
        let (width, height) = (reader.info().width, reader.info().height);
        assert_eq!((width, height), (10, 6));
        let at = |x: usize, y: usize| &pixels[(y * 10 + x) * 4..(y * 10 + x) * 4 + 4];
        // Cell 62, then the border of sector 1 at its column 64's left edge.
        assert_eq!(at(1, 3), &[62, 0, 0, 255]);
        assert_eq!(at(4, 3), &[255, 220, 40, 255]);
        assert_eq!(at(5, 3), &[64, 0, 0, 255]);
        assert!(Region::new(GlobalCell::new(0, 0), GlobalCell::new(600, 0)).is_err());
    }

    #[test]
    fn a_region_as_text_is_a_line_a_row() {
        let region = Region::new(GlobalCell::new(0, 10), GlobalCell::new(3, 11)).unwrap();
        let drawn = text(region, |cell| if cell.x == cell.y - 10 { '#' } else { '.' });
        let lines: Vec<&str> = drawn.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1], "    10 #...");
        assert_eq!(lines[2], "    11 .#..");
    }
}
