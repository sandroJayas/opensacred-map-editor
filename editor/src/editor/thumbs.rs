//! Small pictures for the editor's palette, made off the main thread from the tile sheets: a tile
//! set as a block of 4 × 4 cells laid by its pattern, as a quarter of the screen shows it; a
//! single tile's diamond at half; a mask's diamond as grey, its alpha; and from the objects'
//! sprites and miniatures' atlases, a type of object's picture fitted to a square. Each is a
//! blank image at first, filled once it is made, so that the palette shows it as soon as it can.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use opensacred_data::texture::Rgba;
use opensacred_data::world::DIAMONDS;
use opensacred_mapedit::catalog::Art;
use opensacred_mapedit::coords::GlobalCell;
use opensacred_mapedit::objects::{self, Picture};

use crate::game::{AppState, Data};
use crate::sectors::Shared;
use crate::terrain;

/// A diamond's box in a sheet, in texels (OpenSacred's docs/02 §5.4).
const WIDTH: usize = 96;
const HEIGHT: usize = 48;
/// The sheets kept decoded for the pictures.
const KEPT_SHEETS: usize = 96;
/// The grey behind a decal's own alpha.
const BEHIND: [f32; 3] = [70.0, 70.0, 74.0];

/// A picture of the palette.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Thumb {
    /// A block of 4 × 4 cells laid by an art, 96 × 48.
    Block(Art),
    /// A tile's diamond, 48 × 24.
    Diamond(u32),
    /// A mask's diamond as grey, 48 × 24.
    Mask(u32),
    /// A type of object's picture, the texels `[x, y, width, height]` of its image, fitted to
    /// 64 × 64.
    Object(Picture, [usize; 4]),
}

/// An object's picture's side.
const OBJECT: u32 = 64;

impl Thumb {
    /// Its size in pixels.
    pub fn size(self) -> UVec2 {
        match self {
            Self::Block(_) => UVec2::new(96, 48),
            Self::Diamond(_) | Self::Mask(_) => UVec2::new(48, 24),
            Self::Object(..) => UVec2::splat(OBJECT),
        }
    }

    /// The sheets it is made of, none for an object's.
    fn sheet(self) -> Option<u32> {
        match self {
            Self::Block(art) => Some(art.sheet),
            Self::Diamond(tile) | Self::Mask(tile) => Some(tile / DIAMONDS),
            Self::Object(..) => None,
        }
    }
}

/// A picture being made, and the image it fills.
type Making = (Handle<Image>, Task<Result<Vec<u8>>>);

/// The pictures made and being made.
#[derive(Resource, Default)]
pub struct Thumbs {
    made: HashMap<Thumb, Handle<Image>>,
    tasks: Vec<Making>,
    decoded: Arc<terrain::Decoded>,
}

impl Thumbs {
    /// The picture of `thumb`, made off the main thread the first time it is asked for.
    pub fn get(
        &mut self,
        thumb: Thumb,
        images: &mut Assets<Image>,
        shared: &Arc<Shared>,
    ) -> Handle<Image> {
        if let Some(handle) = self.made.get(&thumb) {
            return handle.clone();
        }
        let size = thumb.size();
        let blank = vec![0; usize::try_from(size.x * size.y * 4).unwrap_or(0)];
        let handle = images.add(image(size, blank));
        let shared = Arc::clone(shared);
        let decoded = Arc::clone(&self.decoded);
        let task = AsyncComputeTaskPool::get().spawn(async move {
            let Some(sheet) = thumb.sheet() else {
                let Thumb::Object(picture, region) = thumb else {
                    return Err(anyhow!("no picture"));
                };
                let path = super::objects::picture_file(&shared, picture)
                    .ok_or_else(|| anyhow!("no image for {picture:?}"))?;
                let image = terrain::read_texture(&path)?;
                let side = usize::try_from(OBJECT)?;
                return Ok(objects::thumbnail(&image, region, side));
            };
            let texels = decoded.get(sheet, || {
                let name = shared
                    .world
                    .sheets
                    .get(usize::try_from(sheet)?)
                    .ok_or_else(|| anyhow!("no tile sheet {sheet}"))?;
                terrain::read_texture(&shared.assets.join("world").join(name))
            })?;
            Ok(draw(thumb, &texels))
        });
        self.tasks.push((handle.clone(), task));
        self.made.insert(thumb, handle.clone());
        handle
    }
}

