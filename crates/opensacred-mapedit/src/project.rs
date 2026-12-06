//! A map project: a folder of its own, outside the game's assets, so that converting the assets
//! again keeps it and deleting it removes every change.
//!
//! ```text
//! project.ron    what the project was made for, where its assets and editor are
//! layer/         the changed files, laid out as the assets' (`--mod`)
//! unsaved/       the sectors changed and not saved, laid out as layer/, written at every step
//! history/       the steps to undo and to redo, the journal of operations, the saved sectors'
//!                backups
//! lock           held by the one writer at a time, the editor or an agent's operation; lock.json
//!                tells who holds it
//! profile/       the settings, keys, saves and logs of playing the map
//! cache/         what the editor works out once from the assets (the tile catalog)
//! ```

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use opensacred_data::world::SECTOR_VERSION;
use serde::{Deserialize, Serialize};

/// The version of the project's layout.
pub const FORMAT: u32 = 1;
/// The project's description under its folder.
pub const FILE: &str = "project.ron";
/// The changed files' directory, a layer over the assets.
pub const LAYER: &str = "layer";
/// The directory of what playing the map writes.
pub const PROFILE: &str = "profile";
/// The directory of the sectors changed and not saved.
pub const UNSAVED: &str = "unsaved";
/// The directory of the history.
pub const HISTORY: &str = "history";
/// Where the first editor kept the sectors changed and not saved, laid out as [`UNSAVED`].
const OLD_AUTOSAVE: &str = "autosave";
/// The directory of what the editor works out from the assets.
pub const CACHE: &str = "cache";

/// What `project.ron` holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meta {
    pub format: u32,
    /// The sector files' version that the project writes.
    pub sector_version: u32,
    /// The converter's version that made the assets the project started from.
    pub assets_version: String,
    /// The assets' directory that the editor last opened it on, for the tools that open it
    /// without the editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assets: Option<PathBuf>,
    /// The editor's program that last opened it, which the tools start for a view or a game.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor: Option<PathBuf>,
    /// Whether agents may save the map themselves, every save backed up; else their changes
    /// wait for a person to save them in the editor.
    #[serde(default = "yes")]
    pub agents_may_save: bool,
}

fn yes() -> bool {
    true
}

/// A map project opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    root: PathBuf,
    pub meta: Meta,
}

impl Project {
    /// The project in `root`, made there if there is none, for assets of `assets_version`. A
    /// project of a newer layout, or of sector files that this build does not write, does not
    /// open.
    pub fn open_or_create(root: &Path, assets_version: &str) -> Result<Self> {
        let file = root.join(FILE);
        let meta = match fs::read_to_string(&file) {
            Ok(text) => {
                let meta: Meta =
                    ron::from_str(&text).with_context(|| format!("parsing {}", file.display()))?;
                if meta.format > FORMAT {
                    bail!(
                        "{}: a project of a newer editor (format {})",
                        root.display(),
                        meta.format
                    );
                }
                if meta.sector_version != SECTOR_VERSION {
                    bail!(
                        "{}: its sectors are of version {}, and this build writes {SECTOR_VERSION}",
                        root.display(),
                        meta.sector_version
                    );
                }
                meta
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let meta = Meta {
                    format: FORMAT,
                    sector_version: SECTOR_VERSION,
                    assets_version: assets_version.to_owned(),
                    assets: None,
                    editor: None,
                    agents_may_save: true,
                };
                write_meta(&file, &meta)?;
                meta
            }
            Err(e) => return Err(e).with_context(|| format!("reading {}", file.display())),
        };
        // The first editor's autosaves, taken over as the unsaved changes they were.
        let (autosave, unsaved) = (root.join(OLD_AUTOSAVE), root.join(UNSAVED));
        if autosave.is_dir() && !unsaved.exists() {
            fs::rename(&autosave, &unsaved)
                .with_context(|| format!("renaming {}", autosave.display()))?;
        }
        for directory in [LAYER, PROFILE] {
            let directory = root.join(directory);
            fs::create_dir_all(&directory)
                .with_context(|| format!("creating {}", directory.display()))?;
        }
        Ok(Self {
            root: root.to_owned(),
            meta,
        })
    }

