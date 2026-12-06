//! The tile sets that the world's ground is painted with, mined from its sectors: each sheet's
//! use as a cell's ground tile and as an overlay, the nature of the cells it grounds, and the
//! diamond it shows on each cell of a 4 × 4 block of the world; and the masks that cut its blends.
//!
//! A sheet of the ground holds 18 diamonds (OpenSacred's docs/02 §5.4), and the original's maps lay 16 of them
//! out over every aligned 4 × 4 block of cells, a diamond by the cell's column and row modulo 4:
//! that rule gives the tile of 86 % of the world's 24.8 million cells, and of 99 % of those of the
//! commonest sheets (a scan of the converted world of 2026-11-29); the rest are sheets of single
//! pieces (a road's edge, a wall's foot) whose diamonds a map picks one by one. A blend is an
//! overlay of a tile through a mask, a diamond of one of the 39 sheets of masks; an overlay without
//! a mask is a decal, drawn through its own alpha.

use std::collections::HashMap;

use opensacred_data::world::{DIAMONDS, Sector};
use serde::{Deserialize, Serialize};

use crate::coords::GlobalCell;

/// The catalog's layout; a cached catalog of another is mined again.
pub const VERSION: u32 = 2;
/// The side of the block of cells that a sheet's pattern covers.
pub const PERIOD: i64 = 4;
/// The natures of the cells under a liquid (`WATERA`, `WATERB`), which only the water's tools
/// change.
pub const LIQUIDS: [u8; 2] = [9, 10];

/// Diamonds per sheet, as an index.
const PER_SHEET: usize = 18;
/// The cells of a pattern's block.
const BLOCK: usize = 16;

/// How the world uses a sheet of tiles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SheetUse {
    pub sheet: u32,
    /// The cells whose ground tile is of the sheet.
    pub ground: u64,
    /// The overlays drawn with a tile of the sheet through a mask.
    pub blended: u64,
    /// The overlays drawn with a tile of the sheet without a mask.
    pub decal: u64,
    /// The commonest nature of the cells it grounds that is not a liquid's, else the commonest.
    pub nature: u8,
    /// The diamond it shows on the cell of column `x` and row `y`: entry `(y % 4) · 4 + x % 4`.
    pub pattern: [u8; BLOCK],
    /// The average colour of the diamonds it lays (`describe`), once worked out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colour: Option<[u8; 3]>,
}

impl SheetUse {
    /// The tile it shows on `cell`.
    pub fn tile_at(&self, cell: GlobalCell) -> u32 {
        Art::of(self).tile_at(cell)
    }

    /// What it is most used as.
    pub fn kind(&self) -> Kind {
        if self.ground >= self.blended.max(self.decal) {
            Kind::Ground
        } else if self.decal > self.blended {
            Kind::Decal
        } else {
            Kind::Blend
        }
    }
}

/// What a sheet is most used as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ground,
    Blend,
    Decal,
}

/// How often the world cuts a blend by a mask.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaskUse {
    pub mask: u32,
    pub uses: u64,
}

/// The tile sets and the masks of the world.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    pub version: u32,
    /// The converter's version of the assets it was mined from.
    pub assets_version: String,
    /// The sheets that the world uses, by their numbers.
    pub sheets: Vec<SheetUse>,
    /// The masks, the most used first.
    pub masks: Vec<MaskUse>,
}

impl Catalog {
    /// How the world uses sheet `sheet`, if it does.
    pub fn sheet(&self, sheet: u32) -> Option<&SheetUse> {
        self.sheets
            .binary_search_by_key(&sheet, |s| s.sheet)
            .ok()
            .and_then(|i| self.sheets.get(i))
    }

    /// The sheets most used as the cells' ground, of nature `nature` if one is given, the most
    /// used first.
    pub fn grounds(&self, nature: Option<u8>) -> Vec<&SheetUse> {
        let mut found: Vec<&SheetUse> = self
            .sheets
            .iter()
            .filter(|s| s.kind() == Kind::Ground && nature.is_none_or(|n| s.nature == n))
            .collect();
        found.sort_by_key(|s| std::cmp::Reverse(s.ground));
        found
    }

