//! `opensacred-mapedit`: the map editor's operations without its window, for AI agents and
//! scripts. `call` runs one operation (`ops`) and prints its reply; `tools` lists them with their
//! arguments' schemas; `mcp` serves them to an agent over the Model Context Protocol on standard
//! input and output (JSON-RPC 2.0, a message a line). Where the editor has the project open, an
//! operation goes to it (`opensacred/editor` of its remote control), so that a person sees it
//! there and nothing is written twice; else it runs here on the project's files under the
//! project's lock.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use clap::{Parser, Subcommand};
use opensacred_mapedit::headless::Headless;
use opensacred_mapedit::ops::{self, Reply};
use opensacred_mapedit::project::Project;
use opensacred_mapedit::workspace::{self, Holder};
use opensacred_mapedit::{history, launch, rpc};
use serde_json::{Value, json};

/// The protocol's version this server speaks when the client names none.
const MCP_VERSION: &str = "2025-06-18";
/// What the MCP server tells an agent before its first call.
const INSTRUCTIONS: &str = "Edit OpenSacred maps (the world of Sacred Gold). Call describe first: \
it tells the coordinates (cells [x, y] of the whole world, areas of 64 x 64 cells), the ground \
types, the layers and the limits. Look before you paint: area_info, cells_query, objects_list, \
render (a diagram map, as a picture or as text). Paint with paint: tiles (a tile set from \
tiles_list, laid by its pattern), blends, blocked cells, ground type or settlement, over a shape. \
Shape the land with terrain_raise, terrain_lower, terrain_smooth, terrain_flatten, light_paint and \
water_paint. Place scenery with object_place (a type from objects_catalog on a cell, or several \
scattered over a shape), and arrange it with object_move, object_copy and object_delete. Make \
an area on an empty place of the grid with area_create, set its music, region and weather with \
area_set (areas_list names the values the world uses), copy a rectangle of cells with its \
objects and whole buildings with region_copy, and keep one as a stamp to lay again (stamp_save, \
stamps_list, stamp_apply). Add life with creature_add, item_add, chest_add and portal_add (types \
from life_catalog; life_list, life_move, life_delete). Try an edit with dry_run first; every edit is one step that undo \
takes back. Check the result with \
render, with view (needs editor_open) and in the game itself (playtest, then game_cell). Save only \
when the person asked for it; never revert without their word.";

