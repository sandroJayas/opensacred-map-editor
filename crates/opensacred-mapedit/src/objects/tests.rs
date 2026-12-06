use opensacred_data::world::{Miniature, Overlay, Sprite};

use super::*;
use crate::doc::tests::sector as made;

/// The sprites of the tests: sprite 1 a tree's, 80 × 200; sprite 2 a fence's, 96 × 40.
pub(crate) fn sprites() -> Sprites {
    let sprite = |width: u16, height: u16| {
        Some(Sprite {
            width,
            height,
            rect: [0, 0, width, height],
        })
    };
    Sprites {
        sprites: vec![None, sprite(80, 200), sprite(96, 40)],
    }
}

/// An object of `kind` of sprite `sprite` on cell `index` of sector `at`, at the type's place
/// `offset` from the cell's top corner.
fn object(at: At, index: u16, kind: u32, sprite: u32, offset: (i64, i64)) -> StaticObject {
    let cell = GlobalCell::new(
        i64::from(at.0) * 64 + i64::from(index % 64),
        i64::from(at.1) * 64 + i64::from(index / 64),
    );
    let (x, y) = corner(cell);
    StaticObject {
        cell: index,
        kind,
        flags: 0,
        x: i32::try_from(x + offset.0).unwrap(),
        y: i32::try_from(y + offset.1).unwrap(),
        record: 77,
        type_flags: 0x1_0019,
        mask: 1,
        sprite,
        miniature: None,
        shadow: None,
        floor: None,
        children: Vec::new(),
    }
}

/// A miniature of square `x` of the type 1037 on cell `index`.
fn detail(at: At, index: u16, x: u8) -> StaticObject {
    let mut detail = object(at, index, 1037, 0, (0, 25));
    detail.flags = MINIATURE;
    detail.type_flags = 0xC;
    detail.mask = 0;
    detail.miniature = Some(Miniature {
        atlas: 3,
        params: [x, 0, 32, 0, 0],
    });
    detail
}

pub(crate) const TREE: u32 = 8879;
pub(crate) const FENCE: u32 = 8300;
pub(crate) const ROCK: u32 = 8684;
/// The decals of a tree's base, right of its foot and below it.
const BASE_RIGHT: u32 = 4692;
const BASE_BELOW: u32 = 4691;
const TREE_AT: (i64, i64) = (-123, -331);
const FENCE_AT: (i64, i64) = (-48, -16);

/// Sector `(1, 1)` with trees on solid cells every fourth cell of rows 10 and 20, fences open to
/// arrows on row 30, rocks on row 50 each blocking its cell and those right of it and below it,
/// details here and there, and a building's object.
fn world() -> Sector {
    let mut sector = made(1, 1);
    let at = (1, 1);
    let mut statics = Vec::new();
    for row in [10u16, 20] {
        for column in (4..60).step_by(4) {
            let index = row * 64 + column;
            sector.cells[usize::from(index)].ground = 0x41;
            // The cell under the tree's crown too, mostly.
            if column % 8 == 4 {
                sector.cells[usize::from(index + 64)].ground = 0x41;
            }
            statics.push(object(at, index, TREE, 1, TREE_AT));
            // Its base on the ground: a decal right of its foot and one below it.
            for (cell, art) in [(index + 1, BASE_RIGHT), (index + 64, BASE_BELOW)] {
                sector.cells[usize::from(cell)]
                    .overlays
                    .push(Overlay { art, mask: None });
            }
        }
    }
    for column in 0..64u16 {
        let index = 30 * 64 + column;
        sector.cells[usize::from(index)].ground = 0x42;
        statics.push(object(at, index, FENCE, 2, FENCE_AT));
    }
    for column in (10..60u16).step_by(8) {
        let index = 50 * 64 + column;
        for blocked in [index, index + 1, index + 64] {
            sector.cells[usize::from(blocked)].ground = 0x41;
        }
        statics.push(object(at, index, ROCK, 2, (-36, -30)));
    }
    for (index, x) in [(5u16, 0u8), (70, 0), (71, 32), (72, 0), (200, 0)] {
        statics.push(detail(at, index, x));
    }
    let mut house = object(at, 40 * 64 + 40, 5000, 2, (0, 0));
    house.flags = BUILDING;
    house
        .children
        .push(object(at, 40 * 64 + 40, 5001, 2, (0, 0)));
    statics.push(house);
    statics.sort_by_key(|o| o.cell);
    sector.statics = statics;
    sector
}

