//! Playing the map: a game of its own process on the same assets with the project's changed files
//! before them, its unsaved changes (`unsaved/`, kept at every step) before those, its settings,
//! saves and log in the project's profile, the hero at a sector.

use std::process::{Child, Command, Stdio};

use bevy::prelude::*;

use super::Editor;
use super::camera::Look;
use super::view::View;
use opensacred_mapedit::coords;

/// The game playing the map, if one was started.
#[derive(Resource, Default)]
pub struct Playtest(Option<Child>);

/// What the last playtest asked for told, for the status line.
#[derive(Resource, Default)]
pub struct Told(pub String);

/// Starts the game at sector `at`, the editor going on.
fn play(world: &mut World, at: (u32, u32)) -> Result<String, String> {
    if !world.resource::<View>().has(at) {
        return Err(format!("there is no sector {},{} to play", at.0, at.1));
    }
    if let Some(child) = &mut world.resource_mut::<Playtest>().0
        && matches!(child.try_wait(), Ok(None))
    {
        return Err("a playtest is running already: quit it first".into());
    }
    let editor = world.resource::<Editor>();
    let profile = editor.project.profile();
    let unsaved = editor.project.unsaved();
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let child = Command::new(program)
        .arg("--assets")
        .arg(&editor.assets)
        .arg("--mod")
        .arg(&unsaved)
        .arg("--mod")
        .arg(editor.project.layer())
        .arg("--settings")
        .arg(profile.join("settings.toml"))
        .arg("--log-file")
        .arg(profile.join("play.log"))
        .args(["--windowed", "--width", "1600", "--height", "1000"])
        .args(["--class", "gladiator"])
        .arg("--sector")
        .arg(format!("{},{}", at.0, at.1))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("starting the game: {e}"))?;
    world.resource_mut::<Playtest>().0 = Some(child);
    Ok(format!("playing sector {},{}", at.0, at.1))
}

/// Starts the game at the sector in the middle of the view, telling how it went.
pub fn here(world: &mut World) -> Result<String, String> {
    let look = *world.resource::<Look>();
    let told = coords::sector_at_screen((look.at.x, look.at.y))
        .ok_or_else(|| "the view's middle is off the world".to_owned())
        .and_then(|at| play(world, at));
    match &told {
        Ok(line) => info!("editor: {line}"),
        Err(line) => warn!("editor: {line}"),
    }
    world.resource_mut::<Told>().0 = told.clone().unwrap_or_else(|e| e);
    told
}

pub struct PlaytestPlugin;

impl Plugin for PlaytestPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Playtest>().init_resource::<Told>();
    }
}
