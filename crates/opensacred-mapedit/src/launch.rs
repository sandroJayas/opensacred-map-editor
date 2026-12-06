//! Starting the editor's program for the tools: as the map editor on a project, hidden or seen,
//! whose window then takes the tools' operations; or as the game on the project's map, its
//! unsaved and saved changes before the assets, a hero at an area, its remote control on a port
//! recorded in the project's profile (`playtest.json`) for the commands that ask it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::doc::At;
use crate::project::Project;
use crate::rpc;
use crate::workspace;

/// The game's record in the project's profile.
const PLAYTEST: &str = "playtest.json";

/// A port of the loopback that the system gives, free when asked.
pub fn free_port() -> Result<u16> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).context("a free port")?;
    Ok(listener.local_addr()?.port())
}

/// The editor's program and the assets the project was last opened with.
fn program_and_assets(project: &Project) -> Result<(PathBuf, PathBuf)> {
    let program = project.meta.editor.clone().ok_or_else(|| {
        anyhow!("the project does not know the editor's program yet: open it once in the editor")
    })?;
    let assets = project.meta.assets.clone().ok_or_else(|| {
        anyhow!("the project does not know its assets yet: open it once in the editor")
    })?;
    Ok((program, assets))
}

/// The environment variable that names who opened an editor for the tools, which its lock tells.
pub const OPENED_BY: &str = "OPENSACRED_EDITOR_OPENED_BY";

/// Opens the project in the editor for `author`, hidden unless `visible`, and waits until it
/// takes operations; answers its port. An editor that has it open already serves.
pub fn editor_for(project: &Project, visible: bool, author: &str) -> Result<u16> {
    if let Some(port) =
        workspace::holder(project).and_then(|h| h.port.filter(|_| h.kind == "editor"))
    {
        return Ok(port);
    }
    let (program, assets) = program_and_assets(project)?;
    let profile = project.profile();
    let mut command = Command::new(&program);
    command
        .arg("--assets")
        .arg(&assets)
        .arg("--editor")
        .arg(project.root())
        .arg("--settings")
        .arg(profile.join("editor-settings.toml"))
        .arg("--log-file")
        .arg(profile.join("editor.log"))
        .args([
            "--windowed",
            "--width",
            "1600",
            "--height",
            "1000",
            "--mute",
        ])
        .env(OPENED_BY, author);
    if !visible {
        command.arg("--hidden");
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("starting {}", program.display()))?;
    // Its lock tells its port as it opens the project; it answers there a moment later.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(90) {
        let port = workspace::holder(project).and_then(|h| h.port.filter(|_| h.kind == "editor"));
        if let Some(port) = port
            && rpc::call(
                port,
                "opensacred/state",
                Value::Null,
                Duration::from_secs(5),
            )
            .is_ok()
        {
            return Ok(port);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    bail!(
        "the editor did not open the project in 90 seconds: see {}",
        profile.join("editor.log").display()
    )
}

/// The game started on the project's map.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Game {
    pub pid: u32,
    pub port: u16,
    pub area: [u32; 2],
}

fn record(project: &Project) -> PathBuf {
    project.profile().join(PLAYTEST)
}

/// The game started last on the project's map, if it still answers.
pub fn game_running(project: &Project) -> Option<Game> {
    let text = std::fs::read_to_string(record(project)).ok()?;
    let game: Game = serde_json::from_str(&text).ok()?;
    rpc::call(
        game.port,
        "opensacred/state",
        Value::Null,
        Duration::from_secs(5),
    )
    .ok()
    .map(|_| game)
}

/// Starts the game on the project's map, its unsaved changes too, a gladiator at `area`, hidden
/// and muted unless `visible`; one at a time.
pub fn game(project: &Project, area: At, visible: bool) -> Result<Game> {
    if let Some(game) = game_running(project) {
        bail!(
            "a game of this map runs already (pid {}): quit it first with game_quit",
            game.pid
        );
    }
    let (program, assets) = program_and_assets(project)?;
    let port = free_port()?;
    let profile = project.profile();
    let mut command = Command::new(&program);
    command
        .arg("--assets")
        .arg(&assets)
        .arg("--mod")
        .arg(project.unsaved())
        .arg("--mod")
        .arg(project.layer())
        .arg("--settings")
        .arg(profile.join("settings.toml"))
        .arg("--log-file")
        .arg(profile.join("play.log"))
        .args(["--windowed", "--width", "1600", "--height", "1000"])
        .arg("--remote")
        .arg(port.to_string());
    if !visible {
        command.args(["--hidden", "--mute"]);
    }
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("starting {}", program.display()))?;
    let start = Instant::now();
    loop {
        match rpc::call(
            port,
            "opensacred/state",
            Value::Null,
            Duration::from_secs(5),
        ) {
            Ok(_) => break,
            Err(_) if start.elapsed() < Duration::from_secs(60) => {
                std::thread::sleep(Duration::from_millis(250));
            }
            Err(e) => return Err(e.context("the game did not start")),
        }
    }
    rpc::call(
        port,
        "opensacred/exec",
        json!({"line": format!("new-game --class gladiator --sector {},{}", area.0, area.1)}),
        Duration::from_secs(30),
    )?;
    let game = Game {
        pid: child.id(),
        port,
        area: [area.0, area.1],
    };
    crate::project::write_atomic(&record(project), serde_json::to_string(&game)?.as_bytes())?;
    Ok(game)
}

/// Runs `line` in the game started on the map, once its hero stands in the world (up to two
/// minutes); answers its lines.
pub fn exec(project: &Project, line: &str) -> Result<Vec<String>> {
    let game = game_running(project)
        .ok_or_else(|| anyhow!("no game of this map runs: start one with playtest"))?;
    let start = Instant::now();
    loop {
        let state = rpc::call(
            game.port,
            "opensacred/state",
            Value::Null,
            Duration::from_secs(5),
        )?;
        if state.get("ready").and_then(Value::as_bool) == Some(true) {
            break;
        }
        if start.elapsed() > Duration::from_secs(120) {
            bail!("the game is still loading after two minutes");
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let output = rpc::call(
        game.port,
        "opensacred/exec",
        json!({"line": line}),
        Duration::from_secs(30),
    )?;
    Ok(output
        .get("output")
        .and_then(Value::as_array)
        .map(|lines| {
            lines
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default())
}

/// Ends the game started on the map, if one runs.
pub fn quit_game(project: &Project) -> Result<bool> {
    let Some(game) = game_running(project) else {
        return Ok(false);
    };
    let _ = rpc::call(
        game.port,
        "opensacred/exec",
        json!({"line": "quit"}),
        Duration::from_secs(5),
    );
    let _ = std::fs::remove_file(record(project));
    Ok(true)
}

/// The editor's program beside the program `me`, if it is there: for a project that does not
/// know its editor yet.
pub fn beside(me: &Path) -> Option<PathBuf> {
    let candidate = me.parent()?.join("opensacred-map-editor");
    candidate.is_file().then_some(candidate)
}
