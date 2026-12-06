//! The sectors that the editor shows: those its view meets, built off the main thread by the
//! game's renderer (`terrain`, `statics`, `liquids`) and spawned one a frame, those left far
//! behind despawned; their data kept beside them for the editor's picking and overlays. A sector
//! that the map's edits changed is built from its edited data, and its ground and its liquids,
//! and its objects where they changed, are built again off the main thread after each change and
//! put in place of the old; it is taken to reach as far as its heights and its objects do past
//! what the world's index tells. The areas that the map makes join the world's as they are made,
//! and those it takes away leave it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::{Result, anyhow};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use bevy::window::PrimaryWindow;
use opensacred_data::world::{Cell, Sector};
use opensacred_mapedit::coords::{self, GlobalCell};
use opensacred_mapedit::doc::Doc;
use opensacred_mapedit::store::default_file;

use super::camera::Look;
use super::edits::Edits;
use crate::game::{AppState, Data};
use crate::liquids::{self, Liquids};
use crate::parallel::Spread;
use crate::sheet_pool::SheetPool;
use crate::{blended, sectors, statics, terrain};

/// The most sectors shown at once: each holds up to some 200 of the sheet pool's 1,024 tile
/// sheets.
const MOST: usize = 14;
/// The sectors built at once.
const AT_ONCE: usize = 3;
/// How far beyond the view a sector shown stays.
const KEPT: f64 = 1.5;
/// The reach of a sector whose index tells none: the most that any sector's sprites reach.
const MOST_REACH: [u16; 4] = [2048, 1024, 1024, 1024];
/// The tile sheets kept decoded for building edited grounds again, some three sectors' worth.
const KEPT_SHEETS: usize = 600;

/// A sector's place in the world's grid.
type At = (u32, u32);

/// The entities of a sector spawned: its ground's, its liquids', and the rest.
#[derive(Default)]
struct Shown {
    ground: Vec<Entity>,
    liquids: Vec<Entity>,
    rest: Vec<Entity>,
}

impl Shown {
    fn all(self) -> impl Iterator<Item = Entity> {
        self.ground.into_iter().chain(self.liquids).chain(self.rest)
    }
}

/// A sector's ground and liquids built again, and its objects where they changed.
type Regrind = Result<(terrain::Ground, liquids::Surfaces, Option<statics::Statics>)>;

/// A sector built, waiting to spawn.
struct Built {
    sector: Arc<Sector>,
    ground: terrain::Ground,
    liquids: liquids::Surfaces,
    statics: statics::Statics,
}

/// The sectors shown and on their way.
#[derive(Resource, Default)]
pub struct View {
    /// How far each sector of the world draws past its cells.
    reach: HashMap<(u32, u32), [u16; 4]>,
    loaded: HashMap<(u32, u32), Shown>,
    /// The data of the sectors spawned.
    sectors: HashMap<(u32, u32), Arc<Sector>>,
    /// Counts the changes of the sectors spawned.
    revision: u64,
    /// The revision at which each sector spawned last changed.
    generations: HashMap<At, u64>,
    /// The sectors whose ground is to be built again from their data, those whose objects are too,
    /// and those being built.
    stale: HashSet<At>,
    stale_objects: HashSet<At>,
    regrinding: HashMap<At, Task<Regrind>>,
    /// The tile sheets decoded for those builds.
    decoded: Arc<terrain::Decoded>,
    /// Entities to despawn, of sectors dropped.
    doomed: Vec<Entity>,
    building: HashMap<(u32, u32), Task<Result<Built>>>,
    ready: Vec<((u32, u32), Built)>,
    failed: HashSet<(u32, u32)>,
    wanted: Vec<(u32, u32)>,
    /// Whether `wanted` is of where the editor looks now.
    looked: bool,
    /// The game's shared data, for the objects' sprites.
    shared: Option<Arc<sectors::Shared>>,
}

