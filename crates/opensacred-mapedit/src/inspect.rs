//! What a sector's cell or static object is, told in words for the editor's inspector and status
//! line (OpenSacred's docs/02 §5.2, the cells' bytes, and §5.3, the statics), and which object the pointer is
//! over.

use opensacred_data::world::{Cell, DIAMONDS, Sprites, StaticObject};

/// The natures of the cells, by the ground byte's high nibble (OpenSacred's docs/02 §5.2, "Natures"), in
/// plain words.
pub const NATURES: [&str; 16] = [
    "none",
    "desert",
    "arctic",
    "forest",
    "grass",
    "swamp",
    "lava",
    "bridge",
    "dungeon",
    "water A",
    "water B",
    "stone road",
    "gravel road",
    "indoor stone",
    "indoor wood",
    "gravel",
];

/// The natures' colours on the editor's tints and the diagram maps, sRGB.
pub const NATURE_COLOURS: [[u8; 3]; 16] = [
    [128, 128, 128],
    [237, 204, 115],
    [217, 242, 255],
    [26, 128, 38],
    [115, 217, 64],
    [89, 102, 51],
    [255, 89, 13],
    [153, 102, 51],
    [102, 77, 128],
    [38, 115, 242],
    [26, 191, 217],
    [166, 166, 179],
    [191, 179, 140],
    [204, 140, 140],
    [179, 128, 64],
    [217, 204, 179],
];

/// The natures' characters on the diagram maps as text.
pub const NATURE_LETTERS: [char; 16] = [
    '?', 'd', 'a', 'f', 'g', 's', 'l', 'b', 'u', 'w', 'W', 'r', 'v', 'i', 'o', 'p',
];

/// A cell's flags (OpenSacred's docs/02 §5.2, `+0x1E`).
const BUILDING: u8 = 0x1;
const SETTLEMENT: u8 = 0x2;
const DOOR: u8 = 0x4;
const BLOCKED: u8 = 0x8;

/// The statics' flags of those the game does not draw with the world's art, of a miniature, cut
/// from its type's atlas, and of an animated one (`opensacred_data::world::Sector::reach`).
const NOT_DRAWN: u32 = 0x290;
const MINIATURE: u32 = 0x20;
const ANIMATED: u32 = 0x40;
/// The side of a miniatures' atlas in pixels, which an animated one's columns and rows divide.
const MINIATURE_ATLAS: f64 = 256.0;

/// The nature of a cell, its ground byte's high nibble.
pub fn nature(cell: &Cell) -> u8 {
    cell.ground >> 4
}

/// Whether a creature may walk on the cell, by the client's test (`0x636C10`,
/// OpenSacred's docs/re/movement.md), as the game's `terrain` takes it: not where the ground byte's low
/// nibble is 1 or 2 or the flags have bit 3, but on a door, whose trigger opens it.
pub fn walkable(cell: &Cell) -> bool {
    cell.flags & DOOR != 0 || !(matches!(cell.ground & 0xF, 1 | 2) || cell.flags & BLOCKED != 0)
}

/// What the ground byte's low nibble makes of the cell (OpenSacred's docs/02 §5.2, `+0x1F`), where it makes
/// anything.
pub fn special(cell: &Cell) -> Option<&'static str> {
    match cell.ground & 0xF {
        0 => None,
        1 => Some("solid: a building's mass or a wall"),
        2 => Some("blocked, arrows fly over: water, a fence"),
        3 => Some("teleport"),
        5..=8 => Some("stairs: a change of floor"),
        9 => Some("entrance of a building"),
        10 => Some("exit to the ground"),
        _ => Some("unknown"),
    }
}

