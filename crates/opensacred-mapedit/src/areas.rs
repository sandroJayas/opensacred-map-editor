//! The areas of the world's grid that a map makes and their properties, the entries of the world's
//! index (`opensacred_data::world::SectorEntry`, OpenSacred's docs/02 §5.1): an area's music (a sound id), its
//! region (`area`, which the regions' kills and the overview map follow), whether it is a dungeon
//! (lit by a grey ramp at any hour), its nature (the fliers over the camera and the ambient loop)
//! and its weather.
//!
//! A new area takes the next id after the world's, a file named as the converter names the
//! sectors', the properties and the liquids of an area beside it (or of one named), and ground of
//! one tile set laid by its pattern, flat and fully lit; the corners of its border take the
//! heights and the light of the cells beside them in the areas about it, so that it meets them
//! without a step. The world uses 26 musics, 56 regions and 6 mixes of weather (a scan of the
//! converted world of 2026-12-06); the choices an area may take are those the world's areas have.

use std::collections::{BTreeMap, HashMap};

use opensacred_data::world::{Cell, SIDE, Sector, SectorEntry, SectorWeather, World};

use crate::catalog::Art;
use crate::coords::{GRID, GlobalCell};
use crate::doc::At;
use crate::relief;
use crate::store;

/// Cells per side of a sector, as a coordinate.
const SECTOR: i64 = 64;
/// The light of a new area's cells: full.
const FULL_LIGHT: u8 = 255;

/// The areas about `at`, its sides first, then its corners.
pub fn about(at: At) -> Vec<At> {
    let (x, y) = (i64::from(at.0), i64::from(at.1));
    [
        (-1, 0),
        (0, -1),
        (1, 0),
        (0, 1),
        (-1, -1),
        (1, -1),
        (-1, 1),
        (1, 1),
    ]
    .into_iter()
    .filter_map(|(dx, dy)| {
        let (nx, ny) = (u32::try_from(x + dx).ok()?, u32::try_from(y + dy).ok()?);
        (nx < GRID && ny < GRID).then_some((nx, ny))
    })
    .collect()
}

/// The entry of a new area at `at` of id `id`, its properties those of `like` if given.
pub fn new_entry(at: At, id: u32, like: Option<&SectorEntry>) -> SectorEntry {
    SectorEntry {
        x: at.0,
        y: at.1,
        id,
        file: store::default_file(at),
        music: like.map_or(0, |e| e.music),
        area: like.map_or(0, |e| e.area),
        dungeon: like.is_some_and(|e| e.dungeon),
        weather: like.map_or_else(Vec::new, |e| e.weather.clone()),
        nature: like.map_or(0, |e| e.nature),
        reach: None,
    }
}

/// The next id of a new area: one past the highest of `world`'s.
pub fn next_id(world: &World) -> u32 {
    world.sectors.iter().map(|e| e.id).max().unwrap_or(0) + 1
}

/// A new area's sector at `at` of id `id`: every cell laid with `art`'s tiles, of nature `nature`,
/// flat and fully lit, the liquids `liquids`; each corner of its border at the height, the
/// standing height and the light of the cells beside it that `beside` gives, where it gives one.
pub fn new_sector(
    at: At,
    id: u32,
    art: Art,
    nature: u8,
    liquids: [u8; 2],
    beside: &dyn Fn(GlobalCell) -> Option<Cell>,
) -> Sector {
    let corner = GlobalCell::new(i64::from(at.0) * SECTOR, i64::from(at.1) * SECTOR);
    let inside = |cell: GlobalCell| cell.sector() == Some(at);
    let mut cells = Vec::with_capacity(SIDE * SIDE);
    for row in 0..SECTOR {
        for column in 0..SECTOR {
            let here = GlobalCell::new(corner.x + column, corner.y + row);
            let mut cell = Cell {
                tile: art.tile_at(here),
                overlays: Vec::new(),
                heights: [0; 4],
                light: [FULL_LIGHT; 4],
                heights2: [0; 4],
                offsets: [0; 2],
                flags: 0,
                ground: nature << 4,
            };
            let border = row == 0 || column == 0 || row == SECTOR - 1 || column == SECTOR - 1;
            if border {
                for (place, point) in relief::corners(here).into_iter().enumerate() {
                    let found = point
                        .cells()
                        .into_iter()
                        .filter(|(cell, _)| !inside(*cell))
                        .find_map(|(cell, at)| beside(cell).map(|data| (data, at)));
                    if let Some((data, at)) = found {
                        cell.heights[place] = data.heights[at];
                        cell.heights2[place] = data.heights2[at];
                        cell.light[place] = data.light[at];
                    }
                }
            }
            cells.push(cell);
        }
    }
    Sector {
        x: at.0,
        y: at.1,
        id,
        liquids,
        cells,
        statics: Vec::new(),
        layers: Vec::new(),
        buildings: Vec::new(),
    }
}

/// The tile set and the nature most of `sector`'s cells are laid with, liquids' aside: its
/// commonest ground sheet's tile and nature.
pub fn commonest_ground(sector: &Sector) -> Option<(u32, u8)> {
    let mut counts: HashMap<(u32, u8), usize> = HashMap::new();
    for cell in &sector.cells {
        let nature = cell.ground >> 4;
        if crate::catalog::LIQUIDS.contains(&nature) {
            continue;
        }
        *counts.entry((cell.tile, nature)).or_default() += 1;
    }
    counts
        .into_iter()
        .max_by_key(|&((tile, nature), count)| (count, std::cmp::Reverse((tile, nature))))
        .map(|(key, _)| key)
}

