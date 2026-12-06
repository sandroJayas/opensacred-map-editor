use std::sync::Arc;

use opensacred_data::world::{SectorEntry, World};
use serde_json::{Value, json};

use super::*;
use crate::catalog::Miner;
use crate::doc::tests::sector;
use crate::objects::tests::{FENCE, ROCK, TREE};
use crate::project::Project;

/// A world of 2 × 1 areas, its sectors made by `doc::tests::sector`, in a project of its own.
struct Fake {
    project: Project,
    world: World,
    author: String,
    changed: Vec<At>,
}

impl Fake {
    fn new(name: &str, author: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("opensacred-ops-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let entry = |x: u32| SectorEntry {
            x,
            y: 0,
            id: x + 1,
            file: format!("sectors/{x}-0.sector"),
            music: 0,
            area: 0,
            dungeon: false,
            weather: Vec::new(),
            nature: 0,
            reach: None,
        };
        Self {
            project: Project::open_or_create(&root, "1").unwrap(),
            world: World {
                sectors: vec![entry(0), entry(1)],
                sheets: vec!["sheet".into(); 20],
                atlases: Vec::new(),
                assembled_from: Vec::new(),
            },
            author: author.to_owned(),
            changed: Vec::new(),
        }
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.project.root());
    }
}

impl Env for Fake {
    fn world(&self) -> &World {
        &self.world
    }
    /// The layer's saved sector first, as the store reads it, else the world's.
    fn base(&self, at: At) -> Option<Arc<Sector>> {
        let saved = self
            .project
            .layer()
            .join(format!("world/sectors/{}-{}.sector", at.0, at.1));
        if let Ok(bytes) = std::fs::read(saved) {
            return Some(Arc::new(Sector::decode(&bytes).unwrap()));
        }
        (at.1 == 0 && at.0 < 2).then(|| Arc::new(sector(at.0, at.1)))
    }
    fn catalog(&mut self) -> Result<Arc<Catalog>, String> {
        let mut miner = Miner::default();
        miner.add(&sector(0, 0));
        miner.add(&sector(1, 0));
        Ok(Arc::new(miner.finish("1")))
    }
    fn name(&self, kind: u32) -> Option<String> {
        crate::objects::tests::catalog()
            .variants(kind)
            .first()
            .map(|t| t.name.clone())
    }
    fn objects(&mut self) -> Result<Arc<ObjectCatalog>, String> {
        Ok(Arc::new(crate::objects::tests::catalog()))
    }
    fn music_name(&self, id: u32) -> Option<String> {
        (id == 6560).then(|| "MUSIC_WOOD01".to_owned())
    }
    fn life_catalog(&mut self) -> Result<Arc<crate::life::Catalog>, String> {
        use crate::life::{Catalog, CreatureType, ItemType};
        let item = |kind, name: &str, group| ItemType {
            kind,
            name: name.to_owned(),
            category: 0,
            group,
        };
        Ok(Arc::new(Catalog {
            creatures: vec![
                CreatureType {
                    kind: 7,
                    name: "Grey wolf".into(),
                    class: 3,
                    foe: true,
                    flies: false,
                    big: false,
                },
                CreatureType {
                    kind: 8,
                    name: "Guard".into(),
                    class: 9,
                    foe: false,
                    flies: false,
                    big: false,
                },
            ],
            items: vec![
                item(5000, "Short sword", "weapon"),
                item(5001, "Healing potion", "potion"),
            ],
            chests: vec![item(5210, "Wooden chest", "chest")],
        }))
    }
    fn picture(&self, picture: Picture) -> Option<Rgba> {
        (picture == Picture::Sprite(1)).then(|| Rgba {
            width: 80,
            height: 200,
            pixels: [20, 120, 30, 255].repeat(80 * 200),
        })
    }
    fn author(&self) -> &str {
        &self.author
    }
    fn project(&self) -> &Project {
        &self.project
    }
    fn changed(&mut self, doc: &Doc, sectors: &[At]) -> Result<(), String> {
        self.changed.extend(sectors);
        workspace::store(&self.project, doc, &self.world, sectors).map_err(|e| e.to_string())
    }
    fn reread(&mut self, _: &[At]) {}
    fn view(&mut self, _: &ViewRequest) -> Result<Vec<u8>, String> {
        Err("no view here".into())
    }
    fn playtest(&mut self, _: At, _: bool) -> Result<Value, String> {
        Err("no game here".into())
    }
    fn game(&mut self, _: &str) -> Result<Vec<String>, String> {
        Err("no game here".into())
    }
}

fn call(doc: &mut Doc, env: &mut Fake, request: Value) -> Value {
    run(doc, env, &request)
        .unwrap_or_else(|e| panic!("{request}: {e}"))
        .value
}