pub(crate) fn catalog() -> ObjectCatalog {
    let mut miner = ObjectMiner::default();
    miner.add(&world());
    miner.finish(
        "test",
        |kind| match kind {
            TREE => Some("CW_Tree 09".to_owned()),
            FENCE => Some("Lattenzaun 3".to_owned()),
            ROCK => Some("Fels 17".to_owned()),
            1037 => Some("MiniObjTex4".to_owned()),
            _ => None,
        },
        &sprites(),
    )
}

/// The sectors of the tests: the world's sector `(1, 1)` and plain ones about it.
fn base(at: At) -> Option<Arc<Sector>> {
    match at {
        (1, 1) => Some(Arc::new(world())),
        (x, y) if x < 3 && y < 3 => Some(Arc::new(made(x, y))),
        _ => None,
    }
}

fn statics(doc: &Doc, at: At) -> Vec<StaticObject> {
    doc.sector(at)
        .map_or_else(|| base(at).unwrap().statics.clone(), |s| s.statics.clone())
}

fn cell(doc: &Doc, at: GlobalCell) -> Cell {
    super::cell_of(doc, &base, at).unwrap()
}

#[test]
fn the_catalog_learns_each_types_place_footprint_and_group() {
    let catalog = catalog();
    let tree = catalog.get(TREE, 0).unwrap();
    assert_eq!((tree.template.x, tree.template.y), (-123, -331));
    assert_eq!(tree.uses, 28);
    assert_eq!(tree.group, Group::Tree);
    assert_eq!(tree.way, Some(Way::Solid));
    // The foot alone: the cell under the crown is blocked under half of the trees.
    assert_eq!(tree.footprint, vec![[0, 0]]);
    assert_eq!(tree.size, [80, 200]);
    assert_eq!(tree.template.record, 0);
    // Its base, the decals about every tree's foot; the world's other decals are none of it.
    let decal = |at: [i8; 2], art: u32| Decal {
        at,
        overlay: Overlay { art, mask: None },
    };
    assert_eq!(
        tree.stamp,
        vec![decal([0, 1], BASE_BELOW), decal([1, 0], BASE_RIGHT)]
    );
    let fence = catalog.get(FENCE, 0).unwrap();
    assert_eq!(fence.group, Group::Wall);
    assert_eq!(fence.words, "fence");
    assert_eq!(fence.way, Some(Way::ArrowsPass));
    // The cells beside a fence are blocked by the fences on them: its foot alone.
    assert_eq!(fence.footprint, vec![[0, 0]]);
    let rock = catalog.get(ROCK, 0).unwrap();
    assert_eq!(rock.group, Group::Rock);
    let mut footprint = rock.footprint.clone();
    footprint.sort_unstable();
    assert_eq!(footprint, vec![[0, 0], [0, 1], [1, 0]]);
    // A miniature's squares are variants of its type, the most used first.
    let details = catalog.variants(1037);
    assert_eq!(details.len(), 2);
    assert_eq!(details[0].uses, 4);
    assert_eq!(details[1].template.miniature.unwrap().params[0], 32);
    assert_eq!(details[0].group, Group::Detail);
    assert_eq!(details[0].way, None);
    assert_eq!(details[0].label(), "MiniObjTex4 #0");
    // A building's object and those attached to it are not offered.
    assert!(catalog.get(5000, 0).is_none() && catalog.get(5001, 0).is_none());
    assert_eq!(
        catalog.of_object(&detail((1, 1), 9, 32)).unwrap().variant,
        1
    );
}

