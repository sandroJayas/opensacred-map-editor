# OpenSacred Map Editor

A map editor for [OpenSacred](https://github.com/zarcsis/OpenSacred), the open-source engine for Sacred Gold.
Edit the world of Ancaria in a window that draws it as the game does, or let an AI agent edit it for you through the Model Context Protocol (MCP), then play your map.

This is an unofficial tool, made beside OpenSacred and not part of it.
It contains no game files: you need your own copy of Sacred Gold, converted by OpenSacred's converter.

![A new area east of the starting village: a farmhouse copied twice from the village, a road, firs and bushes](docs/screenshots/new-area.jpg)
*A new area made on the world's empty grid, a farmhouse of the starting village stamped twice, a road painted, firs and bushes scattered: all made with `opensacred-mapedit`'s operations, the ones agents use.*

## What you can do

- **Ground:** paint tile sets by the world's own patterns, blends and decals, blocked cells, ground types and settlements; brush, rectangle, fill and eyedropper.
- **Landscape:** raise, lower, smooth and flatten the land, paint light and shade, lay and drain water and lava.
- **Scenery:** place, scatter, move, copy and remove trees, bushes, rocks, fences and ground details from a catalog with pictures and search; objects follow the land.
- **New areas:** make new areas on the world's empty grid, set their music, region and weather, copy regions with their buildings, and keep them as stamps.
- **Life:** add monsters and characters, groups of them, items on the ground, chests with loot, and portals.
- **Safety:** every edit is a step to undo, kept on disk; saves are checked and backed up; a journal records who changed what.
- **Agents:** the same operations headless, through a command line and an MCP server (53 tools), with diagram maps and true views to check the work.

The [guide](docs/guide.md) tells everything in detail.

## Screenshots

| | |
|---|---|
| ![The Objects palette: trees with their pictures, a search and groups](docs/screenshots/objects.jpg) | ![The Life palette: wolves found by a search, a group's size, level and side, and the guard chosen](docs/screenshots/life.jpg) |
| **Objects:** the world's trees, bushes, rocks and fences with their pictures, by search and group; the brush places or scatters them. | **Life:** creatures by name, placed alone or as a group, of a level and a side; items, chests and portals beside them. |
| ![The Areas panel: a new area's music, region, weather and ambience](docs/screenshots/areas.jpg) | ![The blocked cells tinted red over the world](docs/screenshots/blocked-overlay.jpg) |
| **Areas:** a new area's music, region, weather and ambience, each stepped through the values the world uses. | **Overlays:** the cells that block walkers, here tinted red; heights, ground types and special codes too. |

## How it is made

The editor has two parts:

| Part | What it is |
|---|---|
| `crates/opensacred-mapedit` | The core: the map's data and every operation, with no engine, and the program `opensacred-mapedit` (command line and MCP server). It builds on its own, taking OpenSacred's `opensacred-data` and `opensacred-rules` crates from GitHub. |
| `editor/` | The editor's window and the map's life in the game. They run inside OpenSacred's game, reusing its renderer and rules: the sources in `editor/src`, and their hooks in the game's own files in `editor/opensacred-game.patch`. |

`scripts/build-editor.sh` clones OpenSacred at the revision in `editor/OPENSACRED_REV`, puts the editor in, and builds `opensacred-map-editor`, OpenSacred's game with the editor, and `opensacred-mapedit`.
Your normal OpenSacred stays as it is.

## Requirements

- Your own **Sacred Gold 2.28** (English, GOG or Steam), converted by **OpenSacred**: follow OpenSacred's README to install it and run its converter. The editor reads the converted assets (on Windows `%LOCALAPPDATA%\OpenSacred\assets` by default).
- What **OpenSacred's build** needs: [rustup](https://rustup.rs/) (the toolchain of `rust-toolchain.toml` installs itself), CMake, and on Windows the Visual Studio Build Tools; see OpenSacred's README, "Requirements". On Linux, `libasound2-dev`, `libudev-dev` and `pkg-config`.
- **git** and **bash** (on Windows, Git Bash).

## Build

```bash
scripts/build-editor.sh
```

The first build takes a while (OpenSacred and its dependencies, some 15 to 25 minutes); the programs land in `dist/`.
`--debug` makes a quicker debug build.

Only the agents' program, without the window:

```bash
cargo install --git https://github.com/sandroJayas/opensacred-map-editor opensacred-mapedit
```

## Use

Edit a map; the project folder is made on the first run, and your changes stay in it:

```bash
dist/opensacred-map-editor --assets <converted assets> --editor <project folder>
```

Play it, with the map's changes over the world (keep its saves apart from your normal games with `--settings` and a folder of their own):

```bash
dist/opensacred-map-editor --assets <converted assets> --mod <project folder>/layer
```

In the editor, M shows the world map, 1 to 9, 0, - and = choose what the tools paint, and P, U, F, I and V choose the tool; the [guide](docs/guide.md) lists every key and console command.
A map that adds life (creatures, chests, portals) plays only on `opensacred-map-editor`, not on the normal game.

## Agents

`opensacred-mapedit --project <project folder> --author <name> mcp` serves the editor's operations over MCP.
With [Claude Code](https://claude.com/claude-code):

```bash
claude mcp add opensacred-maps -- <path>/opensacred-mapedit --project <project folder> --author claude mcp
```

Copy [skills/mapedit](skills/mapedit/SKILL.md) into your `~/.claude/skills/` so that Claude Code knows how to use it.
If the editor is open on the same project, the agent's changes appear in it live; otherwise they are made on the project's files.
`opensacred-mapedit --project <project folder> tools` lists the operations and their arguments, and `call '{"op": ...}'` runs one from a script.

## Updating to a newer OpenSacred

The editor is built against the OpenSacred revision in `editor/OPENSACRED_REV`, and the converted assets should come from the same version.
To move on, change the revision in `editor/OPENSACRED_REV` and in the root `Cargo.toml`, run `scripts/build-editor.sh`, and refresh `editor/opensacred-game.patch` where OpenSacred's files changed under it.

## Legal

The repository holds no game files and no converted assets, and quotes none of the game's texts; the editor reads your own converted copy.
The screenshots in `docs/screenshots` show the game's world as the editor draws it, to illustrate the tool.
Sacred and Ancaria belong to their owners; this project is not affiliated with them.

## License

MIT OR Apache-2.0, at your choice, as OpenSacred: [LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE).
`editor/opensacred-game.patch` carries parts of OpenSacred's own code, under OpenSacred's license.