#[test]
fn a_dry_run_changes_nothing_and_a_paint_is_one_step_in_its_authors_name() {
    let mut env = Fake::new("paint", "claude");
    let mut doc = workspace::load(&env.project).unwrap();
    let fence = json!({"op": "paint", "paint": {"layer": "blocked", "way": "arrows"},
        "shape": {"kind": "line", "from": [60, 5], "to": [70, 5]}});
    let mut tried = fence.clone();
    tried["dry_run"] = json!(true);
    let told = call(&mut doc, &mut env, tried);
    assert_eq!(told["cells"], 11);
    assert_eq!(told["areas"], json!([[0, 0], [1, 0]]));
    assert_eq!(told["by_kind"]["way"], 11);
    assert!(!doc.unsaved() && env.changed.is_empty());
    let done = call(&mut doc, &mut env, fence);
    assert_eq!(
        (done["cells"].clone(), done["author"].clone()),
        (json!(11), json!("claude"))
    );
    assert_eq!(doc.depth(), (1, 0));
    // Kept unsaved on disk, as the next process finds it.
    assert_eq!(
        workspace::load(&env.project).unwrap().dirty(),
        vec![(0, 0), (1, 0)]
    );
    let found = call(
        &mut doc,
        &mut env,
        json!({"op": "cells_query", "from": [0, 0], "to": [127, 10], "match": {"way": "arrows"}}),
    );
    assert_eq!(found["matching"], 11);
    assert_eq!(
        (found["from"].clone(), found["to"].clone()),
        (json!([60, 5]), json!([70, 5]))
    );
    let drawn = call(
        &mut doc,
        &mut env,
        json!({"op": "render", "from": [58, 4], "to": [72, 6], "mode": "blocked", "format": "text"}),
    );
    assert!(
        drawn["map"]
            .as_str()
            .unwrap()
            .contains("     5 ..==========="),
        "{}",
        drawn["map"]
    );
    let undone = call(&mut doc, &mut env, json!({"op": "undo"}));
    assert_eq!(
        (undone["author"].clone(), undone["redo"].clone()),
        (json!("claude"), json!(1))
    );
    // Back as saved, the areas are saved again, on disk too.
    assert!(!doc.unsaved());
    assert!(!workspace::load(&env.project).unwrap().unsaved());
    let cell = call(
        &mut doc,
        &mut env,
        json!({"op": "cell_get", "cell": [65, 5]}),
    );
    assert_eq!(cell["way"], "walkable");
    let history = call(&mut doc, &mut env, json!({"op": "history"}));
    let ops: Vec<&str> = history["journal"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["op"].as_str().unwrap())
        .collect();
    assert_eq!(ops, ["paint", "undo"]);
}

#[test]
fn tiles_are_laid_by_their_sets_pattern_and_the_nature_named() {
    let mut env = Fake::new("tiles", "claude");
    let mut doc = workspace::load(&env.project).unwrap();
    let sets = call(&mut doc, &mut env, json!({"op": "tiles_list"}));
    assert_eq!(sets["sets"][0]["tile_set"], 0);
    call(
        &mut doc,
        &mut env,
        json!({"op": "paint", "paint": {"layer": "tiles", "tile_set": 0, "nature": "stone road"},
            "shape": {"kind": "rectangle", "from": [8, 8], "to": [11, 11]}}),
    );
    let cell = call(
        &mut doc,
        &mut env,
        json!({"op": "cell_get", "cell": [9, 10]}),
    );
    assert_eq!(cell["nature"], "stone road");
    assert_eq!(cell["changed_since_save"], true);
    let diff = call(&mut doc, &mut env, json!({"op": "diff"}));
    assert_eq!(diff["unsaved_areas"][0]["from"], json!([8, 8]));
}

#[test]
fn limits_and_confirmations_hold_and_bad_requests_are_told() {
    let mut env = Fake::new("limits", "claude");
    let mut doc = workspace::load(&env.project).unwrap();
    let huge = json!({"op": "paint", "paint": {"layer": "settlement"},
        "shape": {"kind": "rectangle", "from": [0, 0], "to": [300, 300]}});
    let refused = run(&mut doc, &mut env, &huge).unwrap_err();
    assert!(refused.contains("confirm_large"), "{refused}");
    let revert = run(&mut doc, &mut env, &json!({"op": "revert"})).unwrap_err();
    assert!(revert.contains("confirm"), "{revert}");
    let typo = run(
        &mut doc,
        &mut env,
        &json!({"op": "paint", "paint": {"layer": "tiles", "tile_sett": 3}, "shape": {"kind": "brush", "at": [1, 1]}}),
    );
    assert!(typo.unwrap_err().contains("tile_sett"));
    let water = run(
        &mut doc,
        &mut env,
        &json!({"op": "paint", "paint": {"layer": "ground", "nature": "water A"}, "shape": {"kind": "brush", "at": [1, 1]}}),
    );
    assert!(water.unwrap_err().contains("water"));
    let unknown = run(&mut doc, &mut env, &json!({"op": "fly"})).unwrap_err();
    assert!(unknown.contains("fly"), "{unknown}");
    // A project that keeps saves for people.
    env.project.meta.agents_may_save = false;
    call(
        &mut doc,
        &mut env,
        json!({"op": "paint", "paint": {"layer": "settlement"}, "shape": {"kind": "brush", "at": [1, 1]}}),
    );
    let save = run(&mut doc, &mut env, &json!({"op": "save"})).unwrap_err();
    assert!(save.contains("person"), "{save}");
    env.project.meta.agents_may_save = true;
    let saved = call(&mut doc, &mut env, json!({"op": "save"}));
    assert_eq!(saved["saved"], json!([[0, 0]]));
    assert!(!doc.unsaved());
}

