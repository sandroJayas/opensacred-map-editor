//! A project's working state on disk, which the editor and the agents' tools share: the sectors
//! changed and not saved (`unsaved/`, laid out as a layer over the assets, so that a game plays
//! them with `--mod`), the world index's entries changed (`areas.ron` beside them, and the index
//! as the map has it, `world/world.ron`, which the game reads in place of the assets'), the
//! history (`history/`), the life the map adds (`life/placements.ron`, `life::FILE`, saved in the
//! layer and kept in `unsaved/` while it differs), the lock that one writer holds at a time, the
//! editor for as long as it runs or a tool for one operation, and saving with backups.

use std::collections::BTreeMap;
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use opensacred_data::world::{INDEX, Sector, SectorEntry, World};
use serde::{Deserialize, Serialize};

use crate::doc::{At, Doc};
use crate::history::{self, Stack};
use crate::life::{self, Life};
use crate::project::{LAYER, Project, write_atomic};
use crate::store;

/// The lock's file and the file that tells who holds it, under the project.
const LOCK: &str = "lock";
const HOLDER: &str = "lock.json";
/// The world's directory under a layer.
const WORLD: &str = "world";
/// The file of the world index's entries that the map changed, beside a layer's world.
pub const AREAS: &str = "areas.ron";

/// The world index's entries changed, as `areas.ron` holds them: none where an area was taken
/// away; and the areas the map made.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Areas {
    entries: Vec<((u32, u32), Option<SectorEntry>)>,
    #[serde(default)]
    made: Vec<(u32, u32)>,
}

/// RON as the project writes it: pretty, with line feeds on every platform.
fn ron_text<T: Serialize>(value: &T) -> Result<String> {
    let config = ron::ser::PrettyConfig::new().new_line("\n".to_owned());
    Ok(ron::ser::to_string_pretty(value, config)?)
}

/// The `areas.ron` in `dir`, empty where there is none.
fn read_areas(dir: &Path) -> Result<Areas> {
    let path = dir.join(AREAS);
    let Ok(text) = fs::read_to_string(&path) else {
        return Ok(Areas::default());
    };
    ron::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

/// Writes `entries` and the areas `made` as the `areas.ron` of `dir`, or takes it away where
/// there are none.
fn write_areas(dir: &Path, entries: &BTreeMap<At, Option<SectorEntry>>, made: &[At]) -> Result<()> {
    let path = dir.join(AREAS);
    if entries.is_empty() && made.is_empty() {
        if path.exists() {
            fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
        }
        return Ok(());
    }
    let areas = Areas {
        entries: entries.iter().map(|(at, e)| (*at, e.clone())).collect(),
        made: made.to_vec(),
    };
    write_atomic(&path, ron_text(&areas)?.as_bytes())
        .with_context(|| format!("writing {}", path.display()))
}

/// The map's life of the layer `dir`, none where it has none.
fn read_life(dir: &Path) -> Result<Option<Life>> {
    let path = dir.join(life::FILE);
    let Ok(text) = fs::read_to_string(&path) else {
        return Ok(None);
    };
    Life::parse(&text)
        .map(Some)
        .with_context(|| format!("reading {}", path.display()))
}

/// Writes `life` as the map's life of the layer `dir`, or takes it away where it is none.
fn write_life(dir: &Path, life: Option<&Life>) -> Result<()> {
    let path = dir.join(life::FILE);
    match life {
        Some(life) => write_atomic(&path, life.text()?.as_bytes())
            .with_context(|| format!("writing {}", path.display())),
        None if path.exists() => {
            fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))
        }
        None => Ok(()),
    }
}

/// Writes `world` as the index of the layer `layer`.
fn write_index(layer: &Path, world: &World) -> Result<()> {
    let path = layer.join(WORLD).join(INDEX);
    write_atomic(&path, ron_text(world)?.as_bytes())
        .with_context(|| format!("writing {}", path.display()))
}

/// Who holds a project's lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holder {
    pub pid: u32,
    /// `editor` for the editor's window, `tool` for an operation of the tools.
    pub kind: String,
    /// The person or the agent that works through it.
    pub author: String,
    /// The port of the loopback where the editor takes operations (`opensacred/editor`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Seconds since 1970.
    pub since: u64,
}