/// A cell told line by line.
pub fn describe_cell(cell: &Cell) -> Vec<String> {
    let nature = nature(cell);
    let mut lines = vec![format!(
        "ground: {} ({nature}), code {}",
        NATURES[usize::from(nature)],
        cell.ground & 0xF
    )];
    lines.push(
        if walkable(cell) {
            "walkable"
        } else {
            "blocked"
        }
        .to_owned(),
    );
    if let Some(special) = special(cell) {
        lines.push(special.to_owned());
    }
    let flags: Vec<&str> = [
        (BUILDING, "building"),
        (SETTLEMENT, "settlement"),
        (DOOR, "door"),
        (BLOCKED, "blocked"),
    ]
    .into_iter()
    .filter(|&(bit, _)| cell.flags & bit != 0)
    .map(|(_, name)| name)
    .collect();
    if !flags.is_empty() {
        lines.push(format!("flags: {}", flags.join(", ")));
    }
    let [left, top, right, bottom] = cell.heights;
    lines.push(format!(
        "heights in pixels: left {left}, top {top}, right {right}, bottom {bottom}"
    ));
    let [left, top, right, bottom] = cell.heights2;
    lines.push(format!(
        "standing heights: left {left}, top {top}, right {right}, bottom {bottom}"
    ));
    let [left, top, right, bottom] = cell.light;
    lines.push(format!(
        "light: left {left}, top {top}, right {right}, bottom {bottom}"
    ));
    lines.push(format!(
        "tile: sheet {}, diamond {}, {} overlays",
        cell.tile / DIAMONDS,
        cell.tile % DIAMONDS,
        cell.overlays.len()
    ));
    if cell.flags & BUILDING != 0 {
        let [x, y] = cell.offsets;
        lines.push(format!("building's anchor: {x:+}, {y:+} cells"));
    }
    lines
}

/// The screen's rectangle, left, top, right and bottom at zoom 1, of what `object` draws: its
/// sprite's, or a miniature's square about its position; none for one not drawn.
pub fn object_rect(object: &StaticObject, sprites: &Sprites) -> Option<[f64; 4]> {
    if object.flags & NOT_DRAWN != 0 {
        return None;
    }
    let (x, y) = (f64::from(object.x), f64::from(object.y));
    if object.flags & MINIATURE != 0 {
        let [columns, rows, size, _, _] = object.miniature?.params.map(f64::from);
        let side = if object.flags & ANIMATED == 0 {
            size
        } else if columns > 0.0 && rows > 0.0 {
            (MINIATURE_ATLAS / columns).max(MINIATURE_ATLAS / rows)
        } else {
            return None;
        };
        let half = side / 2.0;
        return (half > 0.0).then_some([x - half, y - half, x + half, y + half]);
    }
    let sprite = sprites
        .sprites
        .get(usize::try_from(object.sprite).ok()?)?
        .as_ref()?;
    let [x0, y0, x1, y1] = sprite.rect.map(f64::from);
    (x1 > x0 && y1 > y0).then_some([x + x0, y + y0, x + x1, y + y1])
}

/// The object under the screen's point `at` among `statics` and their children: the one of the
/// smallest rectangle that holds it, its path of indices (a static's, then its children's) and its
/// rectangle's area.
pub fn pick_object(
    statics: &[StaticObject],
    sprites: &Sprites,
    at: (f64, f64),
) -> Option<(Vec<usize>, f64)> {
    let mut best: Option<(Vec<usize>, f64)> = None;
    let mut stack: Vec<(Vec<usize>, &StaticObject)> = statics
        .iter()
        .enumerate()
        .map(|(index, object)| (vec![index], object))
        .collect();
    while let Some((path, object)) = stack.pop() {
        for (index, child) in object.children.iter().enumerate() {
            let mut deeper = path.clone();
            deeper.push(index);
            stack.push((deeper, child));
        }
        let Some([left, top, right, bottom]) = object_rect(object, sprites) else {
            continue;
        };
        if at.0 < left || at.0 > right || at.1 < top || at.1 > bottom {
            continue;
        }
        let area = (right - left) * (bottom - top);
        if best.as_ref().is_none_or(|(_, least)| area < *least) {
            best = Some((path, area));
        }
    }
    best
}

/// The object at `path` among `statics` ([`pick_object`]).
pub fn object_at<'a>(statics: &'a [StaticObject], path: &[usize]) -> Option<&'a StaticObject> {
    let (first, rest) = path.split_first()?;
    let mut object = statics.get(*first)?;
    for &index in rest {
        object = object.children.get(index)?;
    }
    Some(object)
}