impl View {
    /// The sectors spawned.
    pub fn shown(&self) -> usize {
        self.loaded.len()
    }

    /// The sectors on their way.
    pub fn coming(&self) -> usize {
        self.wanted
            .iter()
            .filter(|at| !self.loaded.contains_key(at) && !self.failed.contains(at))
            .count()
    }

    /// The sectors that did not build.
    pub fn failed(&self) -> usize {
        self.failed.len()
    }

    /// Whether the world has a sector at `at`.
    pub fn has(&self, at: (u32, u32)) -> bool {
        self.reach.contains_key(&at)
    }

    /// Sector `at`'s data, if it is spawned.
    pub fn sector(&self, at: (u32, u32)) -> Option<&Arc<Sector>> {
        self.sectors.get(&at)
    }

    /// The sectors spawned and their data.
    pub fn sectors(&self) -> impl Iterator<Item = (&(u32, u32), &Arc<Sector>)> {
        self.sectors.iter()
    }

    /// The cell `cell` of a sector spawned.
    pub fn cell(&self, cell: GlobalCell) -> Option<&Cell> {
        self.sectors.get(&cell.sector()?)?.cells.get(cell.index())
    }

    /// A number that changes whenever a sector comes, goes or changes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// A number that changes whenever sector `at` comes or changes.
    pub fn generation(&self, at: At) -> u64 {
        self.generations.get(&at).copied().unwrap_or(0)
    }

    /// Shows `sector` as sector `at`'s data if it is spawned, its ground to be built again, and
    /// takes it to reach as far as its heights raise or lower its corners.
    pub fn replace(&mut self, at: At, sector: Arc<Sector>) {
        let Some(shown) = self.sectors.get_mut(&at) else {
            return;
        };
        let reach = self.reach.entry(at).or_insert(MOST_REACH);
        if shown.statics != sector.statics {
            self.stale_objects.insert(at);
            if let Some(shared) = &self.shared {
                for (most, now) in reach.iter_mut().zip(sector.reach(&shared.sprites)) {
                    *most = (*most).max(now);
                }
            }
        }
        for &height in sector.cells.iter().flat_map(|cell| &cell.heights) {
            let pixels = u16::from(height.unsigned_abs());
            if height > 0 {
                reach[0] = reach[0].max(pixels);
            } else {
                reach[1] = reach[1].max(pixels);
            }
        }
        *shown = sector;
        self.revision += 1;
        self.generations.insert(at, self.revision);
        self.stale.insert(at);
    }

    /// Drops sector `at`, to be read and built again.
    pub fn forget(&mut self, at: At) {
        if let Some(shown) = self.loaded.remove(&at) {
            self.doomed.extend(shown.all());
        }
        self.sectors.remove(&at);
        self.stale.remove(&at);
        self.stale_objects.remove(&at);
        self.regrinding.remove(&at);
        self.ready.retain(|(ready, _)| *ready != at);
        self.building.remove(&at);
        self.revision += 1;
    }

    /// Takes area `at`, which the map made, into the world, to be shown where the editor looks.
    pub fn add(&mut self, at: At) {
        if let std::collections::hash_map::Entry::Vacant(entry) = self.reach.entry(at) {
            entry.insert(MOST_REACH);
            self.failed.remove(&at);
            self.looked = false;
            self.revision += 1;
        }
    }

    /// Takes area `at`, which the map took away, out of the world.
    pub fn remove(&mut self, at: At) {
        self.forget(at);
        self.reach.remove(&at);
        self.failed.remove(&at);
        self.looked = false;
    }

    /// Takes in the areas that the map made or took away.
    pub fn know(&mut self, doc: &Doc) {
        for (&at, entry) in doc.entries() {
            match entry {
                Some(_) => self.add(at),
                None => self.remove(at),
            }
        }
    }

    /// Whether some edited sector's ground is still being built again.
    pub fn regrinding(&self) -> bool {
        !self.stale.is_empty() || !self.regrinding.is_empty()
    }

