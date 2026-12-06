//! The edits' history: the steps to undo and to redo, each the cells it changed before and after,
//! the sectors' liquid materials and the run of their static objects it changed, the areas it
//! made or took away, their entries in the world's index and their buildings, who made it and as
//! what, held in memory or as a file a step under the project's `history/`, so that they
//! outlast the process that made them; the journal of every operation, a JSON line each; and the
//! saved sectors' backups, the files that a save replaces.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow};
use opensacred_data::world::{Building, Cell, Layer, Sector, SectorEntry, StaticObject};
use serde::{Deserialize, Serialize};

use crate::coords::GlobalCell;

/// The steps' file extension.
const STEP: &str = "step";
/// The journal's file under the history.
pub const JOURNAL: &str = "journal.jsonl";
/// The backups' directory under the history, and how many saves it keeps.
const BACKUPS: &str = "backups";
const KEPT_BACKUPS: usize = 20;

/// A cell before and after a step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub x: i64,
    pub y: i64,
    pub before: Cell,
    pub after: Cell,
}

impl Change {
    pub fn cell(&self) -> GlobalCell {
        GlobalCell::new(self.x, self.y)
    }
}

/// A sector's liquid materials (`opensacred_data::world::Sector::liquids`) before and after a
/// step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AreaChange {
    pub x: u32,
    pub y: u32,
    pub before: [u8; 2],
    pub after: [u8; 2],
}

/// A run of a sector's static objects before and after a step: from index `at` of its list, the
/// objects `before` gave way to `after`, those before and after the run alike.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectsChange {
    pub x: u32,
    pub y: u32,
    pub at: u32,
    pub before: Vec<StaticObject>,
    pub after: Vec<StaticObject>,
}

impl ObjectsChange {
    /// The change from the list `before` to `after` of sector `(x, y)`: the run between what
    /// they share at their heads and at their tails.
    pub fn between(x: u32, y: u32, before: &[StaticObject], after: &[StaticObject]) -> Self {
        let head = before.iter().zip(after).take_while(|(a, b)| a == b).count();
        let tail = before[head..]
            .iter()
            .rev()
            .zip(after[head..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        Self {
            x,
            y,
            at: u32::try_from(head).unwrap_or(u32::MAX),
            before: before[head..before.len() - tail].to_vec(),
            after: after[head..after.len() - tail].to_vec(),
        }
    }

    /// Puts the list as it was before the step, or after it, in place of the other in
    /// `statics`; answers whether the run was there to replace.
    pub fn apply(&self, statics: &mut Vec<StaticObject>, after: bool) -> bool {
        let (from, to) = if after {
            (&self.before, &self.after)
        } else {
            (&self.after, &self.before)
        };
        let Ok(at) = usize::try_from(self.at) else {
            return false;
        };
        if statics.get(at..at + from.len()) != Some(from.as_slice()) {
            return false;
        }
        statics.splice(at..at + from.len(), to.iter().cloned());
        true
    }
}

/// A change of an area other than its cells, its liquids and its objects, before and after a step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SectorChange {
    /// Its entry in the world's index: its music, its region, its weather; none where the grid
    /// had or has no area.
    Entry {
        x: u32,
        y: u32,
        #[serde(with = "every_field")]
        before: Option<SectorEntry>,
        #[serde(with = "every_field")]
        after: Option<SectorEntry>,
    },
    /// The area whole, made or taken away: none where there was or is none.
    Whole {
        x: u32,
        y: u32,
        before: Option<Box<Sector>>,
        after: Option<Box<Sector>>,
    },
    /// Its buildings and the inside layers of their floors.
    Buildings {
        x: u32,
        y: u32,
        before: (Vec<Building>, Vec<Layer>),
        after: (Vec<Building>, Vec<Layer>),
    },
}

impl SectorChange {
    /// The area it changes.
    pub fn at(&self) -> (u32, u32) {
        match self {
            Self::Entry { x, y, .. } | Self::Whole { x, y, .. } | Self::Buildings { x, y, .. } => {
                (*x, *y)
            }
        }
    }
}

/// An entry of the world's index with every field written: the index's own form leaves its empty
/// fields out, which a format without the fields' names, as the history's is, cannot read back.
mod every_field {
    use opensacred_data::world::{SectorEntry, SectorWeather};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    struct Entry {
        x: u32,
        y: u32,
        id: u32,
        file: String,
        music: u32,
        area: u8,
        dungeon: bool,
        weather: Vec<SectorWeather>,
        nature: u8,
        reach: Option<[u16; 4]>,
    }