#[test]
fn the_land_rises_across_areas_and_water_lies_in_steps_to_undo() {
    let mut env = Fake::new("land", "claude");
    let mut doc = workspace::load(&env.project).unwrap();
    // A hill over the border of the two areas.
    let hill = json!({"op": "terrain_raise", "shape": {"kind": "rectangle", "from": [62, 4], "to": [65, 7]},
        "amount": 20, "soft": 2});
    let mut tried = hill.clone();
    tried["dry_run"] = json!(true);
    let told = call(&mut doc, &mut env, tried);
    assert_eq!(told["areas"], json!([[0, 0], [1, 0]]));
    assert!(told["by_kind"]["heights"].as_u64().unwrap() > 16);
    assert!(!doc.unsaved());
    call(&mut doc, &mut env, hill);
    let top = call(
        &mut doc,
        &mut env,
        json!({"op": "cell_get", "cell": [64, 5]}),
    );
    assert_eq!(top["heights"], json!([20, 20, 20, 20]));
    assert_eq!(top["standing_heights"], json!([5, 5, 5, 5]));
    // The corner on the border, shared by both areas' cells.
    let left = call(
        &mut doc,
        &mut env,
        json!({"op": "cell_get", "cell": [63, 5]}),
    );
    assert_eq!(left["heights"][2], top["heights"][1]);
    let map = call(
        &mut doc,
        &mut env,
        json!({"op": "render", "from": [60, 5], "to": [67, 5], "mode": "heights", "format": "text"}),
    );
    assert!(
        map["map"].as_str().unwrap().contains("55666655"),
        "{}",
        map["map"]
    );
    // Flattened to its mean, smoothed, shaded.
    let flat = call(
        &mut doc,
        &mut env,
        json!({"op": "terrain_flatten", "shape": {"kind": "rectangle", "from": [60, 3], "to": [67, 8]}}),
    );
    assert!(flat["cells"].as_u64().unwrap() > 0);
    call(
        &mut doc,
        &mut env,
        json!({"op": "terrain_smooth", "shape": {"kind": "brush", "at": [64, 5], "size": 9}, "passes": 3, "strength": 1.0}),
    );
    call(
        &mut doc,
        &mut env,
        json!({"op": "light_paint", "shape": {"kind": "cells", "cells": [[10, 10]]}, "darken": 2}),
    );
    let shaded = call(
        &mut doc,
        &mut env,
        json!({"op": "cell_get", "cell": [10, 10]}),
    );
    assert_eq!(shaded["light"], json!([215, 215, 215, 215]));
    // A pond of swamp water, its area's first liquid set.
    let pond = call(
        &mut doc,
        &mut env,
        json!({"op": "water_paint", "shape": {"kind": "rectangle", "from": [20, 20], "to": [25, 25]},
            "depth": 20, "material": "swamp water"}),
    );
    assert_eq!(pond["liquids"][0]["after"], json!(["swamp water", "water"]));
    assert_eq!(pond["liquids_there"][0]["liquid_1"], "swamp water");
    let middle = call(
        &mut doc,
        &mut env,
        json!({"op": "cell_get", "cell": [22, 22]}),
    );
    assert_eq!(
        (
            middle["nature"].clone(),
            middle["way"].clone(),
            middle["heights"].clone()
        ),
        (
            json!("water A"),
            json!("arrows"),
            json!([-20, -20, -20, -20])
        )
    );
    let info = call(
        &mut doc,
        &mut env,
        json!({"op": "area_info", "area": [0, 0]}),
    );
    assert_eq!(info["liquid_1"], "swamp water");
    // Undone, the area's liquid is the first again; on disk too.
    call(&mut doc, &mut env, json!({"op": "undo"}));
    let info = call(
        &mut doc,
        &mut env,
        json!({"op": "area_info", "area": [0, 0]}),
    );
    assert_eq!(info["liquid_1"], "water");
    call(&mut doc, &mut env, json!({"op": "redo"}));
    let again = workspace::load(&env.project).unwrap();
    assert_eq!(again.sector((0, 0)).unwrap().liquids, [9, 0]);
    // Taken off by a fill from its middle.
    let dried = call(
        &mut doc,
        &mut env,
        json!({"op": "water_paint", "action": "remove", "nature": "grass", "shape": {"kind": "fill", "from": [22, 22]}}),
    );
    assert_eq!(dried["cells_covered"], 36, "{dried}");
    let middle = call(
        &mut doc,
        &mut env,
        json!({"op": "cell_get", "cell": [22, 22]}),
    );
    assert_eq!(
        (middle["nature"].clone(), middle["walkable"].clone()),
        (json!("grass"), json!(true))
    );
    // The arguments are checked.
    for bad in [
        json!({"op": "terrain_raise", "shape": {"kind": "brush", "at": [1, 1]}, "amount": 0}),
        json!({"op": "terrain_flatten", "shape": {"kind": "brush", "at": [1, 1]}, "height": 300}),
        json!({"op": "light_paint", "shape": {"kind": "brush", "at": [1, 1]}, "darken": 1, "light": 30}),
        json!({"op": "water_paint", "shape": {"kind": "brush", "at": [1, 1]}, "material": "milk"}),
        json!({"op": "water_paint", "shape": {"kind": "brush", "at": [1, 1]}, "action": "remove", "depth": 5}),
        json!({"op": "terrain_smooth", "shape": {"kind": "brush", "at": [1, 1]}, "soft": 9}),
    ] {
        assert!(run(&mut doc, &mut env, &bad).is_err(), "{bad}");
    }
    let ops: Vec<String> = history::journal(&env.project.history(), 20)
        .into_iter()
        .map(|e| e.op)
        .collect();
    assert!(ops.contains(&"terrain_smooth".to_owned()) && ops.contains(&"water_paint".to_owned()));
}

