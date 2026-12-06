use super::*;
use crate::catalog::tests::cell as made_cell;

fn creature(kind: u32, at: [i64; 2]) -> Thing {
    Thing::Creature(Creature {
        kind,
        at,
        floor: 0,
        level: None,
        boss: false,
        hostile: None,
        heading: 0,
    })
}

fn ops(record: &Record) -> &[Operand] {
    match &record.body {
        Body::Operands(ops) => ops,
        _ => &[],
    }
}

fn row(id: u32, class: u8, flags: u8) -> CreatureRow {
    CreatureRow {
        id,
        class,
        flags,
        experience: [0; 2],
        base: [0; 6],
        skills: [0; 2],
        skills_extra: [0; 16],
        speed: [0; 2],
        bonus: [[0; 2]; 6],
        bonus_value: [0; 6],
        bonus_class: [0; 6],
        damping: [[0; 5]; 4],
    }
}

fn item(slot: u32, name: &str, category: u8, subclass: u8) -> Item {
    let mut words_14 = [0; 8];
    words_14[6] = u32::from(category) << 16;
    Item {
        slot,
        kind: 0,
        class: 0,
        subclass,
        name: name.to_owned(),
        texture: 0,
        sprite: 0,
        byte_03: 0,
        words_08: [0; 2],
        words_14,
        bytes_34: [0; 3],
        byte_57: 0,
        words_58: [0; 10],
    }
}

#[test]
fn things_are_placed_by_id_set_taken_away_and_read_back() {
    let mut life = Life::default();
    let first = life.add(creature(7, [10, 20]));
    let second = life.add(Thing::Portal(Portal {
        from: [1, 1],
        to: [5, 5],
        from_floor: 0,
        to_floor: 0,
        both_ways: true,
    }));
    assert_eq!((first, second), (1, 2));
    assert_eq!(life.on(GlobalCell::new(5, 5)).len(), 1);
    assert_eq!(
        life.within(GlobalCell::new(0, 0), GlobalCell::new(11, 21))
            .len(),
        2
    );
    life.set(first, None);
    assert!(life.get(first).is_none());
    // An id given back by an undo takes its place in order, and the next stays past it.
    life.set(first, Some(creature(8, [3, 3])));
    assert_eq!(life.placed[0].id, 1);
    assert_eq!(life.add(creature(9, [4, 4])), 3);
    let text = life.text().unwrap();
    assert!(!text.contains('\r'));
    assert_eq!(Life::parse(&text).unwrap(), life);
    // A file of fewer fields reads with their defaults.
    let short =
        "(version: 1, next: 2, placed: [(id: 1, thing: Creature((kind: 7, at: (10, 20))))])";
    let read = Life::parse(short).unwrap();
    assert_eq!(read.get(1), Some(&creature(7, [10, 20])));
    assert!(Life::parse("(version: 9, next: 1, placed: [])").is_err());
    let moved = creature(7, [10, 20]).moved((2, -1));
    assert_eq!(moved.at(), GlobalCell::new(12, 19));
}

#[test]
fn the_life_becomes_the_scripts_records_and_the_portals_ways() {
    let mut life = Life::default();
    life.add(Thing::Creature(Creature {
        kind: 7,
        at: [100, 200],
        floor: 1,
        level: Some(12),
        boss: false,
        hostile: Some(false),
        heading: 90,
    }));
    life.add(Thing::Creature(Creature {
        boss: true,
        hostile: Some(true),
        ..match creature(8, [101, 200]) {
            Thing::Creature(c) => c,
            _ => unreachable!(),
        }
    }));
    life.add(Thing::Item(Lying {
        kind: 5000,
        at: [102, 200],
        floor: 0,
    }));
    life.add(Thing::Chest(Chest {
        kind: 5210,
        at: [103, 200],
        floor: 0,
        items: vec![5001, 5002],
        value: Some(400),
        randoms: 2,
        heading: None,
    }));
    life.add(Thing::Portal(Portal {
        from: [1, 2],
        to: [3, 4],
        from_floor: 0,
        to_floor: 1,
        both_ways: true,
    }));
    let made = records(&life);
    assert_eq!(made.records.len(), 4);
    assert_eq!(made.ids, [1, 2, 3, 4]);
    let kinds: Vec<u16> = made.records.iter().map(|r| r.kind).collect();
    assert_eq!(kinds, [CREATE_NPC, CREATE_NPC, CREATE_OBJ, CREATE_OBJ]);
    let first = ops(&made.records[0]);
    assert!(first.contains(&op(TYPE, Value::I32(7))));
    assert!(first.contains(&op(POSITION, Value::I32x3([100, 200, 1]))));
    assert!(first.contains(&op(HEADING, Value::U16(90))));
    assert!(first.contains(&op(PEACEFUL, Value::Marker)));
    assert!(first.contains(&op(LEVEL, Value::I32(12))));
    let boss = ops(&made.records[1]);
    assert!(boss.contains(&op(HOSTILE, Value::Marker)));
    assert!(boss.contains(&op(LEVEL, Value::I32(BOSS))));
    // A creature as its type is made carries neither marker nor level.
    assert_eq!(ops(&made.records[2]).len(), 2);
    let (at, fills) = &made.fills[0];
    assert_eq!(*at, 3);
    assert_eq!(fills.len(), 4);
    assert!(fills.iter().all(|f| f.kind == FILL_CHEST));
    assert_eq!(ops(&fills[0]), [op(VALUE, Value::I32(400))]);
    assert_eq!(ops(&fills[3]), [op(RANDOMS, Value::I32(2))]);
    assert_eq!(
        made.ways,
        [
            Way {
                from: (1, 2, 0),
                to: (3, 4, 1)
            },
            Way {
                from: (3, 4, 1),
                to: (1, 2, 0)
            }
        ]
    );
}