    pub fn serialize<S: Serializer>(
        entry: &Option<SectorEntry>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        entry
            .as_ref()
            .map(|e| Entry {
                x: e.x,
                y: e.y,
                id: e.id,
                file: e.file.clone(),
                music: e.music,
                area: e.area,
                dungeon: e.dungeon,
                weather: e.weather.clone(),
                nature: e.nature,
                reach: e.reach,
            })
            .serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<SectorEntry>, D::Error> {
        Ok(
            Option::<Entry>::deserialize(deserializer)?.map(|e| SectorEntry {
                x: e.x,
                y: e.y,
                id: e.id,
                file: e.file,
                music: e.music,
                area: e.area,
                dungeon: e.dungeon,
                weather: e.weather,
                nature: e.nature,
                reach: e.reach,
            }),
        )
    }
}

/// The changes of one gesture or one operation, and who made it as what.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    /// What made it: a tool's or an operation's name.
    pub label: String,
    /// Who made it: `you` in the editor, else the agent's name.
    pub author: String,
    pub changes: Vec<Change>,
    /// The sectors whose liquid materials it changed.
    pub areas: Vec<AreaChange>,
    /// The sectors whose static objects it changed.
    pub objects: Vec<ObjectsChange>,
    /// The areas it made or took away, and whose entries or buildings it changed.
    pub sectors: Vec<SectorChange>,
    /// The things of the map's life it placed, changed or took away.
    pub life: Vec<crate::life::Change>,
}

/// A step as the files written before the map's life was edited hold it.
#[derive(Deserialize)]
struct WithSectors {
    label: String,
    author: String,
    changes: Vec<Change>,
    areas: Vec<AreaChange>,
    objects: Vec<ObjectsChange>,
    sectors: Vec<SectorChange>,
}

/// A step as the files written before the areas were edited hold it.
#[derive(Deserialize)]
struct WithObjects {
    label: String,
    author: String,
    changes: Vec<Change>,
    areas: Vec<AreaChange>,
    objects: Vec<ObjectsChange>,
}

/// A step as the files written before the sectors' objects were edited hold it.
#[derive(Deserialize)]
struct WithAreas {
    label: String,
    author: String,
    changes: Vec<Change>,
    areas: Vec<AreaChange>,
}

/// A step as the files written before the sectors' liquids were edited hold it.
#[derive(Deserialize)]
struct CellsOnly {
    label: String,
    author: String,
    changes: Vec<Change>,
}

/// The step's file: postcard, deflated.
fn encode(step: &Step) -> Result<Vec<u8>> {
    let raw = postcard::to_stdvec(step).map_err(|e| anyhow!("encoding a step: {e}"))?;
    Ok(miniz_oxide::deflate::compress_to_vec(&raw, 6))
}

/// A step's file, or one written before the steps had their areas' own changes, which ends after
/// its objects, before they had their objects, which ends after its liquids, or before they had
/// their liquids, which ends after its cells.
fn decode(bytes: &[u8]) -> Result<Step> {
    let raw = miniz_oxide::inflate::decompress_to_vec(bytes)
        .map_err(|e| anyhow!("inflating a step: {e:?}"))?;
    let error = match postcard::from_bytes(&raw) {
        Ok(step) => return Ok(step),
        Err(e) => e,
    };
    if let Ok(old) = postcard::from_bytes::<WithSectors>(&raw) {
        return Ok(Step {
            label: old.label,
            author: old.author,
            changes: old.changes,
            areas: old.areas,
            objects: old.objects,
            sectors: old.sectors,
            life: Vec::new(),
        });
    }
    if let Ok(old) = postcard::from_bytes::<WithObjects>(&raw) {
        return Ok(Step {
            label: old.label,
            author: old.author,
            changes: old.changes,
            areas: old.areas,
            objects: old.objects,
            ..Step::default()
        });
    }
    if let Ok(old) = postcard::from_bytes::<WithAreas>(&raw) {
        return Ok(Step {
            label: old.label,
            author: old.author,
            changes: old.changes,
            areas: old.areas,
            ..Step::default()
        });
    }
    match postcard::from_bytes::<CellsOnly>(&raw) {
        Ok(old) => Ok(Step {
            label: old.label,
            author: old.author,
            changes: old.changes,
            ..Step::default()
        }),
        Err(_) => Err(anyhow!("decoding a step: {error}")),
    }
}

/// A stack of steps, in memory or on disk.
#[derive(Debug)]
pub enum Stack {
    Memory(Vec<Step>),
    /// Files `<n>.step` of a directory, numbered in the order pushed.
    Disk {
        dir: PathBuf,
        numbers: Vec<u64>,
    },
}

impl Default for Stack {
    fn default() -> Self {
        Self::Memory(Vec::new())
    }
}

impl Stack {
    /// The stack of the directory `dir`, made if missing.
    pub fn on_disk(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        let mut numbers: Vec<u64> = fs::read_dir(dir)
            .with_context(|| format!("reading {}", dir.display()))?
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let path = entry.path();
                (path.extension()? == STEP)
                    .then(|| path.file_stem()?.to_str()?.parse().ok())
                    .flatten()
            })
            .collect();
        numbers.sort_unstable();
        Ok(Self::Disk {
            dir: dir.to_owned(),
            numbers,
        })
    }

    fn path(dir: &Path, number: u64) -> PathBuf {
        dir.join(format!("{number:010}.{STEP}"))
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Memory(steps) => steps.len(),
            Self::Disk { numbers, .. } => numbers.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn push(&mut self, step: Step) -> Result<()> {
        match self {
            Self::Memory(steps) => steps.push(step),
            Self::Disk { dir, numbers } => {
                let number = numbers.last().map_or(1, |n| n + 1);
                let path = Self::path(dir, number);
                crate::project::write_atomic(&path, &encode(&step)?)
                    .with_context(|| format!("writing {}", path.display()))?;
                numbers.push(number);
            }
        }
        Ok(())
    }

    pub fn pop(&mut self) -> Result<Option<Step>> {
        match self {
            Self::Memory(steps) => Ok(steps.pop()),
            Self::Disk { dir, numbers } => {
                let Some(&number) = numbers.last() else {
                    return Ok(None);
                };
                let path = Self::path(dir, number);
                let bytes =
                    fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
                let step = decode(&bytes).with_context(|| path.display().to_string())?;
                fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
                numbers.pop();
                Ok(Some(step))
            }
        }
    }

    /// Drops the oldest step.
    pub fn drop_oldest(&mut self) -> Result<()> {
        match self {
            Self::Memory(steps) => {
                if !steps.is_empty() {
                    steps.remove(0);
                }
            }
            Self::Disk { dir, numbers } => {
                if let Some(&number) = numbers.first() {
                    let path = Self::path(dir, number);
                    fs::remove_file(&path)
                        .with_context(|| format!("removing {}", path.display()))?;
                    numbers.remove(0);
                }
            }
        }
        Ok(())
    }

    pub fn clear(&mut self) -> Result<()> {
        while !self.is_empty() {
            self.drop_oldest()?;
        }
        Ok(())
    }
}

