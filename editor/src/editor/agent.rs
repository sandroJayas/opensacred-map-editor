//! The map's operations in the editor (`opensacred_mapedit::ops`): those of the editor's own bars
//! and keys, made as `you`, and those that an agent's tools send through the remote control's
//! `opensacred/editor`, made in the agent's name and told on the status line, so that a person
//! sees an agent's changes as they come. The editor is their place (`ops::Env`): the sectors
//! shown change at once, the changes are kept as the project's unsaved files, and a true view is
//! drawn by a camera of its own into an image, which works with the window hidden or covered.

use std::path::PathBuf;
use std::sync::Arc;

use bevy::asset::RenderAssetUsages;
use bevy::camera::RenderTarget;
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use clap::ValueEnum;
use opensacred_data::texture::Rgba;
use opensacred_data::world::{Sector, World as Index};
use opensacred_mapedit::catalog::Catalog;
use opensacred_mapedit::coords;
use opensacred_mapedit::doc::{At, Doc, YOU};
use opensacred_mapedit::objects::{ObjectCatalog, Picture};
use opensacred_mapedit::ops::{self, Env, Reply, ViewRequest};
use opensacred_mapedit::project::Project;
use opensacred_mapedit::{history, rpc, workspace};
use serde_json::{Value, json};

use super::Editor;
use super::camera::{Look, ZOOM};
use super::edits::Edits;
use super::overlays::{Overlays, Tint};
use super::playtest::Told;
use super::tiles::Tiles;
use super::ui::Names;
use super::view::View;
use crate::game::{AppState, Data};
use crate::{iso, terrain};

/// The editor as the operations' place, for an author.
struct EditorEnv<'w> {
    world: &'w mut World,
    author: String,
}

impl Env for EditorEnv<'_> {
    fn world(&self) -> &Index {
        &self.world.resource::<Data>().0.world
    }

    fn base(&self, at: At) -> Option<Arc<Sector>> {
        super::view::read(&self.world.resource::<Data>().0, at)
            .ok()
            .flatten()
            .map(Arc::new)
    }

    fn catalog(&mut self) -> Result<Arc<Catalog>, String> {
        let tiles = self.world.resource::<Tiles>();
        tiles.catalog.clone().ok_or_else(|| match &tiles.failed {
            Some(e) => format!("the tile sets did not read: {e}"),
            None => "the editor is still reading the tile sets: try again in a few seconds".into(),
        })
    }

    fn name(&self, kind: u32) -> Option<String> {
        self.world.resource::<Names>().of(kind).map(str::to_owned)
    }

    fn objects(&mut self) -> Result<Arc<ObjectCatalog>, String> {
        super::objects::catalog(self.world)
    }

    fn life_catalog(&mut self) -> Result<Arc<opensacred_mapedit::life::Catalog>, String> {
        super::life::catalog(self.world)
    }

    fn music_name(&self, id: u32) -> Option<String> {
        super::areas::music_of(self.world.get_resource::<crate::sound::Index>(), id)
    }

    fn picture(&self, picture: Picture) -> Option<Rgba> {
        let shared = &self.world.resource::<Data>().0;
        let path = super::objects::picture_file(shared, picture)?;
        terrain::read_texture(&path).ok()
    }

    fn author(&self) -> &str {
        &self.author
    }

    fn project(&self) -> &Project {
        &self.world.resource::<Editor>().project
    }

    fn changed(&mut self, doc: &Doc, sectors: &[At]) -> Result<(), String> {
        let shared = Arc::clone(&self.world.resource::<Data>().0);
        let project = self.world.resource::<Editor>().project.clone();
        workspace::store(&project, doc, &shared.world, sectors)
            .map_err(|e| format!("keeping the changes: {e:#}"))?;
        let mut view = self.world.resource_mut::<View>();
        for &at in sectors {
            match (doc.entry(at, &shared.world), doc.sector(at)) {
                // An area taken away.
                (None, _) => view.remove(at),
                (Some(_), Some(sector)) => {
                    // An area made shows where the editor looks; one shown changes.
                    view.add(at);
                    view.replace(at, Arc::clone(sector));
                }
                // Saved again as it was: read from the files once more.
                (Some(_), None) => view.forget(at),
            }
        }
        Ok(())
    }

    fn reread(&mut self, sectors: &[At]) {
        let mut view = self.world.resource_mut::<View>();
        for &at in sectors {
            view.forget(at);
        }
        view.moved();
    }

    fn view(&mut self, _: &ViewRequest) -> Result<Vec<u8>, String> {
        Err("the editor draws a view between frames: send view through opensacred/editor".into())
    }

    fn playtest(&mut self, _: At, _: bool) -> Result<Value, String> {
        Err(
            "the editor's tools start games themselves: use playtest of opensacred-mapedit, or \
             Playtest here"
                .into(),
        )
    }

    fn game(&mut self, _: &str) -> Result<Vec<String>, String> {
        Err("ask the game through opensacred-mapedit's game_cell".into())
    }
}