#[test]
fn every_tool_offered_is_an_operation_taken() {
    let examples: Vec<(&str, Value)> = vec![
        ("area_info", json!({"area": [0, 0]})),
        ("cell_get", json!({"cell": [1, 1]})),
        ("cells_query", json!({"from": [0, 0], "to": [3, 3]})),
        ("objects_list", json!({"from": [0, 0], "to": [3, 3]})),
        ("area_create", json!({"area": [2, 0], "dry_run": true})),
        (
            "area_set",
            json!({"area": [0, 0], "music": "wood01", "dry_run": true}),
        ),
        ("area_delete", json!({"area": [2, 0]})),
        (
            "region_copy",
            json!({"from": [0, 0], "to": [3, 3], "at": [70, 3], "parts": {"objects": false}}),
        ),
        (
            "stamp_save",
            json!({"from": [0, 0], "to": [3, 3], "name": "patch"}),
        ),
        ("stamp_apply", json!({"name": "patch", "at": [70, 3]})),
        ("stamp_delete", json!({"name": "patch"})),
        (
            "life_catalog",
            json!({"kind": "creature", "query": "wolf", "foe": true}),
        ),
        (
            "life_list",
            json!({"from": [0, 0], "to": [10, 10], "kind": "chest"}),
        ),
        (
            "creature_add",
            json!({"type": 7, "at": [5, 5], "count": 3, "level": 4, "dry_run": true}),
        ),
        (
            "item_add",
            json!({"type": 5000, "at": [6, 6], "dry_run": true}),
        ),
        (
            "chest_add",
            json!({"at": [7, 7], "items": [5001], "value": 300, "dry_run": true}),
        ),
        (
            "portal_add",
            json!({"from": [8, 8], "to": [70, 8], "dry_run": true}),
        ),
        ("life_move", json!({"ids": [99], "by": [1, 0]})),
        ("life_delete", json!({"ids": [99]})),
        (
            "object_place",
            json!({"type": TREE, "at": [5, 5], "dry_run": true}),
        ),
        (
            "object_move",
            json!({"select": {"objects": [{"cell": [5, 5]}]}, "by": [1, 0]}),
        ),
        (
            "object_copy",
            json!({"select": {"from": [0, 0], "to": [9, 9], "group": "tree"}, "by": [0, 2]}),
        ),
        (
            "object_delete",
            json!({"select": {"from": [0, 0], "to": [9, 9], "query": "fence"}}),
        ),
        ("tile_describe", json!({"tile_set": 0})),
        (
            "paint",
            json!({"paint": {"layer": "blocked", "way": "solid"}, "shape": {"kind": "brush", "at": [2, 2]}, "dry_run": true}),
        ),
        (
            "terrain_raise",
            json!({"shape": {"kind": "brush", "at": [2, 2]}}),
        ),
        (
            "terrain_lower",
            json!({"shape": {"kind": "brush", "at": [2, 2]}, "amount": 10}),
        ),
        (
            "terrain_smooth",
            json!({"shape": {"kind": "brush", "at": [2, 2], "size": 5}, "passes": 2}),
        ),
        (
            "terrain_flatten",
            json!({"shape": {"kind": "fill", "from": [2, 2]}}),
        ),
        (
            "light_paint",
            json!({"shape": {"kind": "brush", "at": [2, 2]}, "darken": 1}),
        ),
        (
            "water_paint",
            json!({"shape": {"kind": "brush", "at": [2, 2]}, "material": "swamp water"}),
        ),
        ("restore", json!({"backup": "none"})),
        ("render", json!({"from": [0, 0], "to": [3, 3]})),
        ("view", json!({"at": [3, 3]})),
        ("playtest", json!({"area": [0, 0]})),
        ("game_cell", json!({"cell": [3, 3]})),
    ];
    for tool in tools() {
        let name = tool["name"].as_str().unwrap();
        let mut request = examples
            .iter()
            .find(|(n, _)| *n == name)
            .map_or_else(|| json!({}), |(_, args)| args.clone());
        request["op"] = json!(name);
        let parsed: Result<Request, _> = serde_json::from_value(request.clone());
        assert!(parsed.is_ok(), "{name}: {request}: {:?}", parsed.err());
        assert!(tool["description"].as_str().is_some_and(|d| d.len() > 20));
        assert_eq!(tool["inputSchema"]["type"], "object");
    }
}