#[test]
fn types_are_found_by_their_names_english_words_and_groups() {
    let catalog = catalog();
    let names = |query: &str, group: Option<Group>| {
        catalog
            .search(query, group)
            .iter()
            .map(|t| t.label())
            .collect::<Vec<_>>()
    };
    assert_eq!(names("fence", None), ["Lattenzaun 3"]);
    assert_eq!(names("rock", None), ["Fels 17"]);
    assert_eq!(names("LATTENZAUN", None), ["Lattenzaun 3"]);
    assert_eq!(names("tree", None), ["CW_Tree 09"]);
    assert_eq!(names("8879", None), ["CW_Tree 09"]);
    // Every word must match.
    assert!(names("tree fence", None).is_empty());
    // The most used first.
    assert_eq!(names("", None)[0], "Lattenzaun 3");
    assert_eq!(names("", Some(Group::Detail)).len(), 2);
    assert_eq!(Group::named("Trees"), Some(Group::Tree));
    assert_eq!(Group::named("walls"), Some(Group::Wall));
    assert_eq!(words_of("Großer Felsbrocken"), "rock big");
    assert_eq!(words_of("Brückenmitte"), "bridge");
}

#[test]
fn an_object_placed_sits_where_its_type_does_lifted_by_the_ground_and_blocks_its_foot() {
    let catalog = catalog();
    let tree = catalog.get(TREE, 0).unwrap();
    let mut doc = Doc::default();
    let at = GlobalCell::new(64 + 45, 64 + 45);
    // The ground there raised by 20 pixels at the cell's middle.
    doc.paint(at, base, |c| {
        c.heights = [20; 4];
        true
    });
    doc.end().unwrap();
    doc.begin_as("object_place", "agent").unwrap();
    let mut done = Done::default();
    place(&mut doc, &base, tree, at, (0, 0), true, &mut done).unwrap();
    // A second on the same cell takes the next slot.
    place(&mut doc, &base, tree, at, (0, 0), true, &mut done).unwrap();
    doc.end().unwrap();
    assert_eq!(
        done.objects,
        vec![Slot { cell: at, slot: 0 }, Slot { cell: at, slot: 1 }]
    );
    assert_eq!(done.blocked, 1);
    let list = statics(&doc, (1, 1));
    let index = index_of(&list, 45 * 64 + 45, 0).unwrap();
    let placed = &list[index];
    let (x, y) = corner(at);
    assert_eq!(i64::from(placed.x), x + TREE_AT.0);
    assert_eq!(i64::from(placed.y), y + TREE_AT.1 - 20);
    assert_eq!(placed.kind, TREE);
    assert_eq!(placed.record, 0);
    // The list stays in the cells' order.
    assert!(list.windows(2).all(|w| w[0].cell <= w[1].cell));
    assert_eq!(Way::of(&cell(&doc, at)), Way::Solid);
    // No object in a building's cell, nor outside the world.
    let house = GlobalCell::new(64 + 3, 64 + 3);
    doc.paint(house, base, |c| {
        c.flags |= STRUCTURE;
        true
    });
    let refused = place(&mut doc, &base, tree, house, (0, 0), true, &mut done).unwrap_err();
    assert!(refused.contains("building"), "{refused}");
    assert!(
        place(
            &mut doc,
            &base,
            tree,
            GlobalCell::new(9999, 0),
            (0, 0),
            true,
            &mut done
        )
        .is_err()
    );
    // Undone, the trees and the cell's block go.
    doc.end().unwrap();
    doc.undo(base).unwrap();
    doc.undo(base).unwrap();
    assert_eq!(statics(&doc, (1, 1)).len(), world().statics.len());
    assert_eq!(Way::of(&cell(&doc, at)), Way::Walkable);
}