    /// The folder's name, the project's.
    pub fn name(&self) -> String {
        self.root
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
    }

    /// The layer of the changed files.
    pub fn layer(&self) -> PathBuf {
        self.root.join(LAYER)
    }

    /// The directory of what playing the map writes.
    pub fn profile(&self) -> PathBuf {
        self.root.join(PROFILE)
    }

    /// The project's folder.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The directory of the sectors changed and not saved.
    pub fn unsaved(&self) -> PathBuf {
        self.root.join(UNSAVED)
    }

    /// The directory of the history.
    pub fn history(&self) -> PathBuf {
        self.root.join(HISTORY)
    }

    /// Records where its assets and its editor are, if they changed.
    pub fn remember(&mut self, assets: &Path, editor: Option<&Path>) -> Result<()> {
        let assets = Some(assets.to_owned());
        let editor = editor
            .map(Path::to_owned)
            .or_else(|| self.meta.editor.clone());
        if self.meta.assets == assets && self.meta.editor == editor {
            return Ok(());
        }
        self.meta.assets = assets;
        self.meta.editor = editor;
        write_meta(&self.root.join(FILE), &self.meta)
    }

    /// The directory of what the editor works out from the assets.
    pub fn cache(&self) -> PathBuf {
        self.root.join(CACHE)
    }
}

/// Writes `meta` into `file`.
fn write_meta(file: &Path, meta: &Meta) -> Result<()> {
    let pretty = ron::ser::PrettyConfig::default().new_line("\n");
    let text = ron::ser::to_string_pretty(meta, pretty)?;
    write_atomic(file, text.as_bytes()).with_context(|| format!("writing {}", file.display()))
}

/// Writes `bytes` to `path` whole or not at all: to a file beside it first, then renamed over it.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)?;
    }
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    fs::write(&part, bytes)?;
    fs::rename(&part, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty directory of the test `name`'s own.
    fn scratch(name: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("opensacred-mapedit-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        directory
    }

    #[test]
    fn a_project_is_made_once_and_opened_after() {
        let root = scratch("made").join("my-map");
        let made = Project::open_or_create(&root, "1.0").unwrap();
        assert_eq!(made.name(), "my-map");
        assert!(made.layer().is_dir() && made.profile().is_dir());
        // Opened again, it keeps the version it started from.
        let opened = Project::open_or_create(&root, "2.0").unwrap();
        assert_eq!(opened, made);
        assert_eq!(opened.meta.assets_version, "1.0");
        let _ = fs::remove_dir_all(root.parent().unwrap());
    }

    #[test]
    fn a_project_of_other_sectors_does_not_open() {
        let root = scratch("other");
        let text = format!(
            "(format: {FORMAT}, sector_version: {}, assets_version: \"1\")",
            SECTOR_VERSION + 1
        );
        write_atomic(&root.join(FILE), text.as_bytes()).unwrap();
        let error = Project::open_or_create(&root, "1").unwrap_err();
        assert!(error.to_string().contains("this build writes"), "{error}");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn the_first_editors_autosave_becomes_the_unsaved_changes() {
        let root = scratch("autosave");
        write_atomic(&root.join("autosave/world/sectors/1-2.sector"), b"x").unwrap();
        Project::open_or_create(&root, "1").unwrap();
        assert!(root.join("unsaved/world/sectors/1-2.sector").is_file());
        assert!(!root.join("autosave").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_file_is_written_over_whole() {
        let root = scratch("written");
        let file = root.join("a").join("b.bin");
        write_atomic(&file, b"one").unwrap();
        write_atomic(&file, b"two").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"two");
        assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
        let _ = fs::remove_dir_all(root);
    }
}