fn image(size: UVec2, pixels: Vec<u8>) -> Image {
    Image::new(
        Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    )
}

/// Where diamond `k` of a sheet begins: rows of 25 texels, two columns 104 apart, odd rows
/// shifted by 52, a margin of 2 (OpenSacred's docs/02 §5.4).
fn origin(k: u32) -> (usize, usize) {
    let k = usize::try_from(k).unwrap_or(0);
    let (row, column) = (k / 2, k % 2);
    let shift = if row % 2 == 1 { 52 } else { 0 };
    (104 * column + shift + 2, 25 * row)
}

/// The texel of diamond `k` at the point `(fx, fy)` of its cell, from its top corner along the
/// cell's column and row, each 0 to 1.
fn texel(sheet: &Rgba, k: u32, fx: f32, fy: f32) -> [f32; 4] {
    let (ox, oy) = origin(k);
    let half = WIDTH as f32 / 2.0;
    let px = half + half * (fx - fy);
    let py = HEIGHT as f32 / 2.0 * (fx + fy);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a texel of a diamond's box, clamped to it"
    )]
    let (x, y) = (
        ox + (px.clamp(0.0, WIDTH as f32 - 1.0) as usize),
        oy + (py.clamp(0.0, HEIGHT as f32 - 1.0) as usize),
    );
    let at = (y.min(sheet.height.saturating_sub(1)) * sheet.width
        + x.min(sheet.width.saturating_sub(1)))
        * 4;
    sheet
        .pixels
        .get(at..at + 4)
        .map_or([0.0; 4], |p| [p[0], p[1], p[2], p[3]].map(f32::from))
}

/// The picture's pixels.
fn draw(thumb: Thumb, sheet: &Rgba) -> Vec<u8> {
    let size = thumb.size();
    let (width, height) = (size.x as usize, size.y as usize);
    // Pixels of the original's screen per picture's pixel, and samples a side.
    let (scale, cells) = match thumb {
        Thumb::Block(_) => (4.0_f32, 4.0_f32),
        Thumb::Diamond(_) | Thumb::Mask(_) | Thumb::Object(..) => (2.0, 1.0),
    };
    let samples = 2;
    let mut pixels = vec![0u8; width * height * 4];
    for v in 0..height {
        for u in 0..width {
            let mut sum = [0.0f32; 4];
            for sy in 0..samples {
                for sx in 0..samples {
                    let x = (u as f32 + (sx as f32 + 0.5) / samples as f32) * scale;
                    let y = (v as f32 + (sy as f32 + 0.5) / samples as f32) * scale;
                    // The block's top corner at the picture's top middle.
                    let a = (x - cells * WIDTH as f32 / 2.0) / (WIDTH as f32 / 2.0);
                    let b = y / (HEIGHT as f32 / 2.0);
                    let (cx, cy) = ((a + b) / 2.0, (b - a) / 2.0);
                    if !(0.0..cells).contains(&cx) || !(0.0..cells).contains(&cy) {
                        continue;
                    }
                    let (column, row) = (cx.floor(), cy.floor());
                    let colour = match thumb {
                        Thumb::Block(art) => {
                            #[expect(
                                clippy::cast_possible_truncation,
                                reason = "a cell of a block of 4"
                            )]
                            let cell = GlobalCell::new(column as i64, row as i64);
                            let tile = art.tile_at(cell);
                            let [r, g, b, a] = texel(sheet, tile % DIAMONDS, cx - column, cy - row);
                            // A decal's own alpha over grey.
                            let t = a / 255.0;
                            [
                                r * t + BEHIND[0] * (1.0 - t),
                                g * t + BEHIND[1] * (1.0 - t),
                                b * t + BEHIND[2] * (1.0 - t),
                                255.0,
                            ]
                        }
                        Thumb::Diamond(tile) => {
                            let [r, g, b, a] = texel(sheet, tile % DIAMONDS, cx, cy);
                            let t = a / 255.0;
                            [
                                r * t + BEHIND[0] * (1.0 - t),
                                g * t + BEHIND[1] * (1.0 - t),
                                b * t + BEHIND[2] * (1.0 - t),
                                255.0,
                            ]
                        }
                        Thumb::Mask(tile) => {
                            let alpha = texel(sheet, tile % DIAMONDS, cx, cy)[3];
                            let grey = 30.0 + alpha * (225.0 / 255.0);
                            [grey, grey, grey, 255.0]
                        }
                        Thumb::Object(..) => [0.0; 4],
                    };
                    for (total, value) in sum.iter_mut().zip(colour) {
                        *total += value;
                    }
                }
            }
            let at = (v * width + u) * 4;
            let count = (samples * samples) as f32;
            for (k, total) in sum.into_iter().enumerate() {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "a colour's channel, 0 to 255"
                )]
                let value = (total / count).round().clamp(0.0, 255.0) as u8;
                pixels[at + k] = value;
            }
        }
    }
    pixels
}