#[test]
fn an_object_taken_away_frees_the_cells_no_other_holds() {
    let catalog = catalog();
    let mut doc = Doc::default();
    let at = |column: i64, row: i64| GlobalCell::new(64 + column, 64 + row);
    let mut done = Done::default();
    remove(
        &mut doc,
        &base,
        &catalog,
        &[Slot {
            cell: at(10, 30),
            slot: 0,
        }],
        true,
        &mut done,
    )
    .unwrap();
    assert_eq!(done.freed, 1);
    assert_eq!(Way::of(&cell(&doc, at(10, 30))), Way::Walkable);
    assert_eq!(Way::of(&cell(&doc, at(11, 30))), Way::ArrowsPass);
    // A rock placed above the first holds the cell right of it, which the first's footprint has.
    let rock = catalog.get(ROCK, 0).unwrap();
    place(&mut doc, &base, rock, at(11, 49), (0, 0), true, &mut done).unwrap();
    let mut freed = Done::default();
    remove(
        &mut doc,
        &base,
        &catalog,
        &[Slot {
            cell: at(10, 50),
            slot: 0,
        }],
        true,
        &mut freed,
    )
    .unwrap();
    assert_eq!(freed.freed, 2);
    assert_eq!(Way::of(&cell(&doc, at(10, 51))), Way::Walkable);
    assert_eq!(Way::of(&cell(&doc, at(11, 50))), Way::Solid);
    // Kept blocked when asked.
    let mut kept = Done::default();
    remove(
        &mut doc,
        &base,
        &catalog,
        &[Slot {
            cell: at(18, 50),
            slot: 0,
        }],
        false,
        &mut kept,
    )
    .unwrap();
    assert_eq!(kept.freed, 0);
    assert_eq!(Way::of(&cell(&doc, at(18, 50))), Way::Solid);
    // Within a forest, its floor blocked about it, a tree taken away leaves its cells blocked.
    let mut forest = Doc::default();
    for y in 0..9 {
        for x in 0..9 {
            forest.paint(at(20 + x, 1 + y), base, |c| {
                c.ground = 0x41;
                true
            });
        }
    }
    let tree = catalog.get(TREE, 0).unwrap();
    place(&mut forest, &base, tree, at(24, 5), (0, 0), true, &mut done).unwrap();
    let mut kept = Done::default();
    remove(
        &mut forest,
        &base,
        &catalog,
        &[Slot {
            cell: at(24, 5),
            slot: 0,
        }],
        true,
        &mut kept,
    )
    .unwrap();
    assert_eq!(kept.freed, 0);
    assert_eq!(Way::of(&cell(&forest, at(24, 5))), Way::Solid);
    // A building's own is refused, and a slot with nothing.
    let house = Slot {
        cell: at(40, 40),
        slot: 0,
    };
    let told = remove(&mut doc, &base, &catalog, &[house], true, &mut done).unwrap_err();
    assert!(told.contains("building's own"), "{told}");
    let none = Slot {
        cell: at(1, 1),
        slot: 3,
    };
    assert!(remove(&mut doc, &base, &catalog, &[none], true, &mut done).is_err());
}

#[test]
fn objects_move_and_copy_by_whole_cells_across_areas_following_the_ground() {
    let catalog = catalog();
    let mut doc = Doc::default();
    let from = GlobalCell::new(64 + 56, 64 + 10);
    let by = (10, 2);
    let to = GlobalCell::new(from.x + by.0, from.y + by.1);
    // The ground where it goes stands 10 pixels.
    doc.paint(to, base, |c| {
        c.heights = [10; 4];
        true
    });
    let before = statics(&doc, (1, 1));
    let original = before[index_of(&before, 10 * 64 + 56, 0).unwrap()].clone();
    let mut done = Done::default();
    carry(
        &mut doc,
        &base,
        &catalog,
        &[Slot {
            cell: from,
            slot: 0,
        }],
        by,
        false,
        true,
        &mut done,
    )
    .unwrap();
    assert_eq!(done.objects, vec![Slot { cell: to, slot: 0 }]);
    assert_eq!((done.freed, done.blocked), (1, 1));
    // It left sector (1, 1) for (2, 1).
    assert_eq!(statics(&doc, (1, 1)).len(), before.len() - 1);
    let moved = &statics(&doc, (2, 1))[0];
    assert_eq!(usize::from(moved.cell), to.index());
    assert_eq!(moved.x, original.x + 48 * 8);
    assert_eq!(moved.y, original.y + 24 * 12 - 10);
    assert_eq!(moved.record, original.record);
    assert_eq!(Way::of(&cell(&doc, from)), Way::Walkable);
    assert_eq!(Way::of(&cell(&doc, to)), Way::Solid);
    // A copy leaves the original.
    let mut copied = Done::default();
    carry(
        &mut doc,
        &base,
        &catalog,
        &[Slot { cell: to, slot: 0 }],
        (1, 0),
        true,
        true,
        &mut copied,
    )
    .unwrap();
    assert_eq!(statics(&doc, (2, 1)).len(), 2);
    assert_eq!(copied.freed, 0);
    // Nothing moves when one of them may not go where it would.
    doc.paint(GlobalCell::new(64 + 3, 74), base, |c| {
        c.flags |= STRUCTURE;
        true
    });
    let count = statics(&doc, (1, 1)).len();
    let told = carry(
        &mut doc,
        &base,
        &catalog,
        &[
            Slot {
                cell: GlobalCell::new(64 + 12, 74),
                slot: 0,
            },
            Slot {
                cell: GlobalCell::new(64 + 8, 74),
                slot: 0,
            },
        ],
        (-5, 0),
        false,
        true,
        &mut Done::default(),
    )
    .unwrap_err();
    assert!(told.contains("building"), "{told}");
    assert_eq!(statics(&doc, (1, 1)).len(), count);
}