#[test]
fn the_catalog_holds_the_modelled_types_named_and_split() {
    let creatures = [row(7, 3, FLIES), row(8, 9, 0), row(9, 3, 0)];
    let items = [
        item(7, "WOLF.GRN", 0, 0),
        item(8, "GUARD.GRN", 0, 0),
        item(9, "NOMODEL.GRN", 0, 0),
        item(5000, "sword.grn", 5, 0),
        item(5001, "STONE.GRN", 12, 0),
        item(5002, "RELIC.GRN", 9, UNTAKEABLE),
        item(5210, "CHEST.GRN", CHESTS, 0),
    ];
    let models: HashSet<String> = [
        "WOLF.GRN",
        "GUARD.GRN",
        "SWORD.GRN",
        "STONE.GRN",
        "RELIC.GRN",
        "CHEST.GRN",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    let mut texts = HashMap::new();
    texts.insert(sacred_hash(b"7"), "Wolf".to_owned());
    let catalog = Catalog::build(&creatures, &items, &texts, &models, |class, _| class == 3);
    assert_eq!(catalog.creatures.len(), 2);
    let wolf = catalog.creature(7).unwrap();
    assert_eq!(
        (wolf.name.as_str(), wolf.foe, wolf.flies),
        ("Wolf", true, true)
    );
    assert!(!catalog.creature(8).unwrap().foe);
    assert!(catalog.creature(9).is_none());
    // Only the items that lie and may be taken, and the chests apart.
    assert_eq!(catalog.items.len(), 1);
    assert_eq!(catalog.item(5000).unwrap().group, "weapon");
    assert_eq!(catalog.chest(5210).unwrap().group, "chest");
    // A type the texts leave unnamed takes its model's name, made plain.
    assert_eq!(catalog.creature(8).unwrap().name, "guard (8)");
    assert!(matches("Grey Wolf", "wolf grey"));
    assert!(!matches("Grey Wolf", "bear"));
    let read = names("id-55 = A name\nid-56 =\n# note\nid-x = no\n");
    assert_eq!(read.get(&55).map(String::as_str), Some("A name"));
    assert_eq!(read.len(), 1);
}

#[test]
fn a_group_spreads_over_free_cells_and_the_checks_find_what_is_wrong() {
    let at = GlobalCell::new(100, 100);
    let blocked = GlobalCell::new(101, 100);
    let mut taken = HashSet::new();
    taken.insert(GlobalCell::new(99, 100));
    let cells = spread(at, 8, 7, &taken, |c| c != blocked);
    assert_eq!(cells.len(), 8);
    assert_eq!(cells[0], at);
    assert!(!cells.contains(&blocked) && !cells.contains(&GlobalCell::new(99, 100)));
    let unique: HashSet<_> = cells.iter().collect();
    assert_eq!(unique.len(), 8);
    assert_eq!(spread(at, 8, 7, &taken, |c| c != blocked), cells);
    assert!(spread(at, 3, 1, &HashSet::new(), |_| false).is_empty());

    let mut life = Life::default();
    life.add(creature(7, [10, 10]));
    life.add(creature(7, [10, 11]));
    life.add(creature(99, [10, 12]));
    life.add(creature(7, [700, 10]));
    let catalog = Catalog {
        creatures: vec![CreatureType {
            kind: 7,
            name: "Wolf".into(),
            class: 3,
            foe: true,
            flies: false,
            big: false,
        }],
        ..Catalog::default()
    };
    let problems = check(
        &life,
        Some(&catalog),
        |s| s == (0, 0),
        |c| {
            let mut data = made_cell(0, 0x40);
            if c == GlobalCell::new(10, 11) {
                data.ground = 0x42;
            }
            Some(data)
        },
    );
    let ids: Vec<u32> = problems.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, [2, 3, 4], "{problems:?}");
    assert!(problems[0].1.contains("walked"));
    assert!(problems[1].1.contains("type 99"));
    assert!(problems[2].1.contains("no area"));
}

#[test]
fn a_steps_changes_are_the_things_that_differ_by_id() {
    let mut before = Life::default();
    before.add(creature(7, [1, 1]));
    before.add(creature(7, [2, 2]));
    let mut after = before.clone();
    after.set(1, Some(creature(7, [3, 3])));
    after.set(2, None);
    after.add(creature(8, [4, 4]));
    let changes = changes(&before, &after);
    assert_eq!(changes.len(), 3);
    assert_eq!(changes[1].after, None);
    assert_eq!(changes[2].before, None);
    assert_eq!(changes[2].id, 3);
}
