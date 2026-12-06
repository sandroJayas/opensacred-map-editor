---
name: mapedit
description: Edit an OpenSacred map project yourself through opensacred-mapedit - its MCP server or its command line - look at the world (cells, areas, objects, tile sets, diagram maps, true views), paint the ground (tiles, blends, blocked cells, ground type, settlement), shape the land (raise, lower, smooth, flatten, light, water and lava) over shapes, place, scatter, move, copy and take away objects (trees, bushes, rocks, fences, ground details), make new areas and set their music, region and weather, copy regions with their buildings and keep them as stamps, add creatures, monster groups, items, chests and portals, undo, check, save, and confirm the result in the game. Use when asked to change a map, to make a road, a fence, a field, a clearing, a hill, a valley, a pond, a river or a forest, to plant trees or clear them, to add land where the world has none, to copy a village or a house, to add monsters, characters, loot or a portal, or to check what a map's cells and objects are.
---

# Editing a map as an agent

A map project is a folder (the OpenSacred map editor's guide, `docs/guide.md` of its repository) that the map editor and `opensacred-mapedit` share: its saved changes (`layer/`), its unsaved ones (`unsaved/`, kept at every step), its history and journal (`history/`), and a lock that one writer holds at a time. Every operation is the same through each way in, under the same rules: an edit is one step to undo, made and journaled in your name; nothing outside the project folder is written.

## Connect

- **MCP** (Claude Code, Claude Desktop): the server is `opensacred-mapedit --project <project> --author <your name> mcp`; ask the person before adding it to Claude Code's settings (`claude mcp add opensacred-maps -- <program> --project <project> mcp`). Its tools are the operations below, with their arguments' schemas.
- **Command line**: `opensacred-mapedit --project <project> --author <name> call '<request>'` runs one operation, `{"op": NAME, …arguments}`, and prints its JSON; pictures are written as files (`--out DIR`, the project's `cache/pictures/` by default) and their paths given. `opensacred-mapedit --project <project> tools` lists every operation with its schema. The first call on a project that the editor never opened needs `--assets <converted assets>`.

If the editor has the project open, operations go to it and the person sees them live, marked with your name on its status line; otherwise they run on the files. Games (`playtest`, `game_cell`, `game_quit`) run as processes of their own either way.

## Work in this order

1. `describe` once: the coordinates (a cell is `[x, y]` of the whole world; an area is `[x, y]` of the 100 × 100 grid, 64 × 64 cells; cell `[x, y]` lies in area `[x / 64, y / 64]`), the ground types with their letters and colours, the layers, the shapes and the limits. `project_status`: what is unsaved, the undo depth, who holds the lock, whether agents may save.
2. Look before you paint: `area_info`, `cells_query` (find cells by ground type, way, tile set, settlement, door, special code, blends, changed), `objects_list` (each object's cell and slot, type, name and group; filter by `type`, `group` or `query`), `render` with `format: "text"` (a character a cell, a line a row) or a PNG (`mode`: tiles, ground, blocked, heights, changes, settlement, objects). These maps are seen from straight above, x to the right and y down; the game's screen turns them 45 degrees.
3. Choose the art: `tiles_list` (`kind` ground, blend, decal or mask; `nature`; `colour`, a colour's name such as "green", "dark" or "sand"), `tile_describe` for a set's 16 tiles.
4. Paint with `paint`: `paint` says what (`layer` tiles with `tile_set` or `tile` or `look_from`; blends with a `mask`, or `erase`; blocked with `way` walkable, arrows or solid; ground with `nature`; settlement), `shape` says where (`cells`, `rectangle`, `line` with `width`, `polygon`, `fill` from a cell, `brush`, `stroke`). Try it with `dry_run: true` first; more than 65,536 cells needs `confirm_large`. Stairs, doors, teleports and entrances keep their codes; cells under water keep their nature, which only `water_paint` changes.
5. Shape the land over the same shapes: `terrain_raise` and `terrain_lower` (`amount` in pixels, steps of 5), `terrain_smooth` (`strength`, `passes`), `terrain_flatten` (`height`, else the shape's mean), `light_paint` (`light` a level, 255 full; or `darken`/`lighten` steps of 20; or `smooth`), `water_paint` (`action` add with `depth`, `slot` 1 or 2, `walkable` for a ford, `material` such as "water", "swamp water" or "lava a"; or remove with `nature`, the ground left). Heights and light belong to the corners between cells; `soft` (0 to 8) eases an edit out past the shape. Heights run from -125 to 125 pixels and the world holds only gentle relief: 5 to 20 is a rise, 40 a steep bank. Buildings' corners stay unless `keep_buildings: false`; trees and other objects on the land rise and sink with it. `area_info` tells an area's lowest and highest ground and its two liquids; `describe` lists the 14 liquid materials.
6. Place scenery: `objects_catalog` finds the types (`query` in English words such as tree, bush, flower, rock, fence, barrel, or the makers' mostly German names; `group` tree, plant, rock, wall, detail, building or other; `picture: true` for a sheet of their pictures, 8 a row). `object_place` puts one `type` on a cell (`at`), or scatters `types` over a `shape` at a `density` (default 0.2 of the free cells; `seed` for another pattern); a ground detail's type takes a `variant`. `object_move` and `object_copy` carry objects `by` whole cells, `object_delete` takes them away; their `select` names `objects` by `{cell, slot}` from `objects_list`, or every object of a region `from`..`to`, of a `type`, `group` or `query`. An object stands on its cell's ground, with its type's ground decals (a tree's trunk base and roots, `ground_decals` in the catalog), and blocks the cells its type blocks (a tree its trunk's, solid; a fence its own, arrows fly over) unless `block: false`; taken away, it takes its decals off and frees its cells unless `unblock: false`, another object holds them or it stood in a forest, whose floor stays blocked. A building's own objects are never taken, and nothing goes into a building's cells. More than 5,000 objects in one edit needs `confirm_large`.
7. New land and copies: `areas_list` names the values the world's areas take (musics with their names and how many areas play them, regions, weathers, ambiences), the next id and the areas the map made. `area_create` makes an area on an empty place of the grid (`area`), like the area beside it unless `like` names one: its music, region, weather and liquids, its commonest ground laid flat and fully lit, its border meeting the land about it; then paint, shape and plant it like any other. `area_set` changes an area's `music` (a number, or a name such as "wood01"), `region`, `weather_from` (another area's), `ambience` and `dungeon`. `area_delete` takes away an area the map made (`confirm`; the world's own stay). `region_copy` lays a rectangle `from`..`to` (up to 256 cells a side) with its top corner `at` another cell, with its objects and the buildings wholly in it (`buildings: false` leaves them); `parts` chooses what it lays (`ground`, `heights`, `light`, `ways`, `objects`, all by default). It is refused over a building's cells or where a building would cross an area's border. `stamp_save` keeps a rectangle under a `name`, `stamps_list` lists them, `stamp_apply` lays one `at` a cell with the same `parts`, `stamp_delete` takes one away (`confirm`).
8. Life: `life_catalog` finds the types by name (`kind` creature, item or chest; `query` words; `foe` true for the creatures that attack the heroes as they are made). `creature_add` places a creature on a walkable cell, or a group of `count` (up to 30) on the free cells about it, with `level` (else its area's, by the hero's), `boss`, `hostile` (else as its type), `heading`. `item_add` lays an item the hero may take; `chest_add` sets a chest that gives `items` (types), a `value` (a run of random items and gold, as the world's chests) and `randoms`. `portal_add` takes the hero from a cell to another (`both_ways` by default); place an object on its cells to show it. `life_list`, `life_move` and `life_delete` name things by id. One thing a cell. The game makes them as a game starts or loads: a creature once per game (killed, it stays dead), an item until taken, a chest until opened. A game of a map with life runs only on this build.
9. Check: `render` with `mode: "changes"`, `"blocked"`, `"heights"` or `"light"`, `diff`, `validate`; a true view as the game draws it with `view` (`at`, `zoom`, `width`, `height`, `tint`), which needs the editor: `editor_open` (hidden unless `visible`), then `view`, then `editor_close`.
10. Confirm in the game: `playtest` with an `area` (hidden, muted), then `game_cell` for the cells that matter (walkable or not, their ground), then `game_quit`.
11. `undo` and `redo` take steps back and forth, whoever made them; `history` tells who did what. `save` when the person asked for it: every area is checked and the files it replaces are backed up (`backups`, `restore`). Never `revert` (it drops everyone's unsaved changes) without the person's word; it needs `confirm`.

## Example: a road and a fenced field

```text
describe
tiles_list {"kind": "ground", "nature": "stone road", "limit": 5}
paint {"paint": {"layer": "tiles", "tile_set": 870}, "shape": {"kind": "line", "from": [3225, 2590], "to": [3245, 2590], "width": 2}, "dry_run": true}
paint {"paint": {"layer": "tiles", "tile_set": 870}, "shape": {"kind": "line", "from": [3225, 2590], "to": [3245, 2590], "width": 2}}
paint {"paint": {"layer": "blocked", "way": "arrows"}, "shape": {"kind": "rectangle", "from": [3228, 2594], "to": [3238, 2594]}}
render {"from": [3222, 2586], "to": [3248, 2597], "mode": "blocked", "format": "text"}
playtest {"area": [50, 40]}
game_cell {"cell": [3233, 2594]}      # "not walkable, flown over": the fence holds
game_quit
```

## Example: a hill and a pond

```text
area_info {"area": [50, 40]}                       # its heights and its liquids
terrain_raise {"shape": {"kind": "brush", "at": [3240, 2600], "size": 5}, "amount": 30, "soft": 4, "dry_run": true}
terrain_raise {"shape": {"kind": "brush", "at": [3240, 2600], "size": 5}, "amount": 30, "soft": 4}
terrain_smooth {"shape": {"kind": "brush", "at": [3240, 2600], "size": 11}, "passes": 2}
water_paint {"shape": {"kind": "polygon", "points": [[3250, 2590], [3258, 2588], [3260, 2596], [3252, 2598]]}, "depth": 15}
light_paint {"shape": {"kind": "brush", "at": [3254, 2593], "size": 9}, "darken": 1, "soft": 2}
render {"from": [3232, 2582], "to": [3266, 2606], "mode": "heights", "format": "text"}
```

## Example: a small wood and a fence

```text
objects_catalog {"query": "tree", "limit": 8, "picture": true}
object_place {"types": [8879, 8876, 8877], "shape": {"kind": "polygon", "points": [[3222, 2588], [3236, 2586], [3238, 2600], [3224, 2602]]}, "density": 0.15, "dry_run": true}
object_place {"types": [8879, 8876, 8877], "shape": {"kind": "polygon", "points": [[3222, 2588], [3236, 2586], [3238, 2600], [3224, 2602]]}, "density": 0.15}
objects_catalog {"query": "fence", "limit": 5}
object_place {"type": <a fence's type>, "at": [3240, 2590]}
object_copy {"select": {"objects": [{"cell": [3240, 2590]}]}, "by": [1, 0]}
render {"from": [3218, 2582], "to": [3248, 2606], "mode": "objects", "format": "text"}
```

## Example: a new area east of the map, with a copied farmhouse

```text
areas_list
area_create {"area": [52, 42], "dry_run": true}
area_create {"area": [52, 42]}                       # like the area beside it
area_set {"area": [52, 42], "music": "wood01", "region": 7}
stamp_save {"from": [3290, 2700], "to": [3305, 2712], "name": "farmhouse"}
stamp_apply {"name": "farmhouse", "at": [3340, 2700], "dry_run": true}
stamp_apply {"name": "farmhouse", "at": [3340, 2700]}
render {"from": [3328, 2688], "to": [3391, 2751], "mode": "objects", "format": "text"}
```

## Example: wolves in the new area, a guard, a chest and a portal home

```text
life_catalog {"kind": "creature", "query": "wolf", "foe": true}
creature_add {"type": <a wolf's type>, "at": [3610, 2790], "count": 5, "dry_run": true}
creature_add {"type": <a wolf's type>, "at": [3610, 2790], "count": 5}
life_catalog {"kind": "creature", "foe": false, "query": "guard"}
creature_add {"type": <a guard's type>, "at": [3600, 2768], "hostile": false}
chest_add {"at": [3605, 2785], "value": 500, "randoms": 2}
portal_add {"from": [3592, 2760], "to": [3290, 2715]}
life_list {}
playtest {"area": [56, 43]}
```

## Don'ts

- Do not edit the project's files by hand while an editor or a tool may hold it: go through the operations.
- Do not close an editor that a person opened (`editor_close` refuses without `confirm`); ask them.
- Do not save or revert without the person's word, unless they asked you to.
