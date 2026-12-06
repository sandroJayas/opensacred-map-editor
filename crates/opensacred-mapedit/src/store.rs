//! The assets as the tools read them without the game: the project's layer of saved changes
//! first, then the loose files under the assets, then the overlay archives of `overlays/`, then
//! the base archives, as the game's `files` reads them; the world's index, its sectors, its tile
//! sheets, the static objects' sprites, pictures and type names, and what the map's life may
//! place (`life::Catalog`).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result, anyhow};
use opensacred_data::archive::Archive;
use opensacred_data::tables::{CREATURES, Creature, Item};
use opensacred_data::texture::{self, Rgba};
use opensacred_data::world::{SPRITES_FILE, Sector, Sprites, World, sprite_image};

use crate::doc::At;
use crate::life;
use crate::objects::Picture;

/// The world's index under the assets.
const WORLD: &str = "world/world.ron";
const ITEMS: &str = "tables/items.ron";
const SOUND: &str = "sound/sound.ron";

/// `relative` as an archive names it: `/` between its parts, `..` taken away.
fn name_of(relative: &Path) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in relative.components() {
        match part {
            Component::Normal(part) => parts.push(part.to_str()?),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts.join("/"))
}

/// The ZIP archives of `dir`, by name.
fn archives_in(dir: &Path) -> Result<Vec<Archive>> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(Vec::new());
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "zip"))
        .collect();
    paths.sort();
    paths
        .iter()
        .map(|path| Archive::open(path).with_context(|| format!("opening {}", path.display())))
        .collect()
}

/// The file `name` relative to the assets: the first of `layers` that has it, else the loose
/// file under `assets`, else the first of `archives` that has it.
fn read_from(
    layers: &[PathBuf],
    assets: &Path,
    archives: &[Archive],
    name: &str,
) -> Result<Vec<u8>> {
    let name = name_of(Path::new(name)).ok_or_else(|| anyhow!("{name}: not under the assets"))?;
    for layer in layers {
        let path = layer.join(&name);
        if path.is_file() {
            return fs::read(&path).with_context(|| format!("reading {}", path.display()));
        }
    }
    let loose = assets.join(&name);
    if loose.is_file() {
        return fs::read(&loose).with_context(|| format!("reading {}", loose.display()));
    }
    archives
        .iter()
        .find_map(|archive| archive.read(&name))
        .ok_or_else(|| anyhow!("{name}: not in the assets"))?
        .with_context(|| format!("reading {name}"))
}

/// The assets with a project's layers over them.
pub struct Store {
    assets: PathBuf,
    layers: Vec<PathBuf>,
    archives: Vec<Archive>,
    world: World,
    names: OnceLock<HashMap<u32, String>>,
    music: OnceLock<HashMap<u32, String>>,
    sprites: OnceLock<Option<Sprites>>,
}

impl Store {
    /// The assets of `assets` under the directories `layers`, the first over the rest.
    pub fn open(assets: &Path, layers: Vec<PathBuf>) -> Result<Self> {
        let mut archives = archives_in(&assets.join("overlays"))?;
        archives.extend(archives_in(assets)?);
        let index = read_from(&layers, assets, &archives, WORLD)?;
        let world = ron::de::from_bytes(&index).with_context(|| format!("parsing {WORLD}"))?;
        Ok(Self {
            assets: assets.to_owned(),
            layers,
            archives,
            world,
            names: OnceLock::new(),
            music: OnceLock::new(),
            sprites: OnceLock::new(),
        })
    }

    /// The file `name`, relative to the assets: a layer's, else the loose one, else an archive's.
    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        read_from(&self.layers, &self.assets, &self.archives, name)
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    /// The file of sector `at` under the world's directory, if the world has it.
    pub fn file_of(&self, at: At) -> Option<String> {
        file_of(&self.world, at)
    }

    /// Sector `at` as saved, or as the assets have it.
    pub fn sector(&self, at: At) -> Result<Option<Sector>> {
        let Some(file) = self.file_of(at) else {
            return Ok(None);
        };
        let name = format!("world/{file}");
        let bytes = self.read(&name)?;
        Sector::decode(&bytes)
            .map(Some)
            .with_context(|| format!("decoding {name}"))
    }

    /// Tile sheet `sheet`, decoded.
    pub fn sheet(&self, sheet: u32) -> Result<Rgba> {
        let name = usize::try_from(sheet)
            .ok()
            .and_then(|i| self.world.sheets.get(i))
            .ok_or_else(|| anyhow!("no tile sheet {sheet}"))?;
        let path = format!("world/{name}");
        let bytes = self.read(&path)?;
        texture::read(&bytes).with_context(|| format!("decoding {path}"))
    }

    /// The sprites' sizes and rectangles, none where they do not read.
    pub fn sprites(&self) -> Option<&Sprites> {
        self.sprites
            .get_or_init(|| {
                self.read(&format!("world/{SPRITES_FILE}"))
                    .ok()
                    .and_then(|bytes| Sprites::decode(&bytes).ok())
            })
            .as_ref()
    }

    /// The image a type's picture is cut from: a sprite's, or a miniatures' atlas.
    pub fn picture(&self, picture: Picture) -> Result<Rgba> {
        let name = match picture {
            Picture::Sprite(record) => sprite_image(record, texture::EXTENSION),
            Picture::Atlas(atlas) => usize::try_from(atlas)
                .ok()
                .and_then(|i| self.world.atlases.get(i))
                .cloned()
                .ok_or_else(|| anyhow!("no atlas {atlas}"))?,
        };
        let path = format!("world/{name}");
        let bytes = self.read(&path)?;
        texture::read(&bytes).with_context(|| format!("decoding {path}"))
    }