impl Holder {
    /// This process, as `kind` for `author`, reached at `port` if it is the editor.
    pub fn me(kind: &str, author: &str, port: Option<u16>) -> Self {
        Self {
            pid: std::process::id(),
            kind: kind.to_owned(),
            author: author.to_owned(),
            port,
            since: history::now(),
        }
    }
}

/// A project's lock held: it goes with the value.
#[derive(Debug)]
pub struct Lock {
    _file: File,
    holder: PathBuf,
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.holder);
    }
}

/// Who holds the project's lock now, if anyone does: none where its holder has gone.
pub fn holder(project: &Project) -> Option<Holder> {
    let lock = project.root().join(LOCK);
    let file = File::options().read(true).write(true).open(lock).ok()?;
    match file.try_lock() {
        // Free: what the file tells is of a holder gone.
        Ok(()) => None,
        Err(_) => fs::read_to_string(project.root().join(HOLDER))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok()),
    }
}

/// Takes the project's lock as `me`; else answers who holds it.
pub fn lock(project: &Project, me: &Holder) -> Result<std::result::Result<Lock, Option<Holder>>> {
    let path = project.root().join(LOCK);
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => {
            let holder = project.root().join(HOLDER);
            write_atomic(&holder, serde_json::to_string(me)?.as_bytes())
                .with_context(|| format!("writing {}", holder.display()))?;
            Ok(Ok(Lock {
                _file: file,
                holder,
            }))
        }
        Err(TryLockError::WouldBlock) => Ok(Err(fs::read_to_string(project.root().join(HOLDER))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok()))),
        Err(TryLockError::Error(e)) => {
            Err(e).with_context(|| format!("locking {}", path.display()))
        }
    }
}