/// Seconds since 1970, for the journal and the backups' names.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A line of the journal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Seconds since 1970.
    pub time: u64,
    pub author: String,
    /// The operation's name.
    pub op: String,
    /// What it did, in a few words.
    pub told: String,
    /// The request, as JSON, for a replay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<serde_json::Value>,
}

/// Adds `entry` to the journal of the history `history`.
pub fn record(history: &Path, entry: &Entry) -> Result<()> {
    fs::create_dir_all(history).with_context(|| format!("creating {}", history.display()))?;
    let path = history.join(JOURNAL);
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    let line = serde_json::to_string(entry)?;
    writeln!(file, "{line}").with_context(|| format!("writing {}", path.display()))
}

/// The last `count` entries of the journal of the history `history`.
pub fn journal(history: &Path, count: usize) -> Vec<Entry> {
    let Ok(text) = fs::read_to_string(history.join(JOURNAL)) else {
        return Vec::new();
    };
    let entries: Vec<Entry> = text
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let skip = entries.len().saturating_sub(count);
    entries.into_iter().skip(skip).collect()
}

/// Copies the files that a save at `time` replaces, `(relative name, path)`, into a backup of
/// its own under the history, keeping the newest backups; answers its directory, none with
/// nothing to keep.
pub fn back_up(history: &Path, time: u64, files: &[(String, PathBuf)]) -> Result<Option<PathBuf>> {
    let existing: Vec<&(String, PathBuf)> =
        files.iter().filter(|(_, path)| path.is_file()).collect();
    if existing.is_empty() {
        return Ok(None);
    }
    let backups = history.join(BACKUPS);
    let mut dir = backups.join(time.to_string());
    let mut n = 1;
    while dir.exists() {
        dir = backups.join(format!("{time}-{n}"));
        n += 1;
    }
    for (name, path) in existing {
        let to = dir.join(name);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        fs::copy(path, &to).with_context(|| format!("backing up {}", path.display()))?;
    }
    let mut kept: Vec<PathBuf> = fs::read_dir(&backups)
        .map(|entries| entries.filter_map(Result::ok).map(|e| e.path()).collect())
        .unwrap_or_default();
    kept.sort();
    while kept.len() > KEPT_BACKUPS {
        let oldest = kept.remove(0);
        let _ = fs::remove_dir_all(oldest);
    }
    Ok(Some(dir))
}