    /// Tells it that the editor looks elsewhere, which it has not looked at yet.
    pub fn moved(&mut self) {
        self.looked = false;
    }

    /// Whether every sector of the view, if it has any, is shown or known to fail, and no edited
    /// ground waits to be shown.
    pub fn is_ready(&self) -> bool {
        self.looked && self.coming() == 0 && !self.regrinding()
    }
}

/// Whether the editor has drawn all that its view shows.
pub fn ready(world: &World) -> bool {
    world.get_resource::<View>().is_some_and(View::is_ready)
}

/// Sector `at` as the files have it: the file the world's index names, else, for an area that
/// the map made and saved, the file of the map's name for it in the project's layer.
pub fn read(shared: &sectors::Shared, at: At) -> Result<Option<Sector>> {
    if let Some(sector) = terrain::read_sector(&shared.assets, &shared.world, at)? {
        return Ok(Some(sector));
    }
    let path = shared.assets.join("world").join(default_file(at));
    if !crate::files::modded(&path) {
        return Ok(None);
    }
    let bytes = crate::files::read(&path).map_err(|e| anyhow!("{}: {e}", path.display()))?;
    Ok(Some(Sector::decode(&bytes)?))
}

/// Sector `at` of the world, built from its edited data if it has any, else from the files.
fn build(shared: &sectors::Shared, at: (u32, u32), edited: Option<Arc<Sector>>) -> Result<Built> {
    let sector = match edited {
        Some(sector) => Sector::clone(&sector),
        None => read(shared, at)?.ok_or_else(|| anyhow!("the world has no such sector"))?,
    };
    let decoded = terrain::Decoded::default();
    let ground = terrain::build(
        &shared.assets,
        &shared.world,
        &sector,
        Spread::Alone,
        &decoded,
    )?;
    let statics = statics::build(
        &shared.assets,
        &shared.world,
        &shared.sprites,
        shared.shadows.as_deref(),
        &sector,
        Spread::Alone,
    )?;
    Ok(Built {
        ground,
        liquids: liquids::build(&sector),
        statics,
        sector: Arc::new(sector),
    })
}

pub(super) fn index(mut view: ResMut<View>, data: Res<Data>) {
    view.shared = Some(Arc::clone(&data.0));
    view.reach = data
        .0
        .world
        .sectors
        .iter()
        .map(|entry| ((entry.x, entry.y), entry.reach.unwrap_or(MOST_REACH)))
        .collect();
}

/// Starts what the view lacks, takes in what is built and despawns what is left behind.
fn follow(
    mut commands: Commands,
    mut view: ResMut<View>,
    (look, data, edits): (Res<Look>, Res<Data>, Res<Edits>),
    window: Single<&Window, With<PrimaryWindow>>,
) {
    let view = &mut *view;
    for entity in view.doomed.drain(..) {
        commands.entity(entity).try_despawn();
    }
    let half = look.half(Vec2::new(window.width(), window.height()));
    let in_view = |half: bevy::math::DVec2| {
        coords::sectors_in_view((look.at.x, look.at.y), (half.x, half.y), |at| {
            view.reach.get(&at).copied()
        })
    };
    let mut wanted = in_view(half);
    wanted.truncate(MOST);
    let mut kept: HashSet<(u32, u32)> = in_view(half * KEPT).into_iter().take(MOST).collect();
    kept.extend(wanted.iter().copied());
    view.wanted = wanted;
    view.looked = true;

    let far: Vec<(u32, u32)> = view
        .loaded
        .keys()
        .filter(|at| !kept.contains(at))
        .copied()
        .collect();
    for at in far {
        let shown = view.loaded.remove(&at).unwrap_or_default();
        for entity in shown.all() {
            commands.entity(entity).try_despawn();
        }
        view.sectors.remove(&at);
        view.stale.remove(&at);
        view.stale_objects.remove(&at);
        view.regrinding.remove(&at);
        view.revision += 1;
    }
    view.ready.retain(|(at, _)| kept.contains(at));
    view.building.retain(|at, _| kept.contains(at));

    let finished: Vec<((u32, u32), Result<Built>)> = view
        .building
        .iter_mut()
        .filter_map(|(&at, task)| block_on(poll_once(task)).map(|built| (at, built)))
        .collect();
    for (at, built) in finished {
        view.building.remove(&at);
        match built {
            Ok(built) => view.ready.push((at, built)),
            Err(e) => {
                error!("editor: sector {},{}: {e:#}", at.0, at.1);
                view.failed.insert(at);
            }
        }
    }

    for &at in &view.wanted {
        if view.building.len() >= AT_ONCE {
            break;
        }
        if view.loaded.contains_key(&at)
            || view.building.contains_key(&at)
            || view.failed.contains(&at)
            || view.ready.iter().any(|(ready, _)| *ready == at)
        {
            continue;
        }
        let shared = Arc::clone(&data.0);
        let edited = edits.doc.sector(at).cloned();
        let task = AsyncComputeTaskPool::get().spawn(async move { build(&shared, at, edited) });
        view.building.insert(at, task);
    }
}

