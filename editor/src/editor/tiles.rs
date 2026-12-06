//! The world's tile sets for the editor's palette (`opensacred_mapedit::catalog`): mined off the
//! main thread from every sector the first time, their colours worked out from their sheets
//! (`describe`), some ten seconds, and kept in the project's cache for the assets' version after,
//! where the agents' tools find them too.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use opensacred_mapedit::catalog::{self, Catalog, Miner};
use opensacred_mapedit::describe;

use super::Editor;
use crate::game::{AppState, Data};
use crate::sectors::Shared;
use crate::terrain;

/// The tile sets, once mined.
#[derive(Resource, Default)]
pub struct Tiles {
    pub catalog: Option<Arc<Catalog>>,
    task: Option<Task<Result<Catalog>>>,
    pub failed: Option<String>,
}

/// The catalog cached in `cache` for assets of `version`, else mined from the world's sectors,
/// coloured, and cached there.
fn load_or_mine(cache: &Path, shared: &Shared, version: &str) -> Result<Catalog> {
    if let Some(catalog) = catalog::cached(cache, version) {
        return Ok(catalog);
    }
    let mut miner = Miner::default();
    for entry in &shared.world.sectors {
        let sector = terrain::read_sector(&shared.assets, &shared.world, (entry.x, entry.y))?
            .ok_or_else(|| anyhow!("no sector {},{}", entry.x, entry.y))?;
        miner.add(&sector);
    }
    let mut catalog = miner.finish(version);
    let dir = shared.assets.join("world");
    describe::colour_all(&mut catalog, |sheet| {
        let name = shared.world.sheets.get(usize::try_from(sheet).ok()?)?;
        terrain::read_texture(&dir.join(name)).ok()
    });
    if let Err(e) = catalog::keep(cache, &catalog) {
        warn!(
            "editor: caching the tile sets in {}: {e:#}",
            cache.display()
        );
    }
    Ok(catalog)
}

fn start(mut tiles: ResMut<Tiles>, editor: Res<Editor>, data: Res<Data>) {
    let cache = editor.project.cache();
    let version = editor.version.clone();
    let shared = Arc::clone(&data.0);
    tiles.task = Some(
        AsyncComputeTaskPool::get().spawn(async move { load_or_mine(&cache, &shared, &version) }),
    );
}

fn finish(mut tiles: ResMut<Tiles>) {
    let Some(task) = tiles.task.as_mut() else {
        return;
    };
    let Some(mined) = block_on(poll_once(task)) else {
        return;
    };
    tiles.task = None;
    match mined {
        Ok(catalog) => {
            info!(
                "editor: {} tile sheets, {} masks",
                catalog.sheets.len(),
                catalog.masks.len()
            );
            tiles.catalog = Some(Arc::new(catalog));
        }
        Err(e) => {
            error!("editor: the tile sets: {e:#}");
            tiles.failed = Some(format!("{e:#}"));
        }
    }
}

pub struct TilesPlugin;

impl Plugin for TilesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Tiles>()
            .add_systems(Startup, start)
            .add_systems(Update, finish.run_if(in_state(AppState::Editor)));
    }
}