/// The backups of the history, the newest first.
pub fn backups(history: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(history.join(BACKUPS))
        .map(|entries| entries.filter_map(Result::ok).map(|e| e.path()).collect())
        .unwrap_or_default();
    found.sort();
    found.reverse();
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::tests::cell;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("opensacred-history-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn step(label: &str) -> Step {
        Step {
            label: label.to_owned(),
            author: "you".to_owned(),
            changes: vec![Change {
                x: 3,
                y: -4,
                before: cell(1, 0x40),
                after: cell(2, 0x41),
            }],
            areas: vec![AreaChange {
                x: 1,
                y: 2,
                before: [0, 0],
                after: [4, 0],
            }],
            objects: Vec::new(),
            sectors: Vec::new(),
            life: Vec::new(),
        }
    }

    #[test]
    fn a_step_written_before_the_areas_reads_with_none() {
        #[derive(Serialize)]
        struct Old<'a> {
            label: &'a str,
            author: &'a str,
            changes: Vec<Change>,
        }
        let old = step("old");
        let raw = postcard::to_stdvec(&Old {
            label: &old.label,
            author: &old.author,
            changes: old.changes.clone(),
        })
        .unwrap();
        let read = decode(&miniz_oxide::deflate::compress_to_vec(&raw, 6)).unwrap();
        assert_eq!(read.changes, old.changes);
        assert!(read.areas.is_empty());
        assert_eq!(decode(&encode(&old).unwrap()).unwrap(), old);
        assert!(decode(&miniz_oxide::deflate::compress_to_vec(b"\x05", 6)).is_err());
    }

    #[test]
    fn a_step_written_before_the_objects_reads_with_none() {
        #[derive(Serialize)]
        struct Old<'a> {
            label: &'a str,
            author: &'a str,
            changes: Vec<Change>,
            areas: Vec<AreaChange>,
        }
        let old = step("old");
        let raw = postcard::to_stdvec(&Old {
            label: &old.label,
            author: &old.author,
            changes: old.changes.clone(),
            areas: old.areas.clone(),
        })
        .unwrap();
        let read = decode(&miniz_oxide::deflate::compress_to_vec(&raw, 6)).unwrap();
        assert_eq!(read, old);
    }

    #[test]
    fn a_step_written_before_the_areas_own_changes_reads_with_none() {
        #[derive(Serialize)]
        struct Old<'a> {
            label: &'a str,
            author: &'a str,
            changes: Vec<Change>,
            areas: Vec<AreaChange>,
            objects: Vec<ObjectsChange>,
        }
        let old = step("old");
        let raw = postcard::to_stdvec(&Old {
            label: &old.label,
            author: &old.author,
            changes: old.changes.clone(),
            areas: old.areas.clone(),
            objects: Vec::new(),
        })
        .unwrap();
        assert_eq!(
            decode(&miniz_oxide::deflate::compress_to_vec(&raw, 6)).unwrap(),
            old
        );
        let mut new = step("new");
        new.sectors.push(SectorChange::Buildings {
            x: 1,
            y: 2,
            before: (Vec::new(), Vec::new()),
            after: (Vec::new(), Vec::new()),
        });
        // An entry with its empty fields, which the index's own form leaves out, reads back whole.
        let bare = SectorEntry {
            x: 1,
            y: 2,
            id: 3,
            file: "sectors/1-2.sector".into(),
            music: 0,
            area: 0,
            dungeon: false,
            weather: Vec::new(),
            nature: 0,
            reach: None,
        };
        new.sectors.push(SectorChange::Entry {
            x: 1,
            y: 2,
            before: Some(bare.clone()),
            after: None,
        });
        new.sectors.push(SectorChange::Entry {
            x: 1,
            y: 2,
            before: None,
            after: Some(SectorEntry {
                nature: 4,
                reach: Some([1, 2, 3, 4]),
                ..bare
            }),
        });
        assert_eq!(decode(&encode(&new).unwrap()).unwrap(), new);
        // A step written before the map's life was edited keeps its areas' changes.
        #[derive(Serialize)]
        struct BeforeLife<'a> {
            label: &'a str,
            author: &'a str,
            changes: Vec<Change>,
            areas: Vec<AreaChange>,
            objects: Vec<ObjectsChange>,
            sectors: Vec<SectorChange>,
        }
        let raw = postcard::to_stdvec(&BeforeLife {
            label: &new.label,
            author: &new.author,
            changes: new.changes.clone(),
            areas: new.areas.clone(),
            objects: Vec::new(),
            sectors: new.sectors.clone(),
        })
        .unwrap();
        let read = decode(&miniz_oxide::deflate::compress_to_vec(&raw, 6)).unwrap();
        assert_eq!(read.sectors, new.sectors);
        assert!(read.life.is_empty());
        // And a step of the life reads back whole.
        let mut lived = step("life");
        lived.life.push(crate::life::Change {
            id: 4,
            before: None,
            after: Some(crate::life::Thing::Portal(crate::life::Portal {
                from: [1, 2],
                to: [3, 4],
                from_floor: 0,
                to_floor: 0,
                both_ways: false,
            })),
        });
        assert_eq!(decode(&encode(&lived).unwrap()).unwrap(), lived);
        assert_eq!(new.sectors[0].at(), (1, 2));
    }

    #[test]
    fn an_objects_change_keeps_the_run_between_what_both_share() {
        let object = |kind: u32| StaticObject {
            cell: 5,
            kind,
            flags: 0,
            x: 0,
            y: 0,
            record: 0,
            type_flags: 0,
            mask: 1,
            sprite: 0,
            miniature: None,
            shadow: None,
            floor: None,
            children: Vec::new(),
        };
        let before: Vec<StaticObject> = [1, 2, 3, 4, 5].map(object).to_vec();
        let after: Vec<StaticObject> = [1, 2, 9, 9, 4, 5].map(object).to_vec();
        let change = ObjectsChange::between(0, 0, &before, &after);
        assert_eq!(change.at, 2);
        assert_eq!(change.before, vec![object(3)]);
        assert_eq!(change.after, vec![object(9), object(9)]);
        let mut statics = before.clone();
        assert!(change.apply(&mut statics, true));
        assert_eq!(statics, after);
        assert!(change.apply(&mut statics, false));
        assert_eq!(statics, before);
        // A list that is not as the step left it is not touched.
        assert!(!change.apply(&mut statics, false));
        assert_eq!(statics, before);
        // Lists alike change nothing; one emptied keeps the whole list.
        assert!(
            ObjectsChange::between(0, 0, &before, &before)
                .before
                .is_empty()
        );
        assert_eq!(ObjectsChange::between(0, 0, &before, &[]).before.len(), 5);
    }

    #[test]
    fn a_stack_on_disk_keeps_its_steps_for_the_next_process() {
        let dir = scratch("stack");
        let mut stack = Stack::on_disk(&dir).unwrap();
        stack.push(step("a")).unwrap();
        stack.push(step("b")).unwrap();
        stack.push(step("c")).unwrap();
        stack.drop_oldest().unwrap();
        // Another process opens it.
        let mut again = Stack::on_disk(&dir).unwrap();
        assert_eq!(again.len(), 2);
        assert_eq!(again.pop().unwrap().unwrap(), step("c"));
        assert_eq!(again.pop().unwrap().unwrap().label, "b");
        assert!(again.pop().unwrap().is_none());
        again.push(step("d")).unwrap();
        again.clear().unwrap();
        assert!(Stack::on_disk(&dir).unwrap().is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn the_journal_keeps_its_lines_and_the_backups_their_files() {
        let dir = scratch("journal");
        for k in 0..5 {
            record(
                &dir,
                &Entry {
                    time: k,
                    author: "agent".into(),
                    op: "paint".into(),
                    told: format!("painted {k}"),
                    request: None,
                },
            )
            .unwrap();
        }
        let last = journal(&dir, 2);
        assert_eq!(last.iter().map(|e| e.time).collect::<Vec<_>>(), vec![3, 4]);
        let saved = dir.join("layer").join("a.sector");
        crate::project::write_atomic(&saved, b"old").unwrap();
        let backup = back_up(
            &dir,
            7,
            &[
                ("sectors/a.sector".into(), saved.clone()),
                ("sectors/b.sector".into(), dir.join("missing")),
            ],
        )
        .unwrap()
        .unwrap();
        assert_eq!(fs::read(backup.join("sectors/a.sector")).unwrap(), b"old");
        assert!(!backup.join("sectors/b.sector").exists());
        assert_eq!(backups(&dir), vec![backup]);
        let _ = fs::remove_dir_all(dir);
    }
}