/// Spawns one sector built.
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system takes its resources one by one"
)]
fn spawn(
    mut commands: Commands,
    mut view: ResMut<View>,
    assets: Res<AssetServer>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<blended::Sorted>>,
    mut sprite_materials: ResMut<Assets<statics::SpriteMaterial>>,
    (mut grounds, mut pool): (ResMut<Assets<terrain::GroundMaterial>>, ResMut<SheetPool>),
    mut liquids: ResMut<Liquids>,
    (glow, shadows, fade): (
        Option<Res<statics::Glow>>,
        Option<Res<statics::StaticShadows>>,
        Res<statics::Fade>,
    ),
) {
    let Some((at, mut built)) = (!view.ready.is_empty()).then(|| view.ready.remove(0)) else {
        return;
    };
    let ground = match terrain::spawn(
        &mut commands,
        built.ground,
        &mut pool,
        &mut images,
        &mut meshes,
        &mut grounds,
    ) {
        Ok(entities) => entities,
        Err(e) => {
            error!("editor: sector {},{}: its ground: {e:#}", at.0, at.1);
            view.failed.insert(at);
            return;
        }
    };
    let liquid = liquids::spawn(
        &mut commands,
        built.liquids,
        &mut liquids,
        &assets,
        &mut meshes,
        &mut materials,
    );
    let mut entities = Vec::new();
    let glows = std::mem::take(&mut built.statics.glows);
    if let Some(glow) = &glow {
        entities.extend(statics::spawn_glows(
            &mut commands,
            glows,
            &mut meshes,
            &glow.0,
        ));
    }
    entities.extend(statics::spawn(
        &mut commands,
        built.statics,
        &assets,
        &mut images,
        &mut meshes,
        &mut sprite_materials,
        statics::Common {
            fade: &fade,
            shadows: shadows.as_deref(),
        },
    ));
    view.loaded.insert(
        at,
        Shown {
            ground,
            liquids: liquid,
            rest: entities,
        },
    );
    view.sectors.insert(at, built.sector);
    view.revision += 1;
    let revision = view.revision;
    view.generations.insert(at, revision);
}

/// What a sector's objects are spawned with.
type ObjectsSpawn<'w> = (
    ResMut<'w, Assets<statics::SpriteMaterial>>,
    Option<Res<'w, statics::Glow>>,
    Option<Res<'w, statics::StaticShadows>>,
    Res<'w, statics::Fade>,
);