/// A static object told line by line, its type's `name` where the items' table has one.
pub fn describe_object(object: &StaticObject, name: Option<&str>) -> Vec<String> {
    let mut lines = vec![match name {
        Some(name) if !name.is_empty() => format!("object: {name} (type {})", object.kind),
        _ => format!("object: type {}", object.kind),
    }];
    lines.push(format!(
        "at {}, {} on the screen; sprite {}",
        object.x, object.y, object.sprite
    ));
    lines.push(format!(
        "flags {:#x}, type's flags {:#x}",
        object.flags, object.type_flags
    ));
    if object.mask != 0 {
        lines.push(format!(
            "part of a building, shown in state {}",
            object.mask
        ));
    }
    if !object.children.is_empty() {
        lines.push(format!("{} attached objects", object.children.len()));
    }
    lines
}

#[cfg(test)]
mod tests {
    use opensacred_data::world::{Miniature, Sprite};

    use super::*;

    fn cell(ground: u8, flags: u8) -> Cell {
        Cell {
            tile: 18 * 7 + 3,
            overlays: Vec::new(),
            heights: [0, 5, 10, -5],
            light: [255; 4],
            heights2: [0, 1, 2, -1],
            offsets: [2, -1],
            flags,
            ground,
        }
    }

    fn object(x: i32, y: i32, sprite: u32) -> StaticObject {
        StaticObject {
            cell: 0,
            kind: 7,
            flags: 0,
            x,
            y,
            record: 0,
            type_flags: 0,
            mask: 0,
            sprite,
            miniature: None,
            shadow: None,
            floor: None,
            children: Vec::new(),
        }
    }

    fn sprites() -> Sprites {
        let sprite = |side: u16| {
            Some(Sprite {
                width: side,
                height: side,
                rect: [0, 0, side, side],
            })
        };
        Sprites {
            sprites: vec![None, sprite(100), sprite(10)],
        }
    }

    #[test]
    fn a_cell_is_walkable_unless_its_code_or_flag_blocks_it() {
        assert!(walkable(&cell(0x40, 0)));
        assert!(!walkable(&cell(0x41, 0)));
        assert!(!walkable(&cell(0x92, 0)));
        assert!(!walkable(&cell(0x40, BLOCKED)));
        // A door opens whatever its cell holds.
        assert!(walkable(&cell(0x41, DOOR | BUILDING)));
    }

    #[test]
    fn a_cell_tells_its_ground_flags_and_tile() {
        let lines = describe_cell(&cell(0x49, BUILDING | DOOR));
        assert_eq!(lines[0], "ground: grass (4), code 9");
        assert!(
            lines.contains(&"entrance of a building".to_owned()),
            "{lines:?}"
        );
        assert!(
            lines.contains(&"flags: building, door".to_owned()),
            "{lines:?}"
        );
        assert!(lines.contains(&"tile: sheet 7, diamond 3, 0 overlays".to_owned()));
        assert!(lines.contains(&"building's anchor: +2, -1 cells".to_owned()));
        assert_eq!(special(&cell(0x40, 0)), None);
    }

    #[test]
    fn the_smallest_object_under_the_point_is_picked_children_too() {
        let mut big = object(0, 0, 1);
        big.children.push(object(40, 40, 2));
        let statics = vec![big, object(500, 500, 2)];
        let sprites = sprites();
        assert_eq!(
            pick_object(&statics, &sprites, (45.0, 45.0)).map(|(path, _)| path),
            Some(vec![0, 0])
        );
        assert_eq!(
            pick_object(&statics, &sprites, (5.0, 5.0)).map(|(path, _)| path),
            Some(vec![0])
        );
        assert!(pick_object(&statics, &sprites, (300.0, 300.0)).is_none());
        assert_eq!(object_at(&statics, &[0, 0]).map(|o| o.x), Some(40));
    }

    #[test]
    fn a_hidden_object_is_never_picked_and_a_miniature_by_its_square() {
        let sprites = sprites();
        let mut hidden = object(0, 0, 1);
        hidden.flags = 0x80;
        assert_eq!(object_rect(&hidden, &sprites), None);
        let mut tiny = object(100, 100, 0);
        tiny.flags = MINIATURE;
        tiny.miniature = Some(Miniature {
            atlas: 0,
            params: [0, 0, 32, 0, 0],
        });
        assert_eq!(
            object_rect(&tiny, &sprites),
            Some([84.0, 84.0, 116.0, 116.0])
        );
    }
}
