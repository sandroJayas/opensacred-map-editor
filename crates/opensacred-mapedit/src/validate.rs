//! The checks a sector passes before the editor writes it: what the game's loading and drawing
//! would refuse or misread (a cell's count, a liquid material the original's table lacks, a tile
//! of a sheet the world lacks, an object of a cell outside the sector or out of its cells' order,
//! a building's floor that names no layer), and that it reads back as written.

use anyhow::{Result, bail};
use opensacred_data::world::{DIAMONDS, SIDE, Sector};

use crate::relief::MATERIALS;

/// The problems of `sector` for a world of `sheets` tile sheets, none if it may be written.
pub fn sector(sector: &Sector, sheets: usize) -> Vec<String> {
    let mut problems = Vec::new();
    for (slot, &material) in sector.liquids.iter().enumerate() {
        if usize::from(material) >= MATERIALS.len() {
            problems.push(format!(
                "liquid {slot}: material {material}, of {} the game has",
                MATERIALS.len()
            ));
        }
    }
    if sector.cells.len() != SIDE * SIDE {
        problems.push(format!(
            "{} cells instead of {}",
            sector.cells.len(),
            SIDE * SIDE
        ));
    }
    let sheet_ok = |tile: u32| usize::try_from(tile / DIAMONDS).is_ok_and(|s| s < sheets);
    for (i, cell) in sector.cells.iter().enumerate() {
        let tiles = std::iter::once(cell.tile).chain(
            cell.overlays
                .iter()
                .flat_map(|o| std::iter::once(o.art).chain(o.mask)),
        );
        for tile in tiles {
            if !sheet_ok(tile) {
                problems.push(format!(
                    "cell {}: a tile of sheet {}, which the world lacks",
                    i,
                    tile / DIAMONDS
                ));
            }
        }
    }
    let cells = SIDE * SIDE;
    for (i, object) in sector.statics.iter().enumerate() {
        if usize::from(object.cell) >= cells {
            problems.push(format!(
                "object {i}: cell {} outside the sector",
                object.cell
            ));
        }
    }
    // The objects lie cell by cell, as the cells' chains held them (OpenSacred's docs/02 §5.5).
    if let Some(i) = sector
        .statics
        .windows(2)
        .position(|pair| pair[1].cell < pair[0].cell)
    {
        problems.push(format!(
            "object {}: of cell {} after one of cell {}, out of the cells' order",
            i + 1,
            sector.statics[i + 1].cell,
            sector.statics[i].cell
        ));
    }
    for building in &sector.buildings {
        if usize::from(building.cell) >= cells {
            problems.push(format!(
                "a building's anchor {} outside the sector",
                building.cell
            ));
        }
        for &floor in &building.floors {
            if floor == 0 || usize::from(floor) > sector.layers.len() {
                problems.push(format!(
                    "the building at cell {}: floor layer {floor} of {}",
                    building.cell,
                    sector.layers.len()
                ));
            }
        }
    }
    // A long list says enough in its first lines.
    if problems.len() > 5 {
        let more = problems.len() - 5;
        problems.truncate(5);
        problems.push(format!("and {more} more"));
    }
    problems
}

/// The sector's file, checked to read back as the sector.
pub fn encoded(sector: &Sector) -> Result<Vec<u8>> {
    let bytes = sector.encode()?;
    let read = Sector::decode(&bytes)?;
    if read != *sector {
        bail!("it does not read back as written");
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use opensacred_data::world::{Building, Overlay};

    use super::*;
    use crate::doc::tests::sector as made;

    #[test]
    fn a_sound_sector_passes_and_a_broken_one_is_told() {
        let mut sound = made(1, 1);
        assert!(sector(&sound, 1).is_empty());
        assert_eq!(Sector::decode(&encoded(&sound).unwrap()).unwrap(), sound);
        sound.cells[3].overlays.push(Overlay {
            art: 0,
            mask: Some(DIAMONDS * 4),
        });
        sound.buildings.push(Building {
            cell: 10,
            floors: vec![1],
            heights: vec![0],
            open: false,
        });
        let told = sector(&sound, 2);
        assert_eq!(told.len(), 2, "{told:?}");
        assert!(told[0].contains("sheet 4"));
        assert!(told[1].contains("floor layer 1 of 0"));
        sound.cells.pop();
        assert!(sector(&sound, 5)[0].contains("4095 cells"));
        let mut disordered = made(1, 1);
        let object = |cell: u16| opensacred_data::world::StaticObject {
            cell,
            kind: 1,
            flags: 0,
            x: 0,
            y: 0,
            record: 0,
            type_flags: 0,
            mask: 1,
            sprite: 1,
            miniature: None,
            shadow: None,
            floor: None,
            children: Vec::new(),
        };
        disordered.statics = vec![object(5), object(5), object(9), object(3)];
        let told = sector(&disordered, 20);
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].contains("object 3: of cell 3 after one of cell 9"));
    }

    /// Every sector of the converted world passes, so that a sector the editor opens and writes
    /// unchanged is never refused (`OPENSACRED_ASSETS`, the assets' directory).
    #[test]
    #[ignore = "needs the converted assets"]
    fn every_sector_of_the_world_passes() {
        let assets = std::path::PathBuf::from(
            std::env::var("OPENSACRED_ASSETS").expect("OPENSACRED_ASSETS names the assets"),
        );
        let zip = opensacred_data::archive::Archive::open(&assets.join("world.zip")).unwrap();
        let world: opensacred_data::world::World =
            ron::de::from_bytes(&zip.read("world/world.ron").unwrap().unwrap()).unwrap();
        let mut checked = 0;
        for entry in &world.sectors {
            let name = format!("world/{}", entry.file);
            let read = Sector::decode(&zip.read(&name).unwrap().unwrap()).unwrap();
            let problems = sector(&read, world.sheets.len());
            assert!(problems.is_empty(), "{name}: {problems:?}");
            checked += 1;
        }
        assert_eq!(checked, 6050);
    }
}