#[derive(Parser)]
#[command(
    name = "opensacred-mapedit",
    about = "The OpenSacred map editor's operations without its window, for AI agents and scripts"
)]
struct Cli {
    /// The map project's folder (OpenSacred/data/maps/NAME)
    #[arg(long)]
    project: PathBuf,
    /// The converted assets, where the project does not know them yet
    #[arg(long)]
    assets: Option<PathBuf>,
    /// The name the operations are made in, which the journal and the editor show
    #[arg(long, default_value = "agent")]
    author: String,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run one operation, a JSON request such as '{"op": "cell_get", "cell": [3232, 2592]}'
    Call {
        request: String,
        /// The directory the operation's pictures are written to (the project's cache by default)
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// The operations, what they do and their arguments' schemas, as JSON
    Tools,
    /// Serve the operations to an agent over MCP on standard input and output
    Mcp,
}

/// The tools of the program alone, beside the operations.
fn own_tools() -> Vec<Value> {
    vec![
        json!({"name": "editor_open", "description": "Open the map in the editor, hidden unless visible, so that view can draw it as the game does; a person sees the agent's changes live in a visible one. Operations then go through the editor.", "inputSchema": {"type": "object", "properties": {"visible": {"type": "boolean"}}, "additionalProperties": false}}),
        json!({"name": "editor_close", "description": "Close the editor that editor_open opened; unsaved changes stay unsaved on disk. A person's own editor stays open unless confirm.", "inputSchema": {"type": "object", "properties": {"confirm": {"type": "boolean"}}, "additionalProperties": false}}),
        json!({"name": "game_quit", "description": "End the game that playtest started.", "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false}}),
    ]
}

/// The operations served, with the program's own.
fn all_tools() -> Vec<Value> {
    let mut tools = ops::tools();
    tools.extend(own_tools());
    tools
}

/// What the program keeps between operations.
struct Session {
    root: PathBuf,
    assets: Option<PathBuf>,
    author: String,
    headless: Option<Headless>,
}

impl Session {
    /// The project, read anew.
    fn project(&self) -> Result<Project, String> {
        if !self.root.join(opensacred_mapedit::project::FILE).is_file() {
            return Err(format!(
                "{}: no map project there (open it once in the editor, or give --assets)",
                self.root.display()
            ));
        }
        Project::open_or_create(&self.root, "unknown").map_err(|e| format!("{e:#}"))
    }

    /// The editor that holds the project, if one does: its port.
    fn editor(&self) -> Option<(u16, Holder)> {
        let project = self.project().ok()?;
        let holder = workspace::holder(&project)?;
        let port = holder.port.filter(|_| holder.kind == "editor")?;
        Some((port, holder))
    }

    /// Runs the request `request`, `{"op": …, …}`.
    fn handle(&mut self, request: &Value) -> Result<Reply, String> {
        let op = request.get("op").and_then(Value::as_str).unwrap_or("");
        match op {
            "editor_open" => {
                let visible = request
                    .get("visible")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.headless_mut()?;
                let project = self.project()?;
                let port = launch::editor_for(&project, visible, &self.author)
                    .map_err(|e| format!("{e:#}"))?;
                return Ok(Reply {
                    value: json!({"open": true, "visible": visible, "port": port}),
                    images: Vec::new(),
                });
            }
            "editor_close" => {
                let confirm = request
                    .get("confirm")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let Some((port, holder)) = self.editor() else {
                    return Ok(Reply {
                        value: json!({"closed": false, "told": "no editor has the map open"}),
                        images: Vec::new(),
                    });
                };
                if holder.author != self.author && !confirm {
                    return Err(format!(
                        "the editor was opened by {}: ask them, or give confirm",
                        holder.author
                    ));
                }
                rpc::call(
                    port,
                    "opensacred/exec",
                    json!({"line": "quit"}),
                    Duration::from_secs(10),
                )
                .map_err(|e| format!("{e:#}"))?;
                // Done once it has let the map go.
                let start = std::time::Instant::now();
                while self.editor().is_some() && start.elapsed() < Duration::from_secs(20) {
                    std::thread::sleep(Duration::from_millis(100));
                }
                return Ok(Reply {
                    value: json!({"closed": true, "told": "unsaved changes stay unsaved on disk"}),
                    images: Vec::new(),
                });
            }
            // A game is a process of its own, which needs neither the lock nor the edits: started
            // and asked here, so that an editor never waits on it.
            "playtest" => {
                let area = request
                    .get("area")
                    .and_then(|a| serde_json::from_value::<[u32; 2]>(a.clone()).ok())
                    .ok_or("give area: [x, y]")?;
                let visible = request
                    .get("visible")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let project = self.project()?;
                let game = launch::game(&project, (area[0], area[1]), visible)
                    .map_err(|e| format!("{e:#}"))?;
                return Ok(Reply {
                    value: json!({
                        "started": true,
                        "pid": game.pid,
                        "area": game.area,
                        "told": "the game loads in a few seconds; game_cell waits for it",
                    }),
                    images: Vec::new(),
                });
            }
            "game_cell" => {
                let cell = request
                    .get("cell")
                    .and_then(|c| serde_json::from_value::<[i64; 2]>(c.clone()).ok())
                    .ok_or("give cell: [x, y]")?;
                let project = self.project()?;
                let lines = launch::exec(&project, &format!("cell-info {},{}", cell[0], cell[1]))
                    .map_err(|e| format!("{e:#}"))?;
                return Ok(Reply {
                    value: json!({"cell": cell, "game_says": lines}),
                    images: Vec::new(),
                });
            }
            "game_quit" => {
                let project = self.project()?;
                let quit = launch::quit_game(&project).map_err(|e| format!("{e:#}"))?;
                return Ok(Reply {
                    value: json!({"quit": quit}),
                    images: Vec::new(),
                });
            }
            _ => {}
        }
        if let Some((port, _)) = self.editor() {
            return bridge(port, request, &self.author);
        }
        let author = self.author.clone();
        let headless = self.headless_mut()?;
        headless.refresh().map_err(|e| format!("{e:#}"))?;
        let me = Holder::me("tool", &author, None);
        let lock = workspace::lock_waiting(&headless.project, &me, Duration::from_secs(10))
            .map_err(|e| format!("{e:#}"))?;
        let _lock = match lock {
            Ok(lock) => lock,
            Err(Some(holder)) if holder.kind == "editor" => {
                if let Some(port) = holder.port {
                    return bridge(port, request, &author);
                }
                return Err("the editor holds the map and takes no operations".into());
            }
            Err(holder) => {
                return Err(format!(
                    "the map is busy: {} holds it",
                    holder.map_or_else(
                        || "another program".to_owned(),
                        |h| format!("{} ({})", h.author, h.kind)
                    )
                ));
            }
        };
        let mut doc = workspace::load(&headless.project).map_err(|e| format!("{e:#}"))?;
        ops::run(&mut doc, headless, request)
    }

    fn headless_mut(&mut self) -> Result<&mut Headless, String> {
        if self.headless.is_none() {
            let opened = Headless::open(&self.root, self.assets.as_deref(), &self.author)
                .map_err(|e| format!("{e:#}"))?;
            self.headless = Some(opened);
        }
        self.headless
            .as_mut()
            .ok_or_else(|| "the project did not open".to_owned())
    }
}

/// Runs `request` in the editor at `port`, which may be opening still (ten seconds).
fn bridge(port: u16, request: &Value, author: &str) -> Result<Reply, String> {
    let start = std::time::Instant::now();
    let answer = loop {
        let called = rpc::call(
            port,
            "opensacred/editor",
            json!({"request": request, "author": author}),
            Duration::from_secs(180),
        );
        match called {
            Err(e)
                if e.to_string().contains("nothing answers")
                    && start.elapsed() < Duration::from_secs(10) =>
            {
                std::thread::sleep(Duration::from_millis(200));
            }
            other => break other.map_err(|e| format!("{e:#}"))?,
        }
    };
    if let Some(path) = answer.get("pending_picture").and_then(Value::as_str) {
        let png = wait_for_picture(Path::new(path))?;
        return Ok(Reply {
            value: answer.get("value").cloned().unwrap_or(Value::Null),
            images: vec![png],
        });
    }
    let images = answer
        .get("images")
        .and_then(Value::as_array)
        .map(|images| {
            images
                .iter()
                .filter_map(Value::as_str)
                .filter_map(|text| rpc::unbase64(text).ok())
                .collect()
        })
        .unwrap_or_default();
    Ok(Reply {
        value: answer.get("value").cloned().unwrap_or(Value::Null),
        images,
    })
}

/// The PNG file that the editor writes at `path` once drawn, read whole and taken away; up to two
/// minutes, while its sectors load.
fn wait_for_picture(path: &Path) -> Result<Vec<u8>, String> {
    const END: &[u8] = b"IEND\xAE\x42\x60\x82";
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(120) {
        if let Ok(bytes) = std::fs::read(path)
            && bytes.ends_with(END)
        {
            let _ = std::fs::remove_file(path);
            return Ok(bytes);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(format!(
        "the editor did not draw the view in two minutes ({})",
        path.display()
    ))
}

/// The answer of the MCP message `message`, none for a notification.
fn answer(session: &mut Session, message: &Value) -> Option<Value> {
    let id = message.get("id").cloned()?;
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => json!({
            "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or(MCP_VERSION),
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": "opensacred-maps", "version": "1.0.0"},
            "instructions": INSTRUCTIONS,
        }),
        "ping" => json!({}),
        "tools/list" => json!({"tools": all_tools()}),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let mut request = params
                .get("arguments")
                .cloned()
                .filter(Value::is_object)
                .unwrap_or_else(|| json!({}));
            request["op"] = json!(name);
            match session.handle(&request) {
                Ok(reply) => {
                    let text = serde_json::to_string_pretty(&reply.value).unwrap_or_default();
                    let mut content = vec![json!({"type": "text", "text": text})];
                    content.extend(reply.images.iter().map(|png| {
                        json!({"type": "image", "data": rpc::base64(png), "mimeType": "image/png"})
                    }));
                    json!({"content": content, "isError": false})
                }
                Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
            }
        }
        _ => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32601, "message": format!("no method {method}")},
            }));
        }
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// Serves MCP on standard input and output until the input ends.
fn serve(session: &mut Session) -> Result<()> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(message) => answer(session, &message),
            Err(e) => Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": {"code": -32700, "message": format!("not JSON: {e}")},
            })),
        };
        if let Some(reply) = reply {
            writeln!(stdout, "{reply}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

/// Writes `reply`'s pictures into `out`, answering their paths.
fn write_pictures(reply: &Reply, out: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for (n, png) in reply.images.iter().enumerate() {
        let path = out.join(format!("{}-{n}.png", history::now()));
        opensacred_mapedit::project::write_atomic(&path, png)?;
        paths.push(path);
    }
    Ok(paths)
}

fn main() -> std::process::ExitCode {
    let cli = Cli::parse();
    let mut session = Session {
        root: std::path::absolute(&cli.project).unwrap_or(cli.project.clone()),
        assets: cli.assets.clone(),
        author: cli.author.clone(),
        headless: None,
    };
    let outcome = match cli.command {
        Command::Tools => serde_json::to_string_pretty(&all_tools())
            .map(|text| println!("{text}"))
            .map_err(anyhow::Error::from),
        Command::Mcp => serve(&mut session),
        Command::Call { request, out } => (|| -> Result<()> {
            let request: Value = serde_json::from_str(&request)
                .map_err(|e| anyhow::anyhow!("the request is not JSON: {e}"))?;
            match session.handle(&request) {
                Ok(reply) => {
                    let out = out.unwrap_or_else(|| session.root.join("cache").join("pictures"));
                    let pictures = write_pictures(&reply, &out)?;
                    let mut value = reply.value;
                    if !pictures.is_empty() {
                        value["pictures"] = json!(pictures);
                    }
                    println!("{}", serde_json::to_string_pretty(&value)?);
                    Ok(())
                }
                Err(e) => Err(anyhow::anyhow!(e)),
            }
        })(),
    };
    match outcome {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}