/// Fills the pictures made.
fn finish(mut thumbs: ResMut<Thumbs>, mut images: ResMut<Assets<Image>>) {
    thumbs
        .tasks
        .retain_mut(|(handle, task)| match block_on(poll_once(task)) {
            None => true,
            Some(Ok(pixels)) => {
                if let Some(mut image) = images.get_mut(&*handle) {
                    image.data = Some(pixels);
                }
                false
            }
            Some(Err(e)) => {
                warn!("editor: a palette's picture: {e:#}");
                false
            }
        });
    if thumbs.tasks.is_empty() && thumbs.decoded.count() > KEPT_SHEETS {
        thumbs.decoded = Arc::new(terrain::Decoded::default());
    }
}

/// The shared data, for the palette's pictures.
pub fn shared(data: &Data) -> Arc<Shared> {
    Arc::clone(&data.0)
}

pub struct ThumbsPlugin;

impl Plugin for ThumbsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Thumbs>()
            .add_systems(Update, finish.run_if(in_state(AppState::Editor)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blocks_picture_is_a_diamond_of_its_tiles() {
        // A sheet whose diamond k is grey k · 10, opaque.
        let mut sheet = Rgba {
            width: 256,
            height: 256,
            pixels: vec![0; 256 * 256 * 4],
        };
        for k in 0..18u32 {
            let (ox, oy) = origin(k);
            for y in oy..(oy + HEIGHT).min(256) {
                for x in ox..(ox + WIDTH).min(256) {
                    let at = (y * 256 + x) * 4;
                    let grey = u8::try_from(k * 10).unwrap();
                    sheet.pixels[at..at + 4].copy_from_slice(&[grey, grey, grey, 255]);
                }
            }
        }
        let mut pattern = [0u8; 16];
        for (i, d) in pattern.iter_mut().enumerate() {
            *d = u8::try_from(i).unwrap();
        }
        let pixels = draw(Thumb::Block(Art { sheet: 0, pattern }), &sheet);
        let at = |u: usize, v: usize| pixels[(v * 96 + u) * 4];
        let alpha = |u: usize, v: usize| pixels[(v * 96 + u) * 4 + 3];
        // The corners lie outside the block's diamond, its middle inside.
        assert_eq!(alpha(0, 0), 0);
        assert_eq!(alpha(95, 47), 0);
        assert_eq!(alpha(48, 24), 255);
        // The top cell is the block's cell 0, the bottom one its cell 15.
        assert_eq!(at(48, 2), 0);
        assert_eq!(at(48, 45), 150);
        let mask = draw(Thumb::Mask(5), &sheet);
        assert_eq!(mask.len(), 48 * 24 * 4);
        assert!(mask[(12 * 48 + 24) * 4] > 200);
    }
}
