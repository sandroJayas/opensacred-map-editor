//! The operations' place without the editor's window (`ops::Env`): the sectors read from the
//! project's layer and the assets (`store`), the tile sets and the objects' types mined from them
//! once and kept in the project's cache, the changes kept as the project's unsaved files, games
//! started as processes of their own; a true view needs the editor open.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use opensacred_data::converted::{Converted, MARK};
use opensacred_data::texture::Rgba;
use opensacred_data::world::{Sector, World};
use serde_json::{Value, json};

use crate::catalog::{self, Catalog, Miner};
use crate::describe;
use crate::doc::{At, Doc};
use crate::launch;
use crate::objects::{self, ObjectCatalog, ObjectMiner, Picture};
use crate::ops::{Env, ViewRequest};
use crate::project::Project;
use crate::store::Store;
use crate::workspace;

/// The converter's version of the assets in `assets`.
pub fn assets_version(assets: &Path) -> String {
    std::fs::read_to_string(assets.join(MARK))
        .ok()
        .and_then(|text| ron::from_str::<Converted>(&text).ok())
        .map_or_else(|| "unknown".to_owned(), |mark| mark.version)
}

/// A project worked on without the editor's window.
pub struct Headless {
    pub project: Project,
    store: Store,
    version: String,
    catalog: Option<Arc<Catalog>>,
    objects: Option<Arc<ObjectCatalog>>,
    life: Option<Arc<crate::life::Catalog>>,
    author: String,
}

impl Headless {
    /// The project in `root` on the assets it was last opened with, or `assets`, for `author`;
    /// made there on `assets` if there is none.
    pub fn open(root: &Path, assets: Option<&Path>, author: &str) -> Result<Self> {
        let exists = root.join(crate::project::FILE).is_file();
        let assets = match assets {
            Some(assets) => assets.to_owned(),
            None if exists => Project::open_or_create(root, "unknown")?
                .meta
                .assets
                .ok_or_else(|| {
                    anyhow!(
                        "{}: the project's assets are not known: give --assets, or open it once \
                         in the editor",
                        root.display()
                    )
                })?,
            None => {
                return Err(anyhow!(
                    "{}: no map project there; give --assets to make one",
                    root.display()
                ));
            }
        };
        let version = assets_version(&assets);
        let mut project = Project::open_or_create(root, &version)?;
        if project.meta.assets.as_deref() != Some(assets.as_path()) || project.meta.editor.is_none()
        {
            let editor = std::env::current_exe()
                .ok()
                .and_then(|me| launch::beside(&me));
            project.remember(&assets, editor.as_deref())?;
        }
        let store = Store::open(&assets, vec![project.layer()])
            .with_context(|| format!("opening the assets in {}", assets.display()))?;
        Ok(Self {
            project,
            store,
            version,
            catalog: None,
            objects: None,
            life: None,
            author: author.to_owned(),
        })
    }

    /// Reads the project's description again, which a person may have changed.
    pub fn refresh(&mut self) -> Result<()> {
        self.project = Project::open_or_create(self.project.root(), &self.version)?;
        Ok(())
    }
}

/// Mines the catalog of `store`'s world and colours it.
pub fn mine(store: &Store, version: &str) -> Result<Catalog> {
    let mut miner = Miner::default();
    for entry in &store.world().sectors {
        let sector = store
            .sector((entry.x, entry.y))?
            .ok_or_else(|| anyhow!("no sector {},{}", entry.x, entry.y))?;
        miner.add(&sector);
    }
    let mut catalog = miner.finish(version);
    describe::colour_all(&mut catalog, |sheet| store.sheet(sheet).ok());
    Ok(catalog)
}