/// Runs the operation `request` on the editor's edits in `author`'s name, telling an agent's on
/// the status line.
pub fn run(world: &mut World, request: &Value, author: &str) -> Result<Reply, String> {
    let reply = world.resource_scope(|world, mut edits: Mut<Edits>| {
        let mut env = EditorEnv {
            world,
            author: author.to_owned(),
        };
        ops::run(&mut edits.doc, &mut env, request)
    });
    if author != YOU {
        let op = request.get("op").and_then(Value::as_str).unwrap_or("?");
        let told = match &reply {
            Ok(reply) => match reply.value.get("cells").and_then(Value::as_u64) {
                _ if reply.value.get("dry_run").is_some() => format!("{author}: tried {op}"),
                _ if reply.value.get("told").and_then(Value::as_str).is_some() => {
                    format!("{author}: {}", reply.value["told"].as_str().unwrap_or(op))
                }
                Some(cells) if op == "paint" => format!("{author}: painted {cells} cells"),
                Some(cells) if reply.value.get("cells_covered").is_some() => {
                    format!("{author}: {op} changed {cells} cells")
                }
                _ => format!("{author}: {op}"),
            },
            Err(e) => format!("{author}: {op} refused: {e}"),
        };
        info!("editor: {told}");
        world.resource_mut::<Told>().0 = told;
    }
    reply
}

/// What a view asked for waits on: the view to settle, then its camera's frames.
struct Capture {
    path: PathBuf,
    size: UVec2,
    /// The tint to draw with, none for the world as the game draws it, and the overlays to put
    /// back after.
    tint: Tint,
    before: Overlays,
    settled: u32,
    camera: Option<(Entity, Handle<Image>, u32)>,
    shot: bool,
}

/// The views asked for, one at a time, and how many were.
#[derive(Resource, Default)]
struct Captures {
    waiting: Vec<Capture>,
    taken: u64,
}

/// Frames that the view stays settled, and that its camera draws, before the picture is taken.
const SETTLED: u32 = 5;
const DRAWN: u32 = 8;
/// The most frames a view waits for its picture.
const PATIENCE: u32 = 900;

/// Starts a true view: the editor looks there, and once its sectors are drawn a camera of its own
/// draws it into an image saved as a PNG file, whose path it answers.
fn start_view(world: &mut World, request: &Value) -> Result<Value, String> {
    let view: ViewRequest = serde_json::from_value(request.clone())
        .map_err(|e| format!("a request this program does not take: {e}"))?;
    let tint = view
        .tint
        .as_deref()
        .map(|name| Tint::from_str(name, true))
        .transpose()?
        .unwrap_or(Tint::None);
    let [x, y] = view.at;
    #[expect(clippy::cast_precision_loss, reason = "a cell of the world")]
    let (sx, sy) = coords::to_screen((x as f64 + 0.5, y as f64 + 0.5));
    let zoom = view.zoom.unwrap_or(1.0).clamp(*ZOOM.start(), *ZOOM.end());
    {
        let mut look = world.resource_mut::<Look>();
        look.at = bevy::math::DVec2::new(sx, sy);
        look.zoom = zoom;
    }
    world.resource_mut::<View>().moved();
    let size = UVec2::new(
        view.width.unwrap_or(1280).clamp(64, 2048),
        view.height.unwrap_or(800).clamp(64, 2048),
    );
    let number = {
        let mut captures = world.resource_mut::<Captures>();
        captures.taken += 1;
        captures.taken
    };
    let path = world
        .resource::<Editor>()
        .project
        .cache()
        .join("views")
        .join(format!(
            "{}-{}-{number}.png",
            history::now(),
            std::process::id()
        ));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let before = *world.resource::<Overlays>();
    world.resource_mut::<Captures>().waiting.push(Capture {
        path: path.clone(),
        size,
        tint,
        before,
        settled: 0,
        camera: None,
        shot: false,
    });
    Ok(
        json!({"view": {"at": view.at, "zoom": zoom, "width": size.x, "height": size.y}, "path": path}),
    )
}

