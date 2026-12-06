//! The areas of the world's grid in the editor (`opensacred_mapedit::areas`): a click of the
//! areas' layer chooses the area under the pointer, or the empty place of the grid there; the
//! palette tells the area's properties (its music, its region, its weather, its ambience, whether
//! it is a dungeon) and steps each through the values that the world's areas take, makes an area
//! on an empty place, like the area beside it, and takes away one that the map made. Each change
//! is one of the shared operations (`area_create`, `area_set`, `area_delete`), a step to undo.

use bevy::prelude::*;
use clap::ValueEnum;
use opensacred_data::world::SectorEntry;
use opensacred_mapedit::areas::{self, Choices};
use opensacred_mapedit::doc::{At, Doc, YOU};
use serde_json::{Value, json};

use super::agent;
use super::edits::Edits;
use super::view::View;
use crate::game::Data;
use crate::sound;

/// The area chosen, and the values that the world's areas take.
#[derive(Resource, Default)]
pub struct Areas {
    pub chosen: Option<At>,
    choices: Option<Choices>,
}

/// A property of an area that the palette steps through.
#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Property {
    Music,
    Region,
    Weather,
    /// Its nature: the fliers over the camera and the ambient loop.
    Ambience,
}

/// What the palette tells of the area chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct About {
    pub at: At,
    /// Its entry in the world's index as the map has it, none for an empty place.
    pub entry: Option<SectorEntry>,
    pub music: Option<String>,
    /// Whether the map made it, and so may take it away.
    pub made: bool,
}

impl About {
    /// Its music's name; none for 0, which keeps the music played before.
    pub fn music_label(&self) -> String {
        match (&self.entry, &self.music) {
            (_, Some(name)) => name.clone(),
            (Some(entry), None) if entry.music == 0 => "none (keeps the last)".to_owned(),
            (Some(entry), None) => entry.music.to_string(),
            (None, None) => String::new(),
        }
    }

    /// The line that tells it.
    pub fn line(&self) -> String {
        let (x, y) = self.at;
        match &self.entry {
            None => format!("no area at {x},{y}: Create makes one there, like the area beside it"),
            Some(entry) => format!(
                "area {x},{y} (id {}){}: music {}, region {}, weather {}, ambience {}{}",
                entry.id,
                if self.made { ", made by the map" } else { "" },
                self.music_label(),
                entry.area,
                areas::weather_name(&entry.weather),
                entry.nature,
                if entry.dungeon { ", a dungeon" } else { "" },
            ),
        }
    }
}

/// The name of the music of sound id `id`, as the sound's index has it (`MUSIC_WOOD01`).
pub fn music_of(index: Option<&sound::Index>, id: u32) -> Option<String> {
    index?
        .0
        .music
        .iter()
        .find(|m| m.id == Some(id))
        .map(|m| m.name.clone())
}

/// What the palette tells of the area chosen in `areas`, the map's edits `doc` over the world's
/// index of `data`.
pub fn about_of(
    areas: &Areas,
    data: &Data,
    doc: &Doc,
    sound: Option<&sound::Index>,
) -> Option<About> {
    let at = areas.chosen?;
    let base = &data.0.world;
    let entry = doc.entry(at, base);
    Some(About {
        at,
        music: entry.as_ref().and_then(|e| music_of(sound, e.music)),
        made: doc.made(at, base),
        entry,
    })
}

/// What the palette tells of the area chosen.
pub fn about(world: &World) -> Option<About> {
    about_of(
        world.resource::<Areas>(),
        world.resource::<Data>(),
        &world.resource::<Edits>().doc,
        world.get_resource::<sound::Index>(),
    )
}

/// The values that the world's areas take: the musics that have a name, by their names, after
/// none (0, which keeps the music played before).
fn choices(world: &mut World) -> Choices {
    if world.resource::<Areas>().choices.is_none() {
        let mut made = areas::choices(&world.resource::<Data>().0.world);
        let index = world.get_resource::<sound::Index>();
        made.music
            .retain(|c| c.value == 0 || music_of(index, c.value).is_some());
        made.music
            .sort_by_cached_key(|c| (c.value != 0, music_of(index, c.value)));
        made.regions.sort_by_key(|c| c.value);
        made.natures.sort_by_key(|c| c.value);
        world.resource_mut::<Areas>().choices = Some(made);
    }
    world
        .resource::<Areas>()
        .choices
        .clone()
        .unwrap_or_default()
}