/// A value the areas of the world take, how many take it, and one of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice<T> {
    pub value: T,
    pub uses: usize,
    pub example: At,
}

/// The values the world's areas take: the musics, the regions and the weathers, the most used
/// first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choices {
    pub music: Vec<Choice<u32>>,
    pub regions: Vec<Choice<u8>>,
    pub weathers: Vec<Choice<Vec<SectorWeather>>>,
    pub natures: Vec<Choice<u8>>,
}

/// The values `world`'s areas take, each with its uses and an example.
pub fn choices(world: &World) -> Choices {
    fn tally<T: Ord + Clone>(world: &World, value: impl Fn(&SectorEntry) -> T) -> Vec<Choice<T>> {
        let mut counts: BTreeMap<T, (usize, At)> = BTreeMap::new();
        for entry in &world.sectors {
            let tally = counts
                .entry(value(entry))
                .or_insert((0, (entry.x, entry.y)));
            tally.0 += 1;
        }
        let mut choices: Vec<Choice<T>> = counts
            .into_iter()
            .map(|(value, (uses, example))| Choice {
                value,
                uses,
                example,
            })
            .collect();
        choices.sort_by_key(|c| std::cmp::Reverse(c.uses));
        choices
    }
    let mut weathers: Vec<Choice<Vec<SectorWeather>>> = Vec::new();
    for entry in &world.sectors {
        match weathers.iter_mut().find(|c| c.value == entry.weather) {
            Some(choice) => choice.uses += 1,
            None => weathers.push(Choice {
                value: entry.weather.clone(),
                uses: 1,
                example: (entry.x, entry.y),
            }),
        }
    }
    weathers.sort_by_key(|c| std::cmp::Reverse(c.uses));
    Choices {
        music: tally(world, |e| e.music),
        regions: tally(world, |e| e.area),
        weathers,
        natures: tally(world, |e| e.nature),
    }
}

/// The name of a weather: its kinds, or `none`.
pub fn weather_name(weather: &[SectorWeather]) -> String {
    if weather.is_empty() {
        return "none".to_owned();
    }
    weather
        .iter()
        .map(|w| format!("{:?}", w.kind).to_lowercase())
        .collect::<Vec<_>>()
        .join(" and ")
}

#[cfg(test)]
mod tests {
    use opensacred_data::world::WeatherKind;

    use super::*;
    use crate::doc::tests::sector;

    fn entry(x: u32, y: u32, music: u32, area: u8) -> SectorEntry {
        SectorEntry {
            x,
            y,
            id: x + y * 100 + 1,
            file: store::default_file((x, y)),
            music,
            area,
            dungeon: false,
            weather: Vec::new(),
            nature: 0x40,
            reach: None,
        }
    }

    #[test]
    fn a_new_area_meets_its_neighbours_without_a_step() {
        // The area left of the new one raised 20 at its right edge, lit 175.
        let left = |cell: GlobalCell| {
            (cell.sector() == Some((0, 0))).then(|| {
                let mut data = sector(0, 0).cells[cell.index()].clone();
                data.heights = [5, 5, 20, 20];
                data.heights2 = [1, 1, 4, 4];
                data.light = [255, 255, 175, 175];
                data
            })
        };
        let art = Art::exact(18 * 3 + 2);
        let made = new_sector((1, 0), 99, art, 4, [0, 1], &left);
        assert_eq!((made.x, made.y, made.id), (1, 0, 99));
        assert_eq!(made.cells.len(), 4096);
        assert!(
            made.cells
                .iter()
                .all(|c| c.tile == 18 * 3 + 2 && c.ground == 0x40)
        );
        // Its left column's left and top corners, which the area beside it shares, take its right
        // edge's; the rest are flat and fully lit.
        let first = &made.cells[10 * 64];
        assert_eq!(first.heights, [20, 20, 0, 0]);
        assert_eq!(first.heights2, [4, 4, 0, 0]);
        assert_eq!(first.light, [175, 175, 255, 255]);
        assert_eq!(made.cells[10 * 64 + 5].heights, [0; 4]);
        // No area below or right of it: its other edges stay flat.
        assert_eq!(made.cells[63 * 64 + 63].heights, [0; 4]);
    }

    #[test]
    fn the_world_offers_its_areas_values_and_a_new_entry_takes_its_neighbours() {
        let mut world = World {
            sectors: vec![
                entry(0, 0, 6560, 3),
                entry(1, 0, 6560, 3),
                entry(2, 0, 6510, 7),
            ],
            sheets: Vec::new(),
            atlases: Vec::new(),
            assembled_from: Vec::new(),
        };
        world.sectors[2].weather.push(SectorWeather {
            kind: WeatherKind::Fog,
            off: [1, 2],
            on: [3, 4],
            intensity: [5, 6],
        });
        let choices = choices(&world);
        assert_eq!(choices.music[0].value, 6560);
        assert_eq!(choices.music[0].uses, 2);
        assert_eq!(choices.regions.len(), 2);
        assert_eq!(choices.weathers.len(), 2);
        assert_eq!(weather_name(&choices.weathers[1].value), "fog");
        assert_eq!(next_id(&world), 4);
        let made = new_entry((3, 0), next_id(&world), Some(&world.sectors[2]));
        assert_eq!((made.music, made.area, made.id), (6510, 7, 4));
        assert_eq!(made.file, "sectors/3-0.sector");
        assert_eq!(made.weather.len(), 1);
        assert_eq!(about((0, 0)), vec![(1, 0), (0, 1), (1, 1)]);
        assert_eq!(
            commonest_ground(&sector(0, 0)).map(|(_, nature)| nature),
            Some(4)
        );
    }
}
