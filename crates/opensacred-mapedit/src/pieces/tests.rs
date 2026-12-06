use std::sync::Arc;

use opensacred_data::world::{LayerCell, Sector};

use super::*;
use crate::doc::tests::sector as made;
use crate::objects::tests::catalog;

/// A tree's type, of the objects' tests' catalog.
const TREE: u32 = 8879;

/// An object of `kind` on cell `index` of sector `at`, `offset` from its cell's top corner.
fn object(at: At, index: u16, kind: u32, flags: u32, mask: u8) -> StaticObject {
    let cell = cell_in(at, usize::from(index));
    let (x, y) = corner(cell);
    StaticObject {
        cell: index,
        kind,
        flags,
        x: i32::try_from(x - 100).unwrap(),
        y: i32::try_from(y - 300).unwrap(),
        record: 9,
        type_flags: 0x1_0019,
        mask,
        sprite: 1,
        miniature: None,
        shadow: None,
        floor: None,
        children: Vec::new(),
    }
}

/// Sector `(0, 0)` with a building of 3 × 2 cells anchored on cell 10,10, its floor's layer over
/// them, its anchor's object with a floor attached and a part of its room; a tree on 20,20.
fn world() -> Sector {
    let mut sector = made(0, 0);
    let at = (0, 0);
    for y in 10..12u16 {
        for x in 10..13u16 {
            let cell = &mut sector.cells[usize::from(y * 64 + x)];
            cell.flags = STRUCTURE;
            cell.offsets = [
                i8::try_from(10 - i32::from(x)).unwrap(),
                i8::try_from(10 - i32::from(y)).unwrap(),
            ];
            cell.ground = 0x49;
        }
    }
    sector.layers.push(Layer {
        x: 10,
        y: 10,
        width: 3,
        height: 2,
        cells: vec![
            LayerCell {
                heights2: [0; 4],
                offsets: [0; 2],
                flags: 0,
                ground: 0x40,
            };
            6
        ],
    });
    sector.buildings.push(Building {
        cell: 10 * 64 + 10,
        floors: vec![1],
        heights: vec![0],
        open: false,
    });
    let mut anchor = object(at, 10 * 64 + 10, 5000, 0x10, 1);
    anchor
        .children
        .push(object(at, 10 * 64 + 10, 5001, 0x200, 1));
    sector.statics = vec![
        anchor,
        object(at, 10 * 64 + 11, 5002, 0x8, 2),
        object(at, 20 * 64 + 20, TREE, 0, 1),
    ];
    sector
}

fn base(at: At) -> Option<Arc<Sector>> {
    match at {
        (0, 0) => Some(Arc::new(world())),
        (x, y) if x < 3 && y < 3 => Some(Arc::new(made(x, y))),
        _ => None,
    }
}

fn sector(doc: &Doc, at: At) -> Sector {
    doc.sector(at)
        .map_or_else(|| Sector::clone(&base(at).unwrap()), |s| Sector::clone(s))
}

#[test]
fn a_piece_holds_its_cells_objects_and_the_buildings_whole_in_it() {
    let doc = Doc::default();
    let piece = cut(
        &doc,
        &base,
        GlobalCell::new(25, 25),
        GlobalCell::new(5, 5),
        true,
        true,
    )
    .unwrap();
    assert_eq!(piece.size, [21, 21]);
    assert_eq!(piece.from, [5, 5]);
    assert_eq!(piece.cells_held(), 441);
    assert_eq!(piece.buildings.len(), 1);
    assert_eq!(piece.buildings[0].anchor, [5, 5]);
    assert_eq!(piece.buildings[0].building.floors, [1]);
    assert_eq!((piece.layers[0].x, piece.layers[0].y), (5, 5));
    assert_eq!(piece.objects.len(), 3);
    // Places from their cells' corners.
    assert!(
        piece
            .objects
            .iter()
            .all(|o| (o.object.x, o.object.y) == (-100, -300))
    );
    assert_eq!(piece.objects[0].object.children[0].x, -100);
    // Half a building: its cells are left out, and its objects with them.
    let half = cut(
        &doc,
        &base,
        GlobalCell::new(11, 5),
        GlobalCell::new(25, 25),
        true,
        true,
    )
    .unwrap();
    assert!(half.buildings.is_empty());
    assert_eq!(half.cells_held(), 15 * 21 - 4);
    assert_eq!(half.objects.len(), 1);
    // Without buildings or objects asked for.
    let bare = cut(
        &doc,
        &base,
        GlobalCell::new(5, 5),
        GlobalCell::new(25, 25),
        false,
        false,
    )
    .unwrap();
    assert!(bare.objects.is_empty() && bare.buildings.is_empty());
    assert_eq!(bare.cells_held(), 441 - 6);
    assert!(
        cut(
            &doc,
            &base,
            GlobalCell::new(0, 0),
            GlobalCell::new(300, 3),
            true,
            true
        )
        .is_err()
    );
}