    /// The sheets most used as blends or decals, the most used first.
    pub fn overlays(&self, kind: Kind) -> Vec<&SheetUse> {
        let mut found: Vec<&SheetUse> = self.sheets.iter().filter(|s| s.kind() == kind).collect();
        found.sort_by_key(|s| std::cmp::Reverse(s.blended + s.decal));
        found
    }

    /// The natures that some ground sheet has, in order.
    pub fn natures(&self) -> Vec<u8> {
        let mut natures: Vec<u8> = self
            .sheets
            .iter()
            .filter(|s| s.kind() == Kind::Ground)
            .map(|s| s.nature)
            .collect();
        natures.sort_unstable();
        natures.dedup();
        natures
    }
}

/// What a brush lays: the tiles of a sheet by its pattern, or one tile on every cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Art {
    pub sheet: u32,
    pub pattern: [u8; BLOCK],
}

impl Art {
    /// A sheet's tiles as the world lays them.
    pub fn of(sheet: &SheetUse) -> Self {
        Self {
            sheet: sheet.sheet,
            pattern: sheet.pattern,
        }
    }

    /// One tile on every cell.
    pub fn exact(tile: u32) -> Self {
        let diamond = u8::try_from(tile % DIAMONDS).unwrap_or(0);
        Self {
            sheet: tile / DIAMONDS,
            pattern: [diamond; BLOCK],
        }
    }

    /// Whether it lays one tile alone.
    pub fn single(&self) -> Option<u32> {
        let first = self.pattern[0];
        self.pattern
            .iter()
            .all(|&d| d == first)
            .then(|| self.sheet * DIAMONDS + u32::from(first))
    }

    /// The tile it lays on `cell`.
    pub fn tile_at(&self, cell: GlobalCell) -> u32 {
        let x = usize::try_from(cell.x.rem_euclid(PERIOD)).unwrap_or(0);
        let y = usize::try_from(cell.y.rem_euclid(PERIOD)).unwrap_or(0);
        let block = usize::try_from(PERIOD).unwrap_or(4);
        self.sheet * DIAMONDS + u32::from(self.pattern[y * block + x])
    }
}

/// The catalog's file in a project's cache.
pub const CACHE_FILE: &str = "tiles.ron";

/// The catalog cached in the directory `cache` for assets of `version`, if one is.
pub fn cached(cache: &std::path::Path, version: &str) -> Option<Catalog> {
    let text = std::fs::read_to_string(cache.join(CACHE_FILE)).ok()?;
    let catalog: Catalog = ron::from_str(&text).ok()?;
    (catalog.version == VERSION && catalog.assets_version == version).then_some(catalog)
}

/// Keeps `catalog` in the directory `cache`.
pub fn keep(cache: &std::path::Path, catalog: &Catalog) -> anyhow::Result<()> {
    let text = ron::to_string(catalog)?;
    crate::project::write_atomic(&cache.join(CACHE_FILE), text.as_bytes())?;
    Ok(())
}

/// The counts of a sheet's uses as the catalog is mined.
struct Counts {
    ground: u64,
    blended: u64,
    decal: u64,
    natures: [u64; 16],
    /// How often each diamond shows on each cell of the block, as a ground tile and as an
    /// overlay.
    as_ground: [[u32; PER_SHEET]; BLOCK],
    as_overlay: [[u32; PER_SHEET]; BLOCK],
}

impl Default for Counts {
    fn default() -> Self {
        Self {
            ground: 0,
            blended: 0,
            decal: 0,
            natures: [0; 16],
            as_ground: [[0; PER_SHEET]; BLOCK],
            as_overlay: [[0; PER_SHEET]; BLOCK],
        }
    }
}

