//! The editor's land tools (`opensacred_mapedit::relief`): the heights raised, lowered, smoothed
//! or flattened, the light shaded, and liquids laid or taken off, over the cells the brush, a
//! rectangle or a fill covers. A stroke raises, lowers, flattens or shades a corner once, at the
//! strongest the brush reached it, from where it was as the stroke began; smoothing repeats as
//! the brush passes; flattening brings the land to the height of the cell where the stroke began.
//! An area's two liquid materials change as a step of their own.

use std::collections::HashMap;

use bevy::prelude::*;
use opensacred_data::world::Cell;
use opensacred_mapedit::coords::{self, GlobalCell};
use opensacred_mapedit::relief::{self, Corner, Land, MATERIALS, Water};

use super::camera::Look;
use super::edits::{self, Edits};
use super::tools::{LandMode, Layer, ShadeMode, Tools, WaterMode};
use super::view::View;

/// A stroke of a land tool under way.
#[derive(Resource, Default, Debug)]
pub struct Stroke {
    /// The strongest each corner was reached so far.
    reached: HashMap<Corner, f32>,
    /// The height flattening brings the land to: the cell's where the stroke began.
    target: Option<i32>,
}

/// What the land tools do now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shaping {
    Corners(Land),
    Water(Water),
}

/// What `tools` do to the land, none for the layers that paint cells; flattening to `target`.
pub fn shaping(tools: &Tools, target: Option<i32>) -> Option<Shaping> {
    let amount = i32::from(tools.amount);
    Some(match tools.layer {
        Layer::Heights => Shaping::Corners(match tools.land {
            LandMode::Raise => Land::Raise(amount),
            LandMode::Lower => Land::Raise(-amount),
            LandMode::Smooth => Land::Smooth(0.5),
            LandMode::Flatten => Land::Flatten(target.unwrap_or(0)),
        }),
        Layer::Light => Shaping::Corners(match tools.shade {
            ShadeMode::Darken => Land::Brighten(-relief::LIGHT_STEP),
            ShadeMode::Lighten => Land::Brighten(relief::LIGHT_STEP),
            ShadeMode::Set => Land::Light(tools.level),
            ShadeMode::Smooth => Land::SmoothLight(0.5),
        }),
        Layer::Water => Shaping::Water(match tools.water {
            WaterMode::Add => Water::Add {
                slot: tools.slot,
                depth: i32::from(tools.depth),
                walkable: tools.ford,
            },
            WaterMode::Remove => Water::Remove {
                nature: tools.dry_nature,
            },
        }),
        Layer::Tiles
        | Layer::Blends
        | Layer::Blocked
        | Layer::Ground
        | Layer::Settlement
        | Layer::Objects
        | Layer::Areas
        | Layer::Stamps
        | Layer::Life => {
            return None;
        }
    })
}

/// What a fill of the land tools spreads over: the cells alike for them.
pub fn region_key(shaping: Shaping, cell: &Cell) -> u64 {
    match shaping {
        Shaping::Corners(land) => land.region_key(cell),
        Shaping::Water(water) => water.region_key(cell),
    }
}

/// Starts a stroke at the cell `at`.
pub fn start(world: &mut World, at: GlobalCell) {
    let target = {
        let view = world.resource::<View>();
        relief::mean_height(&[at], &|c| view.cell(c).cloned())
    };
    *world.resource_mut::<Stroke>() = Stroke {
        reached: HashMap::new(),
        target,
    };
}

/// Shapes the land over `cells` within the stroke under way; answers the cells changed.
pub fn apply(world: &mut World, cells: &[GlobalCell]) -> Result<usize, String> {
    let tools = world.resource::<Tools>().clone();
    let target = world.resource::<Stroke>().target;
    let Some(shaping) = shaping(&tools, target) else {
        return Err("the tools paint cells now".into());
    };
    let reached = match shaping {
        Shaping::Corners(land) => {
            let mut stroke = world.resource_mut::<Stroke>();
            let mut due = Vec::new();
            for (corner, strength) in relief::reach(cells, tools.soft) {
                let before = stroke.reached.get(&corner).copied().unwrap_or(0.0);
                // Smoothing repeats; the rest do a corner once, at its strongest.
                if !land.once() || strength > before {
                    stroke.reached.insert(corner, strength.max(before));
                    due.push((corner, strength.max(before)));
                }
            }
            due
        }
        Shaping::Water(_) => Vec::new(),
    };
    let changed = {
        let view = world.resource::<View>();
        let doc = &world.resource::<Edits>().doc;
        let now = |c: GlobalCell| view.cell(c).cloned();
        let start = |c: GlobalCell| doc.before_gesture(c).cloned().or_else(|| now(c));
        match shaping {
            Shaping::Corners(land) => {
                relief::land(land, &reached, &now, &start, tools.keep_buildings)
            }
            Shaping::Water(water) => relief::water(water, cells, &now, tools.keep_buildings),
        }
    };
    Ok(world.resource_scope(|world, mut edits: Mut<Edits>| {
        edits::put(&mut edits, &mut world.resource_mut::<View>(), changed)
    }))
}

/// The sector in the view's middle.
pub fn here(world: &World) -> Option<(u32, u32)> {
    let look = world.resource::<Look>();
    coords::sector_at_screen((look.at.x, look.at.y))
}

/// Sets the liquid material of slot `slot` (0 or 1) of sector `at` to `material`, as a step;
/// answers its line.
pub fn set_material(world: &mut World, at: (u32, u32), slot: usize, material: u8) -> String {
    if usize::from(material) >= MATERIALS.len() || slot > 1 {
        return format!("no liquid {} material {material}", slot + 1);
    }
    if world.resource::<View>().sector(at).is_none() {
        return format!("sector {},{} is not shown", at.0, at.1);
    }
    edits::begin(world, "liquid");
    let changed = world.resource_scope(|world, mut edits: Mut<Edits>| {
        let view = world.resource::<View>();
        let changed = edits.doc.set_liquids(
            at,
            |at| view.sector(at).cloned(),
            |liquids| {
                liquids[slot] = material;
                true
            },
        );
        if changed && let Some(sector) = edits.doc.sector(at).cloned() {
            world.resource_mut::<View>().replace(at, sector);
        }
        changed
    });
    edits::finish(world);
    if changed {
        format!(
            "sector {},{}: liquid {} is {}",
            at.0,
            at.1,
            slot + 1,
            relief::material_name(material)
        )
    } else {
        format!(
            "sector {},{}: liquid {} was {} already",
            at.0,
            at.1,
            slot + 1,
            relief::material_name(material)
        )
    }
}

pub struct LandPlugin;

impl Plugin for LandPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Stroke>();
    }
}
