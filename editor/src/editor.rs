//! The map editor (`--editor`): the world drawn by the game's own renderer as the camera moves
//! over it, with a map project's changed files before the game's (`opensacred_mapedit`). Its
//! camera (`camera`), the sectors in view (`view`), what the pointer is over and what a click
//! chose (`pick`), the overlays over the cells (`overlays`), the world overview (`worldmap`), its
//! bars and inspector (`ui`), the tools that paint the ground (`tools`), shape the land (`land`)
//! and place, move and take away the objects (`objects`), make areas and set their properties
//! (`areas`), copy, paste and stamp regions (`stamps`), place creatures, items, chests and
//! portals (`life`), and their panel (`palette`, `thumbs`,
//! `tiles`), the edits, their history and saving (`edits`), the agents' operations and the views
//! drawn for them (`agent`), playing the map (`playtest`) and its console commands (`commands`).
//!
//! The editor holds the project's lock while it runs (`opensacred_mapedit::workspace`), its port
//! in it, so that the agents' tools send it their operations instead of writing the files
//! themselves.

mod agent;
mod areas;
mod camera;
mod commands;
mod edits;
mod land;
mod life;
mod objects;
mod overlays;
mod palette;
mod pick;
mod playtest;
mod stamps;
mod thumbs;
mod tiles;
mod tools;
mod ui;
mod view;
mod worldmap;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use bevy::prelude::*;
use opensacred_data::converted::{Converted, MARK};
use opensacred_mapedit::doc::YOU;
use opensacred_mapedit::launch::OPENED_BY;
use opensacred_mapedit::project::Project;
use opensacred_mapedit::workspace::{self, Holder, Lock};

use crate::game::AppState;

pub use agent::call as agent_call;
pub use commands::{EdCommand, execute};
#[cfg(test)]
pub(crate) use overlays::{Tint, material as overlay_material, tint_mesh};
pub use view::ready;

/// The sector that the editor opens at unless told: the village where the Gladiator starts.
const START: (u32, u32) = (51, 42);

/// What the editor runs on.
#[derive(Debug, Clone)]
pub struct Config {
    project: Project,
    assets: PathBuf,
    /// The converter's version of the assets.
    version: String,
    at: (u32, u32),
    /// The project's lock, held while the editor runs.
    lock: Arc<Lock>,
}

impl Config {
    /// The project in `project`, made there if there is none, on the assets at `assets`, opened
    /// at the sector `at`, its lock taken for an editor that takes operations on `port`.
    pub fn open(project: &Path, assets: &Path, at: Option<(u32, u32)>, port: u16) -> Result<Self> {
        let version = std::fs::read_to_string(assets.join(MARK))
            .ok()
            .and_then(|text| ron::from_str::<Converted>(&text).ok())
            .map_or_else(|| "unknown".to_owned(), |mark| mark.version);
        let project = std::path::absolute(project)
            .map_err(|e| anyhow!("resolving {}: {e}", project.display()))?;
        let mut project = Project::open_or_create(&project, &version)?;
        project.remember(assets, std::env::current_exe().ok().as_deref())?;
        // Who opened it: a person, or an agent's tool that started it.
        let author = std::env::var(OPENED_BY)
            .ok()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| YOU.to_owned());
        let me = Holder::me("editor", &author, Some(port));
        let lock = match workspace::lock_waiting(&project, &me, Duration::from_secs(10))? {
            Ok(lock) => lock,
            Err(Some(holder)) if holder.kind == "editor" => bail!(
                "{}: this map is open in another editor already (process {})",
                project.root().display(),
                holder.pid
            ),
            Err(holder) => bail!(
                "{}: the map is busy: {} holds it",
                project.root().display(),
                holder.map_or_else(|| "another program".to_owned(), |h| h.author)
            ),
        };
        Ok(Self {
            project,
            assets: assets.to_owned(),
            version,
            at: at.unwrap_or(START),
            lock: Arc::new(lock),
        })
    }

    /// The project's layer of changed files, which the game's files are read under.
    pub fn layer(&self) -> PathBuf {
        self.project.layer()
    }
}

/// The editor open.
#[derive(Resource, Debug, Clone)]
pub struct Editor {
    pub project: Project,
    pub assets: PathBuf,
    /// The converter's version of the assets.
    pub version: String,
    /// The project's lock, held while the editor runs and let go with it.
    _lock: Arc<Lock>,
}

/// The map editor, added for a run with `--editor` alone.
pub struct EditorPlugin(Config);

impl EditorPlugin {
    pub fn new(config: Config) -> Self {
        Self(config)
    }
}

impl Plugin for EditorPlugin {
    fn build(&self, app: &mut App) {
        let config = &self.0;
        app.insert_resource(Editor {
            project: config.project.clone(),
            assets: config.assets.clone(),
            version: config.version.clone(),
            _lock: Arc::clone(&config.lock),
        })
        .add_plugins((
            camera::CameraPlugin(config.at),
            view::ViewPlugin,
            pick::PickPlugin,
            overlays::OverlaysPlugin,
            worldmap::WorldMapPlugin,
            ui::UiPlugin,
            playtest::PlaytestPlugin,
            edits::EditsPlugin,
            tiles::TilesPlugin,
            thumbs::ThumbsPlugin,
            tools::ToolsPlugin,
            land::LandPlugin,
            objects::ObjectsPlugin,
            palette::PalettePlugin,
            agent::AgentPlugin,
        ))
        .add_plugins((areas::AreasPlugin, life::LifePlugin, stamps::StampsPlugin));
    }
}

/// Whether the process is the editor.
pub fn open(world: &World) -> bool {
    world
        .get_resource::<State<AppState>>()
        .is_some_and(|state| *state.get() == AppState::Editor)
}
