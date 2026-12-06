//! The map editor's data and operations, with no engine: the world's coordinates, the areas a
//! map makes and their properties (`areas`), what a cell or an object is, the tile sets the ground is painted with and their descriptions, what the tools
//! paint and how they shape the land's heights, light and liquids, the objects' catalog and how
//! they are placed, moved and taken away (`objects`), pieces of the map copied and kept as
//! stamps (`pieces`), the life a map adds, its creatures, items, chests and portals (`life`), the
//! edits' history and their checks, a map
//! project's files and its shared working state, the operations that every way in runs (`ops`)
//! and their place without the editor's window (`headless`), diagram maps, and reaching an editor
//! or a game that runs. The game
//! crate's `editor` module draws and drives it; the program `opensacred-mapedit` serves it to
//! agents and scripts.

pub mod areas;
pub mod catalog;
pub mod coords;
pub mod describe;
pub mod doc;
pub mod headless;
pub mod history;
pub mod inspect;
pub mod launch;
pub mod life;
pub mod objects;
pub mod ops;
pub mod paint;
pub mod pieces;
pub mod project;
pub mod relief;
pub mod rpc;
pub mod schematic;
pub mod store;
pub mod validate;
pub mod workspace;
