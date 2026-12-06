//! The life that a map adds to the world (`opensacred_mapedit::life`): `life/placements.ron`
//! under the assets, which a map project's layer gives (`--mod`). Its creatures, its items and
//! its chests are placed through the scripts' records as a game loads, after the start script's
//! and before a save's (`npcs::Npcs::add`), so that the placements keep their indices and a save
//! keeps them as it keeps the world's own; its chests' contents are their `FillChest`s, which the
//! opening of a container fills it by beside its `Take:` function's ([`Fills`], `containers`);
//! its portals put the hero on their other cell as it steps on theirs ([`Portals`]), as the
//! scripts' base triggers do (`scripts::step_on`). A thing that the game cannot place (a type
//! without a model, a cell of no sector) is passed over as the scripts' are.

use std::collections::HashMap;
use std::path::Path;

use bevy::prelude::*;
use opensacred_data::netscript::Record;
use opensacred_mapedit::life::{self, Life, Way};

use crate::frame::{Playing, Step, Unpaused};
use crate::hero::{Arrival, Body};
use crate::terrain::Heights;
use crate::{files, iso, npcs, paths};

/// The `FillChest`s of the map's chests, by their placements' indices.
#[derive(Resource, Default, Debug, Clone)]
pub struct Fills(pub HashMap<usize, Vec<Record>>);

/// The ways of the map's portals.
#[derive(Resource, Default, Debug, Clone)]
pub struct Portals(pub Vec<Way>);

/// What placing the map's life gives the game.
#[derive(Default, Debug, Clone)]
pub struct Added {
    pub fills: Fills,
    pub portals: Portals,
}

/// The map's life under `assets`, none where there is none or it does not read.
fn read(assets: &Path) -> Option<Life> {
    let path = assets.join(life::FILE);
    if !files::exists(&path) {
        return None;
    }
    let read = files::read_to_string(&path)
        .map_err(anyhow::Error::from)
        .and_then(|text| Life::parse(&text));
    match read {
        Ok(life) => Some(life),
        Err(e) => {
            warn!("life: {}: {e:#}", path.display());
            None
        }
    }
}

/// Places the map's life under `assets` on `npcs`, `area` the area of a sector, as a game loads.
pub fn add(assets: &Path, npcs: &mut npcs::Npcs, area: impl Fn((u32, u32)) -> Option<u8>) -> Added {
    let Some(life) = read(assets) else {
        return Added::default();
    };
    let made = life::records(&life);
    let mut fills = HashMap::new();
    match npcs.add(&made.records, area) {
        Ok(added) => {
            for (position, index) in added.born {
                if let Some((_, records)) = made.fills.iter().find(|(at, _)| *at == position) {
                    fills.insert(index, records.clone());
                }
            }
            info!(
                "life: the map's {} things placed ({} of {} records), {} portal ways",
                life.placed.len(),
                added.placed,
                made.records.len(),
                made.ways.len()
            );
        }
        Err(e) => warn!("life: the map's life: {e:#}"),
    }
    Added {
        fills: Fills(fills),
        portals: Portals(made.ways),
    }
}

/// The hero that steps on a portal's cell, on its floor, is put on its other cell; a teleport onto
/// a portal's cell, and the step that lands there, take it nowhere.
fn portals(
    portals: Option<Res<Portals>>,
    heights: Option<Res<Heights>>,
    mut heroes: Query<(&mut Transform, &mut Body)>,
    mut at: Local<Option<(i32, i32)>>,
) {
    let (Some(portals), Some(heights)) = (portals, heights) else {
        return;
    };
    if portals.0.is_empty() {
        return;
    }
    let Ok((mut transform, mut body)) = heroes.single_mut() else {
        return;
    };
    let cell = paths::cell_of(transform.translation.x, transform.translation.z);
    let before = at.replace(cell);
    if body.landing() || before.is_none_or(|before| before == cell) {
        return;
    }
    let floor = heights.floor(body.level()).map_or(0, |(_, floor)| floor);
    let Some(way) = portals
        .0
        .iter()
        .find(|way| (way.from.0, way.from.1) == cell && way.from.2 == floor)
    else {
        return;
    };
    let (x, y, floor) = way.to;
    info!("life: the hero steps through a portal to {x},{y} on floor {floor}");
    #[expect(clippy::cast_precision_loss, reason = "a cell of the world")]
    let to = iso::ground(x as f32 + 0.5, y as f32 + 0.5);
    body.put(&mut transform, to, Arrival::On(Some(floor)));
    *at = Some((x, y));
}

pub struct LifePlugin;

impl Plugin for LifePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Fills>()
            .init_resource::<Portals>()
            .add_systems(
                Update,
                portals
                    .after(Step::HeroMove)
                    // The other cell comes in whole in its frame, as a script's teleport's.
                    .before(Step::Sectors)
                    .in_set(Playing)
                    .in_set(Unpaused),
            );
    }
}