/// The value after `now` among `values`, or before it, round; the first where `now` is none of
/// them.
fn next<T: PartialEq + Clone>(values: &[T], now: &T, forward: bool) -> Option<T> {
    let count = values.len();
    let index = match values.iter().position(|v| v == now) {
        Some(i) if forward => (i + 1) % count,
        Some(i) => (i + count - 1) % count,
        None => 0,
    };
    values.get(index).cloned()
}

/// Runs a shared operation as `you`.
fn operation(world: &mut World, request: &Value) -> Result<Value, String> {
    agent::run(world, request, YOU).map(|reply| reply.value)
}

/// The area chosen, or why there is none.
fn chosen(world: &World) -> Result<At, String> {
    world
        .resource::<Areas>()
        .chosen
        .ok_or_else(|| "no area chosen: click one with Areas (0)".to_owned())
}

/// Chooses the area of the grid at `at`, or its empty place; answers its line.
pub fn choose(world: &mut World, at: At) -> String {
    world.resource_mut::<Areas>().chosen = Some(at);
    about(world).map_or_else(String::new, |about| about.line())
}

/// Makes an area on the empty place chosen, like the area beside it, or like `like`.
pub fn create(world: &mut World, like: Option<At>) -> Result<String, String> {
    let at = chosen(world)?;
    let mut request = json!({"op": "area_create", "area": [at.0, at.1]});
    if let Some(like) = like {
        request["like"] = json!([like.0, like.1]);
    }
    let reply = operation(world, &request)?;
    world.resource_mut::<View>().moved();
    let like = match reply["like"].as_array() {
        Some(at) => format!(", like area {},{}", at[0], at[1]),
        None => String::new(),
    };
    Ok(format!(
        "made area {},{}{like}, id {}",
        at.0, at.1, reply["properties"]["id"]
    ))
}

/// Sets the chosen area's properties by the fields of `set`, as `area_set` takes them.
pub fn set(world: &mut World, set: Value) -> Result<String, String> {
    let at = chosen(world)?;
    let mut request = json!({"op": "area_set", "area": [at.0, at.1]});
    if let (Some(request), Value::Object(fields)) = (request.as_object_mut(), set) {
        request.extend(fields);
    }
    operation(world, &request)?;
    Ok(about(world).map_or_else(String::new, |about| about.line()))
}

/// Steps the chosen area's `property` to the next value that the world's areas take, or the one
/// before.
pub fn step(world: &mut World, property: Property, forward: bool) -> Result<String, String> {
    let entry = about(world)
        .and_then(|about| about.entry)
        .ok_or("no area there: create one first")?;
    let choices = choices(world);
    let fields = match property {
        Property::Music => {
            let values: Vec<u32> = choices.music.iter().map(|c| c.value).collect();
            json!({ "music": next(&values, &entry.music, forward) })
        }
        Property::Region => {
            let values: Vec<u8> = choices.regions.iter().map(|c| c.value).collect();
            json!({ "region": next(&values, &entry.area, forward) })
        }
        Property::Ambience => {
            let values: Vec<u8> = choices.natures.iter().map(|c| c.value).collect();
            json!({ "ambience": next(&values, &entry.nature, forward) })
        }
        Property::Weather => {
            let values: Vec<_> = choices.weathers.iter().map(|c| c.value.clone()).collect();
            let weather = next(&values, &entry.weather, forward).ok_or("no weathers known")?;
            let example = choices
                .weathers
                .iter()
                .find(|c| c.value == weather)
                .map(|c| c.example)
                .ok_or("no weathers known")?;
            json!({ "weather_from": [example.0, example.1] })
        }
    };
    set(world, fields)
}

/// Takes the chosen area away, which the map made; undo brings it back.
pub fn delete(world: &mut World) -> Result<String, String> {
    let at = chosen(world)?;
    operation(
        world,
        &json!({"op": "area_delete", "area": [at.0, at.1], "confirm": true}),
    )?;
    Ok(format!(
        "took area {},{} away: undo brings it back",
        at.0, at.1
    ))
}

pub struct AreasPlugin;

impl Plugin for AreasPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Areas>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_goes_round_the_values_and_starts_at_the_first_off_them() {
        let values = [3, 5, 9];
        assert_eq!(next(&values, &5, true), Some(9));
        assert_eq!(next(&values, &9, true), Some(3));
        assert_eq!(next(&values, &3, false), Some(9));
        assert_eq!(next(&values, &4, false), Some(3));
        assert_eq!(next::<u8>(&[], &4, true), None);
    }
}