#[test]
fn objects_are_placed_scattered_moved_copied_and_taken_away_in_steps_to_undo() {
    let mut env = Fake::new("objects", "claude");
    let mut doc = workspace::load(&env.project).unwrap();
    // The catalog by an English word, with its pictures.
    let reply = run(
        &mut doc,
        &mut env,
        &json!({"op": "objects_catalog", "query": "tree", "picture": true}),
    )
    .unwrap();
    assert_eq!(reply.value["total"], 1);
    assert_eq!(reply.value["types"][0]["type"], TREE);
    assert_eq!(reply.value["types"][0]["blocks"], "solid");
    assert_eq!(reply.images.len(), 1);
    let rocks = call(
        &mut doc,
        &mut env,
        json!({"op": "objects_catalog", "group": "rocks"}),
    );
    assert_eq!(rocks["types"][0]["type"], ROCK);
    // One tree on a cell: tried, then placed.
    let place = json!({"op": "object_place", "type": TREE, "at": [70, 5]});
    let mut tried = place.clone();
    tried["dry_run"] = json!(true);
    let told = call(&mut doc, &mut env, tried);
    assert_eq!(
        (told["placed"].clone(), told["dry_run"].clone()),
        (json!(1), json!(true))
    );
    assert!(!doc.unsaved());
    let placed = call(&mut doc, &mut env, place);
    assert_eq!(placed["objects"], json!([{"cell": [70, 5], "slot": 0}]));
    assert_eq!(placed["cells_blocked"], 1);
    assert_eq!(placed["areas"], json!([[1, 0]]));
    let cell = call(
        &mut doc,
        &mut env,
        json!({"op": "cell_get", "cell": [70, 5]}),
    );
    assert_eq!(cell["way"], "solid");
    assert_eq!(cell["objects"][0]["group"], "tree");
    assert_eq!(cell["objects"][0]["slot"], 0);
    let map = call(
        &mut doc,
        &mut env,
        json!({"op": "render", "from": [68, 4], "to": [72, 6], "mode": "objects", "format": "text"}),
    );
    assert!(
        map["map"].as_str().unwrap().contains("..T.."),
        "{}",
        map["map"]
    );
    // A scatter of fences and rocks over a rectangle, the same for the same seed.
    let scatter = json!({"op": "object_place", "types": [FENCE, {"type": ROCK}],
        "shape": {"kind": "rectangle", "from": [2, 20], "to": [30, 40]}, "density": 0.3, "seed": 5});
    let mut tried = scatter.clone();
    tried["dry_run"] = json!(true);
    let first = call(&mut doc, &mut env, tried.clone());
    let again = call(&mut doc, &mut env, tried);
    assert_eq!(first["objects"], again["objects"]);
    let scattered = call(&mut doc, &mut env, scatter);
    let count = scattered["placed"].as_u64().unwrap();
    assert!((100..=300).contains(&count), "{count}");
    let listed = call(
        &mut doc,
        &mut env,
        json!({"op": "objects_list", "from": [0, 0], "to": [63, 63], "group": "wall", "limit": 1}),
    );
    let fences = listed["total"].as_u64().unwrap();
    assert!(fences > 0 && fences < count);
    assert_eq!(listed["truncated"], true);
    // The tree moved two cells right, then copied two cells down.
    let moved = call(
        &mut doc,
        &mut env,
        json!({"op": "object_move", "select": {"objects": [{"cell": [70, 5], "slot": 0}]}, "by": [2, 0]}),
    );
    assert_eq!(moved["moved"], 1);
    assert_eq!(
        (moved["cells_freed"].clone(), moved["cells_blocked"].clone()),
        (json!(1), json!(1))
    );
    assert_eq!(
        call(
            &mut doc,
            &mut env,
            json!({"op": "cell_get", "cell": [70, 5]})
        )["way"],
        "walkable"
    );
    let copied = call(
        &mut doc,
        &mut env,
        json!({"op": "object_copy", "select": {"from": [64, 0], "to": [80, 10], "type": TREE}, "by": [0, 2]}),
    );
    assert_eq!(copied["copied"], 1);
    assert_eq!(copied["objects"], json!([{"cell": [72, 7], "slot": 0}]));
    // The rocks of the region taken away.
    let removed = call(
        &mut doc,
        &mut env,
        json!({"op": "object_delete", "select": {"from": [0, 0], "to": [63, 63], "query": "rock"}}),
    );
    assert_eq!(removed["removed"].as_u64().unwrap(), count - fences);
    assert!(removed["cells_freed"].as_u64().unwrap() > 0);
    // Land raised under the copy lifts it; undone, it sinks back.
    let raised = call(
        &mut doc,
        &mut env,
        json!({"op": "terrain_raise", "shape": {"kind": "brush", "at": [72, 7]}, "amount": 20}),
    );
    assert_eq!(raised["objects_changed_in"], json!([[1, 0]]));
    assert_eq!(raised["objects_lifted"], 1);
    let undone = call(&mut doc, &mut env, json!({"op": "undo"}));
    assert_eq!(undone["label"], "terrain_raise");
    // Each edit one step; all undone, the areas are as they were.
    while call(&mut doc, &mut env, json!({"op": "undo"}))["done"] == json!(true) {}
    let left = call(
        &mut doc,
        &mut env,
        json!({"op": "objects_list", "from": [0, 0], "to": [127, 63]}),
    );
    assert_eq!(left["total"], 0);
    // What is refused.
    let refused = |doc: &mut Doc, env: &mut Fake, request: Value| {
        run(doc, env, &request).map(|_| ()).unwrap_err()
    };
    assert!(
        refused(
            &mut doc,
            &mut env,
            json!({"op": "object_place", "type": 1, "at": [3, 3]})
        )
        .contains("objects_catalog")
    );
    assert!(
        refused(
            &mut doc,
            &mut env,
            json!({"op": "object_place", "type": TREE})
        )
        .contains("give at")
    );
    assert!(
        refused(
            &mut doc,
            &mut env,
            json!({"op": "object_delete", "select": {"type": TREE}})
        )
        .contains("from and to")
    );
    assert!(
        refused(
            &mut doc,
            &mut env,
            json!({"op": "object_delete", "select": {"from": [0, 0], "to": [3, 3]}})
        )
        .contains("no object selected")
    );
    assert!(
        refused(
            &mut doc,
            &mut env,
            json!({"op": "object_move", "select": {"objects": [{"cell": [1, 1]}]}, "by": [0, 0]})
        )
        .contains("carries nothing")
    );
    assert!(
        refused(
            &mut doc,
            &mut env,
            json!({"op": "objects_list", "from": [0, 0], "to": [3, 3], "group": "cars"})
        )
        .contains("no group")
    );
    // Refused, they leave no step.
    assert_eq!(doc.depth(), (0, 6));
}