#[test]
fn a_paste_lays_a_building_whole_in_another_area_and_undoes_whole() {
    let catalog = catalog();
    let mut doc = Doc::default();
    let piece = cut(
        &doc,
        &base,
        GlobalCell::new(5, 5),
        GlobalCell::new(25, 25),
        true,
        true,
    )
    .unwrap();
    doc.begin_as("region_copy", "agent").unwrap();
    let mut done = Pasted::default();
    let at = GlobalCell::new(64 + 2, 3);
    paste(
        &mut doc,
        &base,
        &catalog,
        &piece,
        at,
        Parts::default(),
        &mut done,
    )
    .unwrap();
    doc.end().unwrap();
    assert_eq!((done.cells, done.objects, done.buildings), (441, 3, 1));
    let there = sector(&doc, (1, 0));
    // The building's record, its floor's layer and its cells, in the new area.
    let anchor = 8 * 64 + 7;
    assert_eq!(there.buildings.len(), 1);
    assert_eq!(there.buildings[0].cell, anchor);
    assert_eq!(there.buildings[0].floors, [1]);
    assert_eq!((there.layers[0].x, there.layers[0].y), (64 + 7, 8));
    let cell = &there.cells[usize::from(anchor) + 1];
    assert_eq!((cell.flags, cell.offsets), (STRUCTURE, [-1, 0]));
    // Its objects at their places from the new cells, in the cells' order.
    let list = &there.statics;
    assert_eq!(list.len(), 3);
    assert!(list.windows(2).all(|w| w[0].cell <= w[1].cell));
    let (x, y) = corner(GlobalCell::new(64 + 7, 8));
    assert_eq!(
        (i64::from(list[0].x), i64::from(list[0].y)),
        (x - 100, y - 300)
    );
    assert_eq!(list[0].children.len(), 1);
    assert_eq!(list[0].record, 9);
    // A paste over a building's cells, or one that would cut a building across a border, is
    // refused, and changes nothing.
    doc.begin_as("region_copy", "agent").unwrap();
    let mut refused = Pasted::default();
    let over = paste(
        &mut doc,
        &base,
        &catalog,
        &piece,
        GlobalCell::new(5, 5),
        Parts::default(),
        &mut refused,
    )
    .unwrap_err();
    assert!(over.contains("building"), "{over}");
    let across = paste(
        &mut doc,
        &base,
        &catalog,
        &piece,
        GlobalCell::new(64 - 6, 40),
        Parts::default(),
        &mut refused,
    )
    .unwrap_err();
    assert!(across.contains("border"), "{across}");
    assert_eq!(refused, Pasted::default());
    doc.abort();
    // Undone, the area is as it was.
    doc.undo(base).unwrap();
    let back = sector(&doc, (1, 0));
    assert!(back.buildings.is_empty() && back.layers.is_empty() && back.statics.is_empty());
    assert_eq!(back.cells, made(1, 0).cells);
}