/// Takes the views asked for, one at a time.
fn capture(
    mut commands: Commands,
    mut captures: ResMut<Captures>,
    (view, look): (Res<View>, Res<Look>),
    mut overlays: ResMut<Overlays>,
    mut images: ResMut<Assets<Image>>,
) {
    let Some(capture) = captures.waiting.first_mut() else {
        return;
    };
    let done = match &mut capture.camera {
        None => {
            overlays.set_if_neq(Overlays {
                tint: capture.tint,
                grid: false,
                ..*overlays
            });
            if !view.is_ready() {
                capture.settled = 0;
                return;
            }
            capture.settled += 1;
            if capture.settled >= SETTLED {
                let mut image = Image::new_target_texture(
                    capture.size.x,
                    capture.size.y,
                    TextureFormat::Rgba8UnormSrgb,
                    None,
                );
                image.asset_usage = RenderAssetUsages::RENDER_WORLD;
                let handle = images.add(image);
                let camera = commands
                    .spawn((
                        iso::camera(look.target(), look.zoom),
                        RenderTarget::Image(handle.clone().into()),
                        iso::Apart,
                    ))
                    .id();
                capture.camera = Some((camera, handle, 0));
            }
            false
        }
        Some((camera, handle, frames)) => {
            *frames += 1;
            if *frames == DRAWN && !capture.shot {
                commands
                    .spawn(Screenshot::image(handle.clone()))
                    .observe(save_to_disk(capture.path.clone()));
                capture.shot = true;
            }
            let finished = capture.shot && capture.path.is_file();
            if finished || *frames > PATIENCE {
                commands.entity(*camera).try_despawn();
                true
            } else {
                false
            }
        }
    };
    if done {
        let before = capture.before;
        overlays.set_if_neq(before);
        captures.waiting.remove(0);
    }
}

/// `opensacred/editor {"request": {...}, "author": ...}`: runs an agent's operation; a view
/// answers the path of the picture that is being drawn, which the tools wait for.
pub fn call(world: &mut World, params: &Value) -> Result<Value, String> {
    if !super::open(world) {
        return Err("the map editor is not open (--editor)".into());
    }
    let request = params
        .get("request")
        .cloned()
        .ok_or("give the operation as request: {\"op\": ...}")?;
    let author = params
        .get("author")
        .and_then(Value::as_str)
        .filter(|a| !a.is_empty() && *a != YOU)
        .unwrap_or("agent")
        .to_owned();
    if request.get("op").and_then(Value::as_str) == Some("view") {
        let mut asked = request.clone();
        if let Some(fields) = asked.as_object_mut() {
            fields.remove("op");
        }
        let started = start_view(world, &asked)?;
        world.resource_mut::<Told>().0 = format!("{author}: looking");
        let path = started.get("path").cloned().unwrap_or(Value::Null);
        return Ok(json!({"value": started, "pending_picture": path}));
    }
    let reply = run(world, &request, &author)?;
    Ok(json!({
        "value": reply.value,
        "images": reply.images.iter().map(|png| rpc::base64(png)).collect::<Vec<_>>(),
    }))
}

pub struct AgentPlugin;

impl Plugin for AgentPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Captures>()
            .add_systems(Update, capture.run_if(in_state(AppState::Editor)));
    }
}