#[test]
fn areas_are_made_set_saved_and_taken_away_and_pieces_copied_and_stamped() {
    let mut env = Fake::new("areas", "claude");
    env.world.sectors[1].music = 6560;
    let mut doc = workspace::load(&env.project).unwrap();
    let listed = call(&mut doc, &mut env, json!({"op": "areas_list"}));
    assert_eq!(listed["next_id"], 3);
    assert_eq!(listed["music"].as_array().map(Vec::len), Some(2));
    // An area right of the two, tried, then made: like its neighbour, its ground that area's.
    let make = json!({"op": "area_create", "area": [2, 0]});
    let mut tried = make.clone();
    tried["dry_run"] = json!(true);
    let told = call(&mut doc, &mut env, tried);
    assert_eq!(told["areas_made"], json!([[2, 0]]));
    assert!(!doc.unsaved());
    let made = call(&mut doc, &mut env, make);
    assert_eq!(made["properties"]["id"], 3);
    assert_eq!(made["like"], json!([1, 0]));
    assert_eq!(made["reachable"], true);
    assert_eq!(made["nature"], "grass");
    assert!(doc.unsaved());
    // Its cells are the map's, to look at and paint.
    let cell = call(
        &mut doc,
        &mut env,
        json!({"op": "cell_get", "cell": [130, 5]}),
    );
    assert_eq!(cell["nature"], "grass");
    let info = call(
        &mut doc,
        &mut env,
        json!({"op": "area_info", "area": [2, 0]}),
    );
    assert_eq!(
        (info["exists"].clone(), info["made_by_map"].clone()),
        (json!(true), json!(true))
    );
    call(
        &mut doc,
        &mut env,
        json!({"op": "paint", "paint": {"layer": "blocked", "way": "solid"}, "shape": {"kind": "brush", "at": [130, 5]}}),
    );
    // Its music by number, then a music by name once an area plays it.
    let set = call(
        &mut doc,
        &mut env,
        json!({"op": "area_set", "area": [2, 0], "music": 6560, "region": 7}),
    );
    assert_eq!(set["properties"]["music_name"], "MUSIC_WOOD01");
    assert_eq!(set["areas_properties_changed"], json!([[2, 0]]));
    let named = call(
        &mut doc,
        &mut env,
        json!({"op": "area_set", "area": [0, 0], "music": "wood01"}),
    );
    assert_eq!(named["properties"]["music"], 6560);
    // Saved: the index with it and the record of the map's areas in the layer.
    let saved = call(&mut doc, &mut env, json!({"op": "save"}));
    assert!(saved["saved"].as_array().unwrap().contains(&json!([2, 0])));
    let index = std::fs::read_to_string(env.project.layer().join("world/world.ron")).unwrap();
    let world: World = ron::from_str(&index).unwrap();
    assert_eq!(world.sectors.len(), 3);
    assert_eq!(world.sectors[0].music, 6560);
    assert!(
        env.project
            .layer()
            .join("world/sectors/2-0.sector")
            .is_file()
    );
    let record = std::fs::read_to_string(env.project.layer().join("areas.ron")).unwrap();
    assert!(record.contains("made"), "{record}");
    assert!(!doc.unsaved());
    // Opened again, the saved index is the world's: the area is there, and still the map's.
    env.world = world;
    let mut doc = workspace::load(&env.project).unwrap();
    let info = call(
        &mut doc,
        &mut env,
        json!({"op": "area_info", "area": [2, 0]}),
    );
    assert_eq!(
        (info["exists"].clone(), info["made_by_map"].clone()),
        (json!(true), json!(true))
    );
    assert_eq!(info["region"], 7);
    let cell = call(
        &mut doc,
        &mut env,
        json!({"op": "cell_get", "cell": [130, 5]}),
    );
    assert_eq!(cell["way"], "solid", "{cell}");
    // The world's own areas stay; one the map made goes with confirm, and undo brings it back.
    let refuse = |doc: &mut Doc, env: &mut Fake, request: Value| {
        run(doc, env, &request).map(|_| ()).unwrap_err()
    };
    assert!(
        refuse(
            &mut doc,
            &mut env,
            json!({"op": "area_delete", "area": [0, 0], "confirm": true})
        )
        .contains("world's own")
    );
    assert!(
        refuse(
            &mut doc,
            &mut env,
            json!({"op": "area_delete", "area": [2, 0]})
        )
        .contains("confirm")
    );
    assert!(
        refuse(
            &mut doc,
            &mut env,
            json!({"op": "area_create", "area": [1, 0]})
        )
        .contains("already")
    );
    assert!(
        refuse(
            &mut doc,
            &mut env,
            json!({"op": "area_create", "area": [100, 0]})
        )
        .contains("grid")
    );
    let gone = call(
        &mut doc,
        &mut env,
        json!({"op": "area_delete", "area": [2, 0], "confirm": true}),
    );
    assert_eq!(gone["areas_taken_away"], json!([[2, 0]]));
    assert!(doc.entry((2, 0), &env.world).is_none());
    let saved = call(&mut doc, &mut env, json!({"op": "save"}));
    assert!(!doc.unsaved(), "{saved}");
    let index = std::fs::read_to_string(env.project.layer().join("world/world.ron")).unwrap();
    assert_eq!(ron::from_str::<World>(&index).unwrap().sectors.len(), 2);
    call(&mut doc, &mut env, json!({"op": "undo"}));
    assert!(doc.entry((2, 0), &env.world).is_some());
    assert!(doc.unsaved());
    // A rectangle copied into the new area, without its objects; then kept as a stamp and laid.
    let copied = call(
        &mut doc,
        &mut env,
        json!({"op": "region_copy", "from": [0, 0], "to": [9, 9], "at": [140, 10], "parts": {"objects": false}}),
    );
    assert_eq!(copied["laid"]["cells"], 100);
    assert_eq!(copied["areas"], json!([[2, 0]]));
    let kept = call(
        &mut doc,
        &mut env,
        json!({"op": "stamp_save", "from": [0, 0], "to": [3, 3], "name": "patch"}),
    );
    assert_eq!(kept["cells"], 16);
    let stamps = call(&mut doc, &mut env, json!({"op": "stamps_list"}));
    assert_eq!(stamps["stamps"][0]["name"], "patch");
    let laid = call(
        &mut doc,
        &mut env,
        json!({"op": "stamp_apply", "name": "patch", "at": [70, 30], "dry_run": true}),
    );
    assert_eq!(
        (laid["dry_run"].clone(), laid["laid"]["cells"].clone()),
        (json!(true), json!(16))
    );
    assert!(
        refuse(
            &mut doc,
            &mut env,
            json!({"op": "stamp_apply", "name": "patch", "at": [250, 30]})
        )
        .contains("outside")
    );
    assert!(
        refuse(
            &mut doc,
            &mut env,
            json!({"op": "stamp_delete", "name": "patch"})
        )
        .contains("confirm")
    );
    call(
        &mut doc,
        &mut env,
        json!({"op": "stamp_delete", "name": "patch", "confirm": true}),
    );
    assert_eq!(
        call(&mut doc, &mut env, json!({"op": "stamps_list"}))["stamps"],
        json!([])
    );
}