#[test]
fn a_paste_lays_the_parts_asked_for_its_objects_on_the_ground_there() {
    let catalog = catalog();
    let mut doc = Doc::default();
    // A raised cell with a tree, copied onto flat ground without its heights.
    doc.paint(GlobalCell::new(20, 20), base, |c| {
        c.heights = [40; 4];
        c.light = [95; 4];
        c.ground = 0x31;
        true
    });
    doc.end().unwrap();
    let piece = cut(
        &doc,
        &base,
        GlobalCell::new(20, 20),
        GlobalCell::new(20, 20),
        true,
        true,
    )
    .unwrap();
    let parts = Parts {
        heights: false,
        light: false,
        ..Parts::default()
    };
    // A tree stands on the target already: it gives way.
    let target = GlobalCell::new(64 + 30, 30);
    doc.set_statics((1, 0), base, |list| {
        list.push(object((1, 0), 30 * 64 + 30, TREE, 0, 1));
        true
    });
    let mut done = Pasted::default();
    paste(&mut doc, &base, &catalog, &piece, target, parts, &mut done).unwrap();
    assert_eq!(done.replaced, 1);
    let there = sector(&doc, (1, 0));
    let cell = &there.cells[30 * 64 + 30];
    assert_eq!(cell.heights, [0; 4]);
    assert_eq!(cell.light, [255; 4]);
    assert_eq!(cell.ground, 0x31);
    assert_eq!(there.statics.len(), 1);
    // Copied from ground 40 pixels high onto flat ground, it stands 40 pixels lower.
    let (_, y) = corner(target);
    assert_eq!(i64::from(there.statics[0].y), y - 300 + 40);
}

#[test]
fn stamps_are_kept_listed_read_and_taken_away() {
    let root = std::env::temp_dir().join(format!("opensacred-stamps-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let project = Project::open_or_create(&root, "1").unwrap();
    let doc = Doc::default();
    let piece = cut(
        &doc,
        &base,
        GlobalCell::new(5, 5),
        GlobalCell::new(25, 25),
        true,
        true,
    )
    .unwrap();
    save_stamp(&project, "Small house", &piece, false).unwrap();
    assert!(save_stamp(&project, "Small house", &piece, false).is_err());
    save_stamp(&project, "Small house", &piece, true).unwrap();
    assert!(save_stamp(&project, "../escape", &piece, false).is_err());
    let listed = list_stamps(&project).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (
            listed[0].name.as_str(),
            listed[0].buildings,
            listed[0].objects
        ),
        ("Small house", 1, 3)
    );
    assert_eq!(load_stamp(&project, "Small house").unwrap(), piece);
    assert!(load_stamp(&project, "none").is_err());
    delete_stamp(&project, "Small house").unwrap();
    assert!(list_stamps(&project).unwrap().is_empty());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_paste_meets_the_land_about_it_without_a_step() {
    let catalog = catalog();
    let mut doc = Doc::default();
    doc.paint(GlobalCell::new(20, 20), base, |c| {
        c.heights = [40; 4];
        c.heights2 = [9; 4];
        c.light = [95; 4];
        true
    });
    doc.end().unwrap();
    let piece = cut(
        &doc,
        &base,
        GlobalCell::new(20, 20),
        GlobalCell::new(20, 20),
        false,
        false,
    )
    .unwrap();
    doc.begin_as("region_copy", "agent").unwrap();
    let mut done = Pasted::default();
    let at = GlobalCell::new(64 + 30, 30);
    paste(
        &mut doc,
        &base,
        &catalog,
        &piece,
        at,
        Parts::default(),
        &mut done,
    )
    .unwrap();
    doc.end().unwrap();
    let there = sector(&doc, (1, 0));
    let cell = |x: usize, y: usize| there.cells[y * 64 + x].clone();
    // The cell left of it shares its left and top corners, as its bottom and right ones; the
    // cell above and left of it its top, as its bottom; their other corners stay.
    assert_eq!(cell(29, 30).heights, [0, 0, 40, 40]);
    assert_eq!(cell(29, 30).light, [255, 255, 95, 95]);
    assert_eq!(cell(29, 29).heights, [0, 0, 0, 40]);
    assert_eq!(cell(31, 31).heights, [0, 40, 0, 0]);
    // Where creatures stand follows the ground there.
    assert_eq!(cell(29, 30).heights2, [0, 0, 9, 9]);
    assert_eq!(cell(30, 30).heights, [40; 4]);
}