#[test]
fn the_objects_on_land_that_rises_rise_with_it_and_undo_with_it() {
    let mut doc = Doc::default();
    let foot = GlobalCell::new(64 + 8, 64 + 10);
    let y = |doc: &Doc| {
        let list = statics(doc, (1, 1));
        list[index_of(&list, 10 * 64 + 8, 0).unwrap()].y
    };
    let first = y(&doc);
    doc.begin_as("terrain_raise", "agent").unwrap();
    let mut raised = cell(&doc, foot);
    raised.heights = [30, 30, 30, 30];
    let mut beside = cell(&doc, GlobalCell::new(64 + 9, 64 + 10));
    beside.heights = [0, 10, 0, 0];
    let (cells, lifted) = put_land(
        &mut doc,
        &base,
        vec![
            (foot, raised.clone()),
            (GlobalCell::new(64 + 9, 64 + 10), beside),
        ],
    );
    assert_eq!((cells, lifted), (2, 1));
    assert_eq!(y(&doc), first - 30);
    // The same land again lifts nothing more.
    let (_, again) = put_land(&mut doc, &base, vec![(foot, raised)]);
    assert_eq!(again, 0);
    doc.end().unwrap();
    doc.undo(base).unwrap();
    assert_eq!(y(&doc), first);
    doc.redo(base).unwrap();
    assert_eq!(y(&doc), first - 30);
}

#[test]
fn a_scatter_places_about_its_share_on_free_cells_the_same_for_the_same_seed() {
    let catalog = catalog();
    let tree = catalog.get(TREE, 0).unwrap();
    let detail = catalog.get(1037, 0).unwrap();
    let cells: Vec<GlobalCell> = crate::paint::rectangle(
        GlobalCell::new(64 + 2, 64 + 8),
        GlobalCell::new(64 + 61, 64 + 22),
    );
    let run = |types: &[&ObjectType], seed: u64| {
        let mut doc = Doc::default();
        let mut done = Done::default();
        scatter(&mut doc, &base, types, &cells, 0.25, seed, true, &mut done);
        (doc, done)
    };
    let (doc, done) = run(&[tree], 7);
    let (_, again) = run(&[tree], 7);
    assert_eq!(done, again);
    let (_, other) = run(&[tree], 8);
    assert_ne!(done.objects, other.objects);
    // About a quarter of the free cells, none on the trees' own blocked cells.
    let free = cells
        .iter()
        .filter(|&&c| Way::of(&base((1, 1)).unwrap().cells[c.index()]) == Way::Walkable)
        .count();
    let placed = done.objects.len();
    assert!(placed * 5 > free && placed * 3 < free, "{placed} of {free}");
    assert!(
        done.objects.iter().all(|s| s.slot == 0
            && Way::of(&base((1, 1)).unwrap().cells[s.cell.index()]) == Way::Walkable)
    );
    assert_eq!(done.blocked, placed);
    let list = statics(&doc, (1, 1));
    assert!(list.windows(2).all(|w| w[0].cell <= w[1].cell));
    // Details stray about their places and block nothing.
    let (doc, done) = run(&[detail], 3);
    assert_eq!(done.blocked, 0);
    let list = statics(&doc, (1, 1));
    let strays: HashSet<(i32, i32)> = done
        .objects
        .iter()
        .map(|s| {
            let o = &list[index_of(&list, u16::try_from(s.cell.index()).unwrap(), s.slot).unwrap()];
            let (x, y) = corner(s.cell);
            (
                o.x - i32::try_from(x).unwrap(),
                o.y - i32::try_from(y).unwrap(),
            )
        })
        .collect();
    assert!(strays.len() > 10);
    assert!(
        strays
            .iter()
            .all(|&(x, y)| x.abs() <= 24 && (y - 25).abs() <= 12)
    );
}

