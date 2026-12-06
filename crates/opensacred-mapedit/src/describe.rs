//! The tile sets told in words for those that do not look at pictures: each set's average colour
//! over the diamonds its pattern lays, and that colour's name ("dark green", "sand"), so that an
//! agent can choose a set by its look; and where a diamond lies in its sheet (OpenSacred's docs/02 §5.4).

use std::collections::HashSet;

use opensacred_data::texture::Rgba;

use crate::catalog::{Catalog, Kind};

/// A diamond's box in a sheet, in texels (OpenSacred's docs/02 §5.4).
pub const WIDTH: usize = 96;
pub const HEIGHT: usize = 48;

/// Where diamond `k` of a sheet begins: rows of 25 texels, two columns 104 apart, odd rows
/// shifted by 52, a margin of 2 (OpenSacred's docs/02 §5.4).
pub fn diamond_origin(k: u32) -> (usize, usize) {
    let k = usize::try_from(k).unwrap_or(0);
    let (row, column) = (k / 2, k % 2);
    let shift = if row % 2 == 1 { 52 } else { 0 };
    (104 * column + shift + 2, 25 * row)
}

/// Whether the texel `(x, y)` of a diamond's box lies inside the diamond.
pub fn inside(x: usize, y: usize) -> bool {
    #[expect(clippy::cast_precision_loss, reason = "a texel of a diamond's box")]
    let (dx, dy) = (
        (x as f32 + 0.5 - 48.0).abs() / 48.0,
        (y as f32 + 0.5 - 24.0).abs() / 24.0,
    );
    dx + dy <= 1.0
}

/// The average colour of the opaque texels of `sheet`'s diamonds `diamonds`, none if it has none.
pub fn average(sheet: &Rgba, diamonds: impl IntoIterator<Item = u32>) -> Option<[u8; 3]> {
    let mut sum = [0u64; 3];
    let mut count = 0u64;
    for k in diamonds.into_iter().collect::<HashSet<u32>>() {
        let (ox, oy) = diamond_origin(k);
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                if !inside(x, y) || ox + x >= sheet.width || oy + y >= sheet.height {
                    continue;
                }
                let at = ((oy + y) * sheet.width + ox + x) * 4;
                let Some(texel) = sheet.pixels.get(at..at + 4) else {
                    continue;
                };
                if texel[3] < 128 {
                    continue;
                }
                for (total, &value) in sum.iter_mut().zip(texel) {
                    *total += u64::from(value);
                }
                count += 1;
            }
        }
    }
    (count > 0).then(|| sum.map(|total| u8::try_from(total / count).unwrap_or(u8::MAX)))
}

/// The colour's name in plain words: a lightness and a hue, or a grey.
pub fn name([r, g, b]: [u8; 3]) -> String {
    let (r, g, b) = (
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    let (high, low) = (r.max(g).max(b), r.min(g).min(b));
    let lightness = (high + low) / 2.0;
    let spread = high - low;
    let saturation = if spread == 0.0 {
        0.0
    } else {
        spread / (1.0 - (2.0 * lightness - 1.0).abs())
    };
    if saturation < 0.12 || spread < 0.04 {
        return match lightness {
            l if l < 0.12 => "black",
            l if l < 0.35 => "dark grey",
            l if l < 0.65 => "grey",
            l if l < 0.88 => "light grey",
            _ => "white",
        }
        .to_owned();
    }
    let hue = if spread == 0.0 {
        0.0
    } else if high == r {
        60.0 * ((g - b) / spread).rem_euclid(6.0)
    } else if high == g {
        60.0 * ((b - r) / spread + 2.0)
    } else {
        60.0 * ((r - g) / spread + 4.0)
    };
    let base = match hue {
        h if (15.0..50.0).contains(&h) && saturation < 0.6 && lightness > 0.55 => "sand",
        h if (15.0..50.0).contains(&h) && lightness < 0.5 => "brown",
        h if (45.0..75.0).contains(&h) && lightness < 0.4 => "olive",
        h if !(15.0..335.0).contains(&h) => "red",
        h if h < 45.0 => "orange",
        h if h < 70.0 => "yellow",
        h if h < 160.0 => "green",
        h if h < 200.0 => "teal",
        h if h < 255.0 => "blue",
        h if h < 290.0 => "purple",
        _ => "pink",
    };
    let shade = match lightness {
        l if l < 0.3 => "dark ",
        l if l > 0.7 => "light ",
        _ => "",
    };
    format!("{shade}{base}")
}

/// Works out the colour of every set of `catalog` that lacks one, its sheet read by `sheet`, in
/// a few threads; the masks have none.
pub fn colour_all(catalog: &mut Catalog, sheet: impl Fn(u32) -> Option<Rgba> + Sync) {
    let wanted: Vec<usize> = catalog
        .sheets
        .iter()
        .enumerate()
        .filter(|(_, s)| s.colour.is_none() && (s.ground > 0 || s.kind() != Kind::Ground))
        .map(|(i, _)| i)
        .collect();
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(8);
    let chunk = wanted.len().div_ceil(threads).max(1);
    let sheets = &catalog.sheets;
    let colours: Vec<(usize, Option<[u8; 3]>)> = std::thread::scope(|scope| {
        let workers: Vec<_> = wanted
            .chunks(chunk)
            .map(|indices| {
                let sheet = &sheet;
                scope.spawn(move || {
                    indices
                        .iter()
                        .map(|&i| {
                            let set = &sheets[i];
                            let colour = sheet(set.sheet).and_then(|pixels| {
                                average(&pixels, set.pattern.iter().map(|&d| u32::from(d)))
                            });
                            (i, colour)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap_or_default())
            .collect()
    });
    for (i, colour) in colours {
        if let Some(set) = catalog.sheets.get_mut(i) {
            set.colour = colour;
        }
    }
}

/// The colour as `#rrggbb`.
pub fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_get_plain_names() {
        assert_eq!(name([20, 90, 20]), "dark green");
        assert_eq!(name([110, 160, 60]), "green");
        assert_eq!(name([120, 80, 40]), "brown");
        assert_eq!(name([225, 200, 150]), "light sand");
        assert_eq!(name([128, 128, 130]), "grey");
        assert_eq!(name([30, 60, 170]), "blue");
        assert_eq!(hex([255, 0, 16]), "#ff0010");
    }

    #[test]
    fn the_average_takes_the_opaque_texels_of_the_diamonds_alone() {
        let mut sheet = Rgba {
            width: 256,
            height: 256,
            pixels: vec![0; 256 * 256 * 4],
        };
        // Diamond 3 red, opaque; diamond 4 blue, transparent.
        for (k, texel) in [(3, [200, 0, 0, 255]), (4, [0, 0, 200, 0])] {
            let (ox, oy) = diamond_origin(k);
            for y in 0..HEIGHT {
                for x in 0..WIDTH {
                    let at = ((oy + y) * 256 + ox + x) * 4;
                    sheet.pixels[at..at + 4].copy_from_slice(&texel);
                }
            }
        }
        assert_eq!(average(&sheet, [3, 4, 3]), Some([200, 0, 0]));
        assert_eq!(average(&sheet, [4]), None);
    }
}