/// Mines the objects' types of `store`'s world.
pub fn mine_objects(store: &Store, version: &str) -> Result<ObjectCatalog> {
    let sprites = store
        .sprites()
        .ok_or_else(|| anyhow!("the sprites' table did not read"))?;
    let mut miner = ObjectMiner::default();
    for entry in &store.world().sectors {
        let sector = store
            .sector((entry.x, entry.y))?
            .ok_or_else(|| anyhow!("no sector {},{}", entry.x, entry.y))?;
        miner.add(&sector);
    }
    Ok(miner.finish(version, |kind| store.name(kind).map(str::to_owned), sprites))
}

impl Env for Headless {
    fn world(&self) -> &World {
        self.store.world()
    }

    fn base(&self, at: At) -> Option<Arc<Sector>> {
        workspace::base(&self.store, at)
    }

    fn catalog(&mut self) -> Result<Arc<Catalog>, String> {
        if let Some(catalog) = &self.catalog {
            return Ok(Arc::clone(catalog));
        }
        let cache = self.project.cache();
        let catalog = match catalog::cached(&cache, &self.version) {
            Some(catalog) => catalog,
            None => {
                let catalog = mine(&self.store, &self.version).map_err(|e| format!("{e:#}"))?;
                // Kept for the next time; a cache that does not write costs a mining.
                let _ = catalog::keep(&cache, &catalog);
                catalog
            }
        };
        let catalog = Arc::new(catalog);
        self.catalog = Some(Arc::clone(&catalog));
        Ok(catalog)
    }

    fn name(&self, kind: u32) -> Option<String> {
        self.store.name(kind).map(str::to_owned)
    }

    fn objects(&mut self) -> Result<Arc<ObjectCatalog>, String> {
        if let Some(objects) = &self.objects {
            return Ok(Arc::clone(objects));
        }
        let cache = self.project.cache();
        let catalog = match objects::cached(&cache, &self.version) {
            Some(catalog) => catalog,
            None => {
                let catalog =
                    mine_objects(&self.store, &self.version).map_err(|e| format!("{e:#}"))?;
                // Kept for the next time; a cache that does not write costs a mining.
                let _ = objects::keep(&cache, &catalog);
                catalog
            }
        };
        let catalog = Arc::new(catalog);
        self.objects = Some(Arc::clone(&catalog));
        Ok(catalog)
    }

    fn picture(&self, picture: Picture) -> Option<Rgba> {
        self.store.picture(picture).ok()
    }

    fn music_name(&self, id: u32) -> Option<String> {
        self.store.music_name(id).map(str::to_owned)
    }

    fn life_catalog(&mut self) -> Result<Arc<crate::life::Catalog>, String> {
        if let Some(life) = &self.life {
            return Ok(Arc::clone(life));
        }
        let life = Arc::new(self.store.life_catalog().map_err(|e| format!("{e:#}"))?);
        self.life = Some(Arc::clone(&life));
        Ok(life)
    }

    fn author(&self) -> &str {
        &self.author
    }

    fn project(&self) -> &Project {
        &self.project
    }

    fn changed(&mut self, doc: &Doc, sectors: &[At]) -> Result<(), String> {
        workspace::store(&self.project, doc, self.store.world(), sectors)
            .map_err(|e| format!("keeping the changes: {e:#}"))
    }

    fn reread(&mut self, _: &[At]) {}

    fn view(&mut self, _: &ViewRequest) -> Result<Vec<u8>, String> {
        Err(
            "a true view needs the editor: call editor_open (hidden by default), then view; \
             or use render for a diagram map"
                .into(),
        )
    }

    fn playtest(&mut self, area: At, visible: bool) -> Result<Value, String> {
        let game = launch::game(&self.project, area, visible).map_err(|e| format!("{e:#}"))?;
        Ok(json!({
            "started": true,
            "pid": game.pid,
            "area": game.area,
            "told": "the game loads in a few seconds; game_cell waits for it",
        }))
    }

    fn game(&mut self, line: &str) -> Result<Vec<String>, String> {
        launch::exec(&self.project, line).map_err(|e| format!("{e:#}"))
    }
}