/// The most frequent of `counts`' indices, the first of a tie; none where all are 0.
fn most<T: Copy + Ord + Default>(counts: &[T]) -> Option<usize> {
    let (index, &count) = counts
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(&a.0)))?;
    (count > T::default()).then_some(index)
}

impl Counts {
    fn finish(&self, sheet: u32) -> SheetUse {
        let solid = self
            .natures
            .iter()
            .enumerate()
            .map(|(n, &count)| {
                let liquid = LIQUIDS.iter().any(|&l| usize::from(l) == n);
                if liquid { 0 } else { count }
            })
            .collect::<Vec<_>>();
        let nature = most(&solid).or_else(|| most(&self.natures)).unwrap_or(0);
        let classes = if self.ground > 0 {
            &self.as_ground
        } else {
            &self.as_overlay
        };
        let mut overall = [0u64; PER_SHEET];
        for class in classes {
            for (d, &count) in class.iter().enumerate() {
                overall[d] += u64::from(count);
            }
        }
        let common = most(&overall).unwrap_or(0);
        let pattern =
            classes.map(|class| u8::try_from(most(&class).unwrap_or(common)).unwrap_or(0));
        SheetUse {
            sheet,
            ground: self.ground,
            blended: self.blended,
            decal: self.decal,
            nature: u8::try_from(nature).unwrap_or(0),
            pattern,
            colour: None,
        }
    }
}

/// The class of a cell in its block, and the diamond of a tile, as indices.
fn class_of(cell: GlobalCell) -> usize {
    let x = cell.x.rem_euclid(PERIOD);
    let y = cell.y.rem_euclid(PERIOD);
    usize::try_from(y * PERIOD + x).unwrap_or(0)
}

fn diamond_of(tile: u32) -> usize {
    usize::try_from(tile % DIAMONDS).unwrap_or(0)
}

/// Mines a catalog from sectors given one by one.
#[derive(Default)]
pub struct Miner {
    sheets: HashMap<u32, Counts>,
    masks: HashMap<u32, u64>,
}

impl Miner {
    /// Counts the uses of the sector's cells.
    pub fn add(&mut self, sector: &Sector) {
        let origin = GlobalCell::middle_of((sector.x, sector.y));
        let side = i64::try_from(opensacred_data::world::SIDE).unwrap_or(64);
        let corner = (origin.x - side / 2, origin.y - side / 2);
        for (i, cell) in sector.cells.iter().enumerate() {
            let i = i64::try_from(i).unwrap_or(0);
            let at = GlobalCell::new(corner.0 + i % side, corner.1 + i / side);
            let class = class_of(at);
            let counts = self.sheets.entry(cell.tile / DIAMONDS).or_default();
            counts.ground += 1;
            counts.natures[usize::from(cell.ground >> 4)] += 1;
            counts.as_ground[class][diamond_of(cell.tile)] += 1;
            for overlay in &cell.overlays {
                let counts = self.sheets.entry(overlay.art / DIAMONDS).or_default();
                match overlay.mask {
                    Some(mask) => {
                        counts.blended += 1;
                        *self.masks.entry(mask).or_default() += 1;
                    }
                    None => counts.decal += 1,
                }
                counts.as_overlay[class][diamond_of(overlay.art)] += 1;
            }
        }
    }