#[test]
fn the_maps_life_is_placed_moved_taken_away_saved_and_read_again() {
    let mut env = Fake::new("life", "claude");
    let mut doc = workspace::load(&env.project).unwrap();
    let found = call(
        &mut doc,
        &mut env,
        json!({"op": "life_catalog", "query": "wolf"}),
    );
    assert_eq!(found["creatures"]["types"][0]["type"], 7);
    assert_eq!(found["items"]["total"], 0);
    // A pack of three wolves on the free cells about one, tried, then placed.
    let pack = json!({"op": "creature_add", "type": 7, "at": [10, 10], "count": 3, "seed": 2});
    let mut tried = pack.clone();
    tried["dry_run"] = json!(true);
    let told = call(&mut doc, &mut env, tried);
    assert_eq!(told["life"]["placed"], 3);
    assert!(doc.life().placed.is_empty() && !doc.unsaved());
    let placed = call(&mut doc, &mut env, pack);
    assert_eq!(placed["placed"].as_array().unwrap().len(), 3);
    assert_eq!(placed["placed"][0]["at"], json!([10, 10]));
    assert_eq!(placed["placed"][0]["name"], "Grey wolf");
    assert!(doc.unsaved());
    let refuse = |doc: &mut Doc, env: &mut Fake, request: Value| {
        run(doc, env, &request).map(|_| ()).unwrap_err()
    };
    // One thing a cell, on walkable ground of an area, of a type the game places.
    assert!(
        refuse(
            &mut doc,
            &mut env,
            json!({"op": "item_add", "type": 5000, "at": [10, 10]})
        )
        .contains("holds")
    );
    assert!(
        refuse(
            &mut doc,
            &mut env,
            json!({"op": "item_add", "type": 5000, "at": [10, 900]})
        )
        .contains("no area")
    );
    assert!(
        refuse(
            &mut doc,
            &mut env,
            json!({"op": "item_add", "type": 4, "at": [12, 12]})
        )
        .contains("no item type")
    );
    call(
        &mut doc,
        &mut env,
        json!({"op": "paint", "paint": {"layer": "blocked", "way": "solid"}, "shape": {"kind": "cells", "cells": [[20, 20]]}}),
    );
    assert!(
        refuse(
            &mut doc,
            &mut env,
            json!({"op": "creature_add", "type": 7, "at": [20, 20]})
        )
        .contains("walked")
    );
    assert!(
        refuse(
            &mut doc,
            &mut env,
            json!({"op": "chest_add", "at": [21, 21]})
        )
        .contains("gives")
    );
    let chest = call(
        &mut doc,
        &mut env,
        json!({"op": "chest_add", "at": [21, 21], "items": [5001], "value": 300}),
    );
    assert_eq!(chest["placed"][0]["type"], 5210);
    call(
        &mut doc,
        &mut env,
        json!({"op": "item_add", "type": 5001, "at": [22, 21]}),
    );
    let portal = call(
        &mut doc,
        &mut env,
        json!({"op": "portal_add", "from": [30, 30], "to": [100, 30]}),
    );
    let portal_id = portal["placed"][0]["id"].as_u64().unwrap();
    // Moved and taken away by id; undone, it is back.
    let moved = call(
        &mut doc,
        &mut env,
        json!({"op": "life_move", "ids": [portal_id], "by": [0, 2]}),
    );
    assert_eq!(moved["life"]["changed"], 1);
    let listed = call(
        &mut doc,
        &mut env,
        json!({"op": "life_list", "kind": "portal"}),
    );
    assert_eq!(listed["placed"][0]["at"], json!([30, 32]));
    assert_eq!(listed["placed"][0]["to"], json!([100, 32]));
    let gone = call(
        &mut doc,
        &mut env,
        json!({"op": "life_delete", "from": [0, 0], "to": [15, 15], "kind": "creature"}),
    );
    assert_eq!(gone["life"]["taken_away"], 3);
    assert_eq!(doc.life().placed.len(), 3);
    call(&mut doc, &mut env, json!({"op": "undo"}));
    assert_eq!(doc.life().placed.len(), 6);
    // Kept unsaved on disk at every step, then saved into the layer, where the game reads it.
    assert!(env.project.unsaved().join(crate::life::FILE).is_file());
    let valid = call(&mut doc, &mut env, json!({"op": "validate"}));
    assert_eq!(valid["life"], json!([]));
    call(&mut doc, &mut env, json!({"op": "save"}));
    assert!(!doc.unsaved());
    assert!(!env.project.unsaved().join(crate::life::FILE).exists());
    let text = std::fs::read_to_string(env.project.layer().join(crate::life::FILE)).unwrap();
    let saved = crate::life::Life::parse(&text).unwrap();
    assert_eq!(saved.placed.len(), 6);
    let reread = workspace::load(&env.project).unwrap();
    assert_eq!(reread.life(), doc.life());
    // The records the game makes of it: three creatures, a chest and an item; a portal both ways.
    let made = crate::life::records(doc.life());
    assert_eq!(made.records.len(), 5);
    assert_eq!(made.fills.len(), 1);
    assert_eq!(made.ways.len(), 2);
}