/// Takes the project's lock as `me`, waiting up to `wait` while a tool's operation holds it; else
/// answers who holds it.
pub fn lock_waiting(
    project: &Project,
    me: &Holder,
    wait: Duration,
) -> Result<std::result::Result<Lock, Option<Holder>>> {
    let start = Instant::now();
    loop {
        match lock(project, me)? {
            Ok(lock) => return Ok(Ok(lock)),
            Err(holder) => {
                let editor = holder.as_ref().is_some_and(|h| h.kind == "editor");
                if editor || start.elapsed() >= wait {
                    return Ok(Err(holder));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// The directory of the unsaved sectors' files.
fn unsaved_world(project: &Project) -> PathBuf {
    project.unsaved().join(WORLD)
}

/// The project's edits as its files hold them: the unsaved sectors, and the history on disk.
pub fn load(project: &Project) -> Result<Doc> {
    let history = project.history();
    let mut doc = Doc::with_stacks(
        Stack::on_disk(&history.join("undo"))?,
        Stack::on_disk(&history.join("redo"))?,
    );
    for sector in unsaved(project)? {
        doc.adopt(sector);
    }
    doc.adopt_entries(
        read_areas(&project.unsaved())?
            .entries
            .into_iter()
            .collect(),
    );
    doc.adopt_made(read_areas(&project.layer())?.made);
    doc.adopt_life(
        read_life(&project.layer())?.unwrap_or_default(),
        read_life(&project.unsaved())?,
    );
    Ok(doc)
}

/// The project's unsaved sectors.
fn unsaved(project: &Project) -> Result<Vec<Sector>> {
    let dir = unsaved_world(project).join("sectors");
    let Ok(entries) = fs::read_dir(&dir) else {
        return Ok(Vec::new());
    };
    let mut sectors = Vec::new();
    for path in entries.filter_map(Result::ok).map(|e| e.path()) {
        if path.extension().is_none_or(|e| e != "sector") {
            continue;
        }
        let bytes = fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        sectors
            .push(Sector::decode(&bytes).with_context(|| format!("decoding {}", path.display()))?);
    }
    Ok(sectors)
}

/// Writes the document's unsaved sectors `sectors` into the project, as the world's index
/// `world` and the map's changes of it name their files, and takes away those it holds that are
/// saved now; and the index's entries changed with the index as the map has it, for the games
/// played with the unsaved changes.
pub fn store(project: &Project, doc: &Doc, world: &World, sectors: &[At]) -> Result<()> {
    let dir = unsaved_world(project);
    let dirty = doc.dirty();
    let index = doc.index(world);
    let unsaved_entries = if doc.entries_unsaved() {
        doc.entries().clone()
    } else {
        BTreeMap::new()
    };
    write_areas(&project.unsaved(), &unsaved_entries, &[])?;
    write_life(&project.unsaved(), doc.life_unsaved().then(|| doc.life()))?;
    let unsaved_index = dir.join(INDEX);
    if doc.entries().is_empty() {
        if unsaved_index.exists() {
            fs::remove_file(&unsaved_index)
                .with_context(|| format!("removing {}", unsaved_index.display()))?;
        }
    } else {
        write_index(&project.unsaved(), &index)?;
    }
    for &at in sectors {
        let Some(file) = store::file_of(&index, at)
            .or_else(|| store::file_of(world, at))
            .or_else(|| Some(store::default_file(at)))
        else {
            continue;
        };
        let path = dir.join(&file);
        match doc.sector(at).filter(|_| dirty.contains(&at)) {
            Some(sector) => {
                let bytes = sector
                    .encode()
                    .with_context(|| format!("sector {},{}", at.0, at.1))?;
                write_atomic(&path, &bytes)
                    .with_context(|| format!("writing {}", path.display()))?;
            }
            None => {
                if path.exists() {
                    fs::remove_file(&path)
                        .with_context(|| format!("removing {}", path.display()))?;
                }
            }
        }
    }
    Ok(())
}

/// Saves the document's unsaved sectors into the project's layer, the files they replace backed
/// up first; answers the sectors saved and the backup's directory.
pub fn save(project: &Project, doc: &mut Doc, world: &World) -> Result<(Vec<At>, Option<PathBuf>)> {
    let dirty = doc.dirty();
    let entries = doc.entries_unsaved();
    let lives = doc.life_unsaved();
    if dirty.is_empty() && !entries && !lives {
        return Ok((Vec::new(), None));
    }
    let index = doc.index(world);
    let layer = project.layer().join(WORLD);
    let mut replaced: Vec<(String, PathBuf)> = dirty
        .iter()
        .filter_map(|&at| store::file_of(&index, at).or_else(|| store::file_of(world, at)))
        .map(|file| (format!("{WORLD}/{file}"), layer.join(&file)))
        .collect();
    if entries {
        replaced.push((format!("{WORLD}/{INDEX}"), layer.join(INDEX)));
        replaced.push((AREAS.to_owned(), project.layer().join(AREAS)));
    }
    if lives {
        replaced.push((life::FILE.to_owned(), project.layer().join(life::FILE)));
    }
    let backup = history::back_up(&project.history(), history::now(), &replaced)?;
    let mut saved = doc.write(
        &layer,
        |at| store::file_of(&index, at),
        world.sheets.len(),
        true,
    )?;
    if entries {
        // The project's record of the index's changes: those saved before, these over them.
        let mut record: BTreeMap<At, Option<SectorEntry>> =
            read_areas(&project.layer())?.entries.into_iter().collect();
        record.extend(doc.entries().iter().map(|(at, e)| (*at, e.clone())));
        write_areas(&project.layer(), &record, &doc.made_areas(world))?;
        write_index(&project.layer(), &index)?;
        for &at in doc.entries().keys() {
            if !saved.contains(&at) {
                saved.push(at);
            }
        }
        saved.sort_unstable();
        doc.entries_saved();
    }
    if lives {
        let placed = !doc.life().placed.is_empty();
        write_life(&project.layer(), placed.then(|| doc.life()))?;
        doc.life_saved();
    }
    store(project, doc, world, &saved)?;
    Ok((saved, backup))
}

/// Drops every unsaved change and the history; answers the sectors that change back.
pub fn revert(project: &Project, doc: &mut Doc) -> Result<Vec<At>> {
    let reverted = doc.revert()?;
    let dir = project.unsaved();
    if dir.exists() {
        fs::remove_dir_all(&dir).with_context(|| format!("removing {}", dir.display()))?;
    }
    Ok(reverted)
}

/// Puts back the layer's files of the backup `backup` (a directory of the history's backups);
/// answers the sectors put back.
pub fn restore(project: &Project, backup: &Path, world: &World) -> Result<Vec<At>> {
    if !backup.starts_with(project.history()) {
        bail!("{}: not one of the project's backups", backup.display());
    }
    let mut restored = Vec::new();
    for entry in &world.sectors {
        let from = backup.join(WORLD).join(&entry.file);
        if from.is_file() {
            let to = project.root().join(LAYER).join(WORLD).join(&entry.file);
            let bytes = fs::read(&from).with_context(|| format!("reading {}", from.display()))?;
            write_atomic(&to, &bytes).with_context(|| format!("writing {}", to.display()))?;
            restored.push((entry.x, entry.y));
        }
    }
    Ok(restored)
}

/// Sector `at` as the project saved it or as the assets have it, through `store`.
pub fn base(store: &store::Store, at: At) -> Option<Arc<Sector>> {
    store.sector(at).ok().flatten().map(Arc::new)
}

#[cfg(test)]
mod tests {
    use opensacred_data::world::SectorEntry;

    use super::*;
    use crate::coords::GlobalCell;
    use crate::doc::tests::sector;

    fn world() -> World {
        World {
            sectors: vec![SectorEntry {
                x: 0,
                y: 0,
                id: 1,
                file: "sectors/0-0.sector".into(),
                music: 0,
                area: 0,
                dungeon: false,
                weather: Vec::new(),
                nature: 0,
                reach: None,
            }],
            sheets: vec!["a".into(); 10],
            atlases: Vec::new(),
            assembled_from: Vec::new(),
        }
    }

    fn project(name: &str) -> Project {
        let root =
            std::env::temp_dir().join(format!("opensacred-ws-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        Project::open_or_create(&root, "1").unwrap()
    }

    #[test]
    fn edits_go_through_the_disk_to_the_next_process_then_into_the_layer() {
        let project = project("disk");
        let world = world();
        let base = |_: At| Some(Arc::new(sector(0, 0)));
        let mut doc = load(&project).unwrap();
        doc.begin_as("paint", "agent").unwrap();
        doc.paint(GlobalCell::new(3, 3), base, |c| {
            c.tile = 40;
            true
        });
        doc.end().unwrap();
        store(&project, &doc, &world, &[(0, 0)]).unwrap();
        // The next process finds the change unsaved, and its history.
        let mut next = load(&project).unwrap();
        assert_eq!(next.dirty(), vec![(0, 0)]);
        assert_eq!(next.depth(), (1, 0));
        assert_eq!(next.sector((0, 0)).unwrap().cells[3 * 64 + 3].tile, 40);
        let (saved, backup) = save(&project, &mut next, &world).unwrap();
        assert_eq!((saved, backup), (vec![(0, 0)], None));
        assert!(project.layer().join("world/sectors/0-0.sector").is_file());
        assert!(!project.unsaved().join("world/sectors/0-0.sector").exists());
        // A second save backs the first up, which a restore puts back.
        next.paint(GlobalCell::new(3, 3), base, |c| {
            c.tile = 41;
            true
        });
        next.end().unwrap();
        let (_, backup) = save(&project, &mut next, &world).unwrap();
        let backup = backup.unwrap();
        assert_eq!(restore(&project, &backup, &world).unwrap(), vec![(0, 0)]);
        let read = fs::read(project.layer().join("world/sectors/0-0.sector")).unwrap();
        assert_eq!(Sector::decode(&read).unwrap().cells[3 * 64 + 3].tile, 40);
        let mut last = load(&project).unwrap();
        assert!(!last.unsaved());
        assert_eq!(revert(&project, &mut last).unwrap(), Vec::<At>::new());
        assert_eq!(last.depth(), (0, 0));
        let _ = fs::remove_dir_all(project.root());
    }

    #[test]
    fn one_writer_holds_the_lock_and_tells_who_it_is() {
        let project = project("lock");
        assert!(holder(&project).is_none());
        let editor = Holder::me("editor", "you", Some(1234));
        let held = lock(&project, &editor).unwrap().unwrap();
        assert_eq!(holder(&project), Some(editor.clone()));
        let tool = Holder::me("tool", "agent", None);
        // Another open file of the same process is refused too, as another process would be.
        let refused = lock_waiting(&project, &tool, Duration::from_millis(10)).unwrap();
        assert_eq!(refused.unwrap_err(), Some(editor));
        drop(held);
        assert!(holder(&project).is_none());
        assert!(lock(&project, &tool).unwrap().is_ok());
        let _ = fs::remove_dir_all(project.root());
    }
}