    /// The catalog of the sectors added.
    pub fn finish(self, assets_version: &str) -> Catalog {
        let mut sheets: Vec<SheetUse> = self
            .sheets
            .iter()
            .map(|(&sheet, counts)| counts.finish(sheet))
            .collect();
        sheets.sort_unstable_by_key(|s| s.sheet);
        let mut masks: Vec<MaskUse> = self
            .masks
            .into_iter()
            .map(|(mask, uses)| MaskUse { mask, uses })
            .collect();
        masks.sort_unstable_by_key(|m| (std::cmp::Reverse(m.uses), m.mask));
        Catalog {
            version: VERSION,
            assets_version: assets_version.to_owned(),
            sheets,
            masks,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use opensacred_data::world::{Cell, Overlay};

    use super::*;

    pub(crate) fn cell(tile: u32, ground: u8) -> Cell {
        Cell {
            tile,
            overlays: Vec::new(),
            heights: [0; 4],
            light: [255; 4],
            heights2: [0; 4],
            offsets: [0; 2],
            flags: 0,
            ground,
        }
    }

    fn sector(x: u32, y: u32, cells: Vec<Cell>) -> Sector {
        Sector {
            x,
            y,
            id: 0,
            liquids: [0; 2],
            cells,
            statics: Vec::new(),
            layers: Vec::new(),
            buildings: Vec::new(),
        }
    }

    #[test]
    fn a_sheets_pattern_is_learnt_from_its_cells_by_their_place_in_a_block() {
        // Sheet 5 laid by a pattern of diamond (x + 4 y) % 16, one cell in 16 of grass painted
        // with diamond 17 instead; and its cells of water.
        let mut cells = Vec::new();
        for i in 0..4096u32 {
            let (x, y) = (i % 64, i / 64);
            let mut diamond = (x % 4 + 4 * (y % 4)) % 16;
            if i % 97 == 0 {
                diamond = 17;
            }
            let nature = if y < 40 { 0x90 } else { 0x40 };
            cells.push(cell(5 * DIAMONDS + diamond, nature));
        }
        cells[0].overlays.push(Overlay {
            art: 7 * DIAMONDS + 3,
            mask: Some(60 * DIAMONDS + 1),
        });
        cells[1].overlays.push(Overlay {
            art: 8 * DIAMONDS,
            mask: None,
        });
        let mut miner = Miner::default();
        miner.add(&sector(1, 2, cells));
        let catalog = miner.finish("1.0");
        let five = catalog.sheet(5).unwrap();
        assert_eq!(five.ground, 4096);
        let expected: Vec<u8> = (0..16).collect();
        assert_eq!(five.pattern.to_vec(), expected);
        // Grass, not the liquid that most of its cells are.
        assert_eq!(five.nature, 4);
        assert_eq!(five.kind(), Kind::Ground);
        // A cell of the world far off takes the same diamond as one of its class.
        assert_eq!(
            five.tile_at(GlobalCell::new(4 * 1000 + 2, 4 * 7 + 3)),
            5 * DIAMONDS + 14
        );
        assert_eq!(catalog.sheet(7).unwrap().kind(), Kind::Blend);
        assert_eq!(catalog.sheet(8).unwrap().kind(), Kind::Decal);
        // The overlay's sheet, seen on one cell, lays its diamond on all.
        assert_eq!(catalog.sheet(7).unwrap().pattern, [3; 16]);
        assert_eq!(
            catalog.masks,
            vec![MaskUse {
                mask: 60 * DIAMONDS + 1,
                uses: 1
            }]
        );
        assert_eq!(catalog.grounds(Some(4)).len(), 1);
        assert!(catalog.grounds(Some(3)).is_empty());
        assert_eq!(catalog.natures(), vec![4]);
        assert!(catalog.sheet(6).is_none());
    }

    #[test]
    fn an_exact_art_lays_its_tile_everywhere() {
        let art = Art::exact(5 * DIAMONDS + 11);
        assert_eq!(art.single(), Some(5 * DIAMONDS + 11));
        for cell in [
            GlobalCell::new(0, 0),
            GlobalCell::new(-3, 7),
            GlobalCell::new(6401, 9),
        ] {
            assert_eq!(art.tile_at(cell), 5 * DIAMONDS + 11);
        }
        let mut patterned = art;
        patterned.pattern[3] = 2;
        assert_eq!(patterned.single(), None);
        assert_eq!(patterned.tile_at(GlobalCell::new(7, 4)), 5 * DIAMONDS + 2);
    }
}