    /// The name of the music of sound id `id`, as the sound's index has it (`MUSIC_WOOD01`).
    pub fn music_name(&self, id: u32) -> Option<&str> {
        self.music
            .get_or_init(|| {
                self.read(SOUND)
                    .ok()
                    .and_then(|bytes| {
                        ron::de::from_bytes::<opensacred_data::sound::Sound>(&bytes).ok()
                    })
                    .map(|sound| {
                        sound
                            .music
                            .into_iter()
                            .filter_map(|m| Some((m.id?, m.name)))
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .get(&id)
            .map(String::as_str)
    }

    /// The `.GRN` names, upper-cased, of the models that the assets hold: `models/models/` and
    /// `models/models03/`, `<number>-<name>.glb` each, as the game finds them (`npcs::model_files`).
    pub fn model_names(&self) -> HashSet<String> {
        let dirs = ["models/models/", "models/models03/"];
        let grn = |file: &str| {
            let stem = file.strip_suffix(".glb")?;
            let (_, name) = stem.split_once('-')?;
            Some(format!("{}.GRN", name.to_ascii_uppercase()))
        };
        let mut names = HashSet::new();
        for archive in &self.archives {
            for name in archive.names() {
                if let Some(file) = dirs.iter().find_map(|dir| name.strip_prefix(dir))
                    && !file.contains('/')
                {
                    names.extend(grn(file));
                }
            }
        }
        for root in self.layers.iter().chain(std::iter::once(&self.assets)) {
            for dir in dirs {
                let Ok(entries) = fs::read_dir(root.join(dir)) else {
                    continue;
                };
                for entry in entries.filter_map(Result::ok) {
                    names.extend(entry.file_name().to_str().and_then(grn));
                }
            }
        }
        names
    }

    /// What the map's life may place: the creatures' and the items' types that have models,
    /// named by the game's texts.
    pub fn life_catalog(&self) -> Result<life::Catalog> {
        let creatures: Vec<Creature> =
            ron::de::from_bytes(&self.read(&format!("tables/{CREATURES}"))?)
                .context("parsing the creatures' table")?;
        let items: Vec<Item> =
            ron::de::from_bytes(&self.read(ITEMS)?).context("parsing the items' table")?;
        let ftl = self.read(opensacred_data::text::GLOBAL).unwrap_or_default();
        let names = life::names(&String::from_utf8_lossy(&ftl));
        Ok(life::Catalog::build(
            &creatures,
            &items,
            &names,
            &self.model_names(),
            opensacred_rules::minds::hostile_to_heroes,
        ))
    }

    /// The name of the static objects' type `kind`, as the items' table has it.
    pub fn name(&self, kind: u32) -> Option<&str> {
        self.names
            .get_or_init(|| {
                self.read(ITEMS)
                    .ok()
                    .and_then(|bytes| ron::de::from_bytes::<Vec<Item>>(&bytes).ok())
                    .map(|items| items.into_iter().map(|i| (i.slot, i.name)).collect())
                    .unwrap_or_default()
            })
            .get(&kind)
            .map(String::as_str)
    }
}

/// The file of a sector the map makes at `at` under the world's directory, as the converter
/// names its sectors' files.
pub fn default_file(at: At) -> String {
    format!("sectors/{}-{}.sector", at.0, at.1)
}

/// The file of sector `at` under the world's directory, as `world`'s index names it.
pub fn file_of(world: &World, at: At) -> Option<String> {
    world
        .sectors
        .iter()
        .find(|entry| (entry.x, entry.y) == at)
        .map(|entry| entry.file.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_climbs_out_of_its_directory_but_not_out_of_the_assets() {
        assert_eq!(
            name_of(Path::new("world/../textures/texture/1.ktx2")).as_deref(),
            Some("textures/texture/1.ktx2")
        );
        assert_eq!(name_of(Path::new("../x")), None);
    }

    /// The converted world reads headless, a layer before it (`OPENSACRED_ASSETS`).
    #[test]
    #[ignore = "needs the converted assets"]
    fn the_converted_world_reads_without_the_game() {
        let assets = PathBuf::from(std::env::var("OPENSACRED_ASSETS").expect("OPENSACRED_ASSETS"));
        let layer = std::env::temp_dir().join(format!("opensacred-store-{}", std::process::id()));
        let store = Store::open(&assets, vec![layer.clone()]).unwrap();
        assert_eq!(store.world().sectors.len(), 6050);
        let sector = store.sector((50, 40)).unwrap().unwrap();
        assert_eq!((sector.x, sector.y), (50, 40));
        let sheet = store.sheet(sector.cells[0].tile / 18).unwrap();
        assert_eq!((sheet.width, sheet.height), (256, 256));
        assert!(store.name(1).is_some());
        // A sector of the layer comes first.
        let mut changed = sector.clone();
        changed.cells[0].tile = 7;
        let file = store.file_of((50, 40)).unwrap();
        crate::project::write_atomic(&layer.join("world").join(file), &changed.encode().unwrap())
            .unwrap();
        assert_eq!(store.sector((50, 40)).unwrap().unwrap().cells[0].tile, 7);
        let _ = fs::remove_dir_all(layer);
    }
}