/// Builds the ground and the liquids of the edited sectors again off the main thread, and their
/// objects where they changed, and puts each in place of the old as it is built; a sector changed
/// again meanwhile is built once more after.
fn regrind(
    mut commands: Commands,
    mut view: ResMut<View>,
    data: Res<Data>,
    (mut pool, mut images): (ResMut<SheetPool>, ResMut<Assets<Image>>),
    (mut meshes, mut grounds): (
        ResMut<Assets<Mesh>>,
        ResMut<Assets<terrain::GroundMaterial>>,
    ),
    (assets, mut liquids, mut materials): (
        Res<AssetServer>,
        ResMut<Liquids>,
        ResMut<Assets<blended::Sorted>>,
    ),
    (mut sprite_materials, glow, shadows, fade): ObjectsSpawn,
) {
    let view = &mut *view;
    let finished: Vec<(At, Regrind)> = view
        .regrinding
        .iter_mut()
        .filter_map(|(&at, task)| block_on(poll_once(task)).map(|built| (at, built)))
        .collect();
    for (at, built) in finished {
        view.regrinding.remove(&at);
        let Some(shown) = view.loaded.get_mut(&at) else {
            continue;
        };
        let spawned = built.and_then(|(ground, surfaces, objects)| {
            let ground = terrain::spawn(
                &mut commands,
                ground,
                &mut pool,
                &mut images,
                &mut meshes,
                &mut grounds,
            )?;
            let liquid = liquids::spawn(
                &mut commands,
                surfaces,
                &mut liquids,
                &assets,
                &mut meshes,
                &mut materials,
            );
            let objects = objects.map(|mut objects| {
                let mut entities = Vec::new();
                let glows = std::mem::take(&mut objects.glows);
                if let Some(glow) = &glow {
                    entities.extend(statics::spawn_glows(
                        &mut commands,
                        glows,
                        &mut meshes,
                        &glow.0,
                    ));
                }
                entities.extend(statics::spawn(
                    &mut commands,
                    objects,
                    &assets,
                    &mut images,
                    &mut meshes,
                    &mut sprite_materials,
                    statics::Common {
                        fade: &fade,
                        shadows: shadows.as_deref(),
                    },
                ));
                entities
            });
            Ok((ground, liquid, objects))
        });
        match spawned {
            Ok((ground, liquid, objects)) => {
                let mut old: Vec<Entity> = std::mem::replace(&mut shown.ground, ground);
                old.extend(std::mem::replace(&mut shown.liquids, liquid));
                if let Some(objects) = objects {
                    old.extend(std::mem::replace(&mut shown.rest, objects));
                }
                for old in old {
                    commands.entity(old).try_despawn();
                }
            }
            Err(e) => error!("editor: sector {},{}: its edited ground: {e:#}", at.0, at.1),
        }
    }
    if view.decoded.count() > KEPT_SHEETS {
        view.decoded = Arc::new(terrain::Decoded::default());
    }
    let due: Vec<At> = view
        .stale
        .iter()
        .filter(|at| !view.regrinding.contains_key(at))
        .copied()
        .collect();
    for at in due {
        view.stale.remove(&at);
        let objects = view.stale_objects.remove(&at);
        let Some(sector) = view.sectors.get(&at).cloned() else {
            continue;
        };
        let shared = Arc::clone(&data.0);
        let decoded = Arc::clone(&view.decoded);
        let task = AsyncComputeTaskPool::get().spawn(async move {
            let ground = terrain::build(
                &shared.assets,
                &shared.world,
                &sector,
                Spread::Alone,
                &decoded,
            )?;
            let objects = if objects {
                Some(statics::build(
                    &shared.assets,
                    &shared.world,
                    &shared.sprites,
                    shared.shadows.as_deref(),
                    &sector,
                    Spread::Alone,
                )?)
            } else {
                None
            };
            Ok((ground, liquids::build(&sector), objects))
        });
        view.regrinding.insert(at, task);
    }
}

pub struct ViewPlugin;

impl Plugin for ViewPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<View>()
            .add_systems(Startup, index)
            .add_systems(
                Update,
                (follow, spawn, regrind, liquids::animate, liquids::beds)
                    .chain()
                    .run_if(in_state(AppState::Editor)),
            );
    }
}