#[test]
fn a_types_picture_fits_its_square_and_a_sheet_lays_them_out() {
    let catalog = catalog();
    let tree = catalog.get(TREE, 0).unwrap();
    assert_eq!(tree.picture(), Some((Picture::Sprite(1), [0, 0, 80, 200])));
    let detail = catalog.get(1037, 1).unwrap();
    assert_eq!(detail.picture(), Some((Picture::Atlas(3), [32, 0, 32, 32])));
    // A red sprite, opaque, 80 × 200: a column in the middle of the picture, grey either side.
    let image = Rgba {
        width: 80,
        height: 200,
        pixels: [255, 0, 0, 255].repeat(80 * 200),
    };
    let side = 50;
    let picture = thumbnail(&image, [0, 0, 80, 200], side);
    assert_eq!(picture.len(), side * side * 4);
    let at = |u: usize, v: usize| &picture[(v * side + u) * 4..(v * side + u) * 4 + 4];
    assert_eq!(at(25, 25), [255, 0, 0, 255]);
    assert_eq!(at(2, 25), [52, 52, 52, 255]);
    let png = contact_sheet(&[picture.clone(), picture], side, 8).unwrap();
    assert_eq!(&png[1..4], b"PNG");
}

#[test]
fn a_trees_base_is_laid_moved_and_taken_off_with_it_kept_while_another_holds_it() {
    let catalog = catalog();
    let tree = catalog.get(TREE, 0).unwrap();
    let decals = |doc: &Doc, at: GlobalCell| -> Vec<u32> {
        cell(doc, at).overlays.iter().map(|o| o.art).collect()
    };
    let foot = GlobalCell::new(64 + 45, 64 + 45);
    let right = GlobalCell::new(foot.x + 1, foot.y);
    let below = GlobalCell::new(foot.x, foot.y + 1);
    let mut doc = Doc::default();
    let mut done = Done::default();
    place(&mut doc, &base, tree, foot, (0, 0), true, &mut done).unwrap();
    assert_eq!(done.painted, 2);
    assert_eq!(decals(&doc, right), [BASE_RIGHT]);
    assert_eq!(decals(&doc, below), [BASE_BELOW]);
    // A second on the same cell lays nothing more, and keeps the base as the first goes.
    let mut again = Done::default();
    place(&mut doc, &base, tree, foot, (0, 0), true, &mut again).unwrap();
    assert_eq!(again.painted, 0);
    let first = Slot {
        cell: foot,
        slot: 0,
    };
    let mut gone = Done::default();
    remove(&mut doc, &base, &catalog, &[first], true, &mut gone).unwrap();
    assert_eq!(gone.painted, 0);
    assert_eq!(decals(&doc, right), [BASE_RIGHT]);
    // Moved, the last takes its base along.
    let mut moved = Done::default();
    carry(
        &mut doc,
        &base,
        &catalog,
        &[first],
        (0, 3),
        false,
        true,
        &mut moved,
    )
    .unwrap();
    assert_eq!(moved.painted, 4);
    assert!(decals(&doc, right).is_empty() && decals(&doc, below).is_empty());
    let there = GlobalCell::new(foot.x + 1, foot.y + 3);
    assert_eq!(decals(&doc, there), [BASE_RIGHT]);
    // A tree of the world taken away takes its base off.
    let old = GlobalCell::new(64 + 8, 64 + 10);
    let mut cleared = Done::default();
    remove(
        &mut doc,
        &base,
        &catalog,
        &[Slot { cell: old, slot: 0 }],
        true,
        &mut cleared,
    )
    .unwrap();
    assert_eq!(cleared.painted, 2);
    assert!(decals(&doc, GlobalCell::new(old.x + 1, old.y)).is_empty());
}
