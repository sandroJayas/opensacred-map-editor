//! The static objects that the editor places, moves, copies and takes away — trees, bushes,
//! rocks, fences, the ground's small details — and their catalog, mined from the world's sectors:
//! each type's look as the world places it (its flags, its sprite or its miniature's square, its
//! shadow), where its picture lies from its cell, the cells it blocks about its foot and how, its
//! group, its name and English words for it (OpenSacred's docs/02 §5.5, §6.1).
//!
//! The world places every object of a sprite's type at one offset from its cell's top corner (all
//! of its 1,038,011 objects, a scan of the converted world of 2026-11-30), and a miniature about
//! its cell's middle, and the original draws them there whatever the ground's height under them
//! (`opensacred-game`'s `statics`). So an object placed here is lifted by its ground's height at
//! its cell's middle, and an object follows the ground as the land under it rises or sinks
//! ([`put_land`]). The cells under the trees, the rocks and the fences are blocked, solid or open
//! to arrows: 11,230 of the 13,306 types block the cell they stand on in most of their uses. An
//! object placed blocks the cells its type mostly blocks about it where no other object stands,
//! its footprint, and one taken away from the open frees those that no other object's footprint
//! holds; within a forest, whose floor its makers blocked whole, the cells stay blocked.
//!
//! The world draws a tree's trunk base, its roots and the soil about it as decals on the ground's
//! cells, the same tiles in the same cells about every tree of a type (a fir's nine of one sheet,
//! a scan of 2026-12-06), and its sprite ends above them: a type's ground stamp, the decals that
//! most of its uses have about their feet, is laid, moved and taken off with its object, a decal
//! kept while another object's stamp holds it.
//!
//! A sector's objects stay in the order of their cells, as the world's are; an object is named by
//! its cell and its place among the cell's objects, its slot. A building's object (flag `0x10`), a
//! teleport (`0x80`), an upper storey's floor (`0x200`) and an object with others attached are
//! the buildings' own, which these tools leave alone, and nothing is placed in a building's cells.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use opensacred_data::texture::Rgba;
use opensacred_data::world::{Cell, Overlay, Sector, Sprites, StaticObject};
use serde::{Deserialize, Serialize};

use crate::catalog::LIQUIDS;
use crate::coords::GlobalCell;
use crate::doc::{At, Doc};
use crate::paint::{MOST_BLENDS, Paint, Way};

/// The catalog's layout; a cached catalog of another is mined again.
pub const VERSION: u32 = 2;
/// The catalog's file in a project's cache.
pub const CACHE_FILE: &str = "objects.ron";

/// The objects' flags: a building's object, a teleport and an upper storey's floor, which the
/// tools leave alone and the game does not draw with the world's art; a miniature, cut from its
/// type's atlas; an animated one.
const BUILDING: u32 = 0x10;
const TELEPORT: u32 = 0x80;
const FLOOR: u32 = 0x200;
const OWN: u32 = BUILDING | TELEPORT | FLOOR;
const MINIATURE: u32 = 0x20;
const ANIMATED: u32 = 0x40;
/// The side of a miniatures' atlas in texels.
const MINIATURE_ATLAS: u32 = 256;
/// A cell's flags: a building's structure, a door.
const STRUCTURE: u8 = 0x1;
const DOOR: u8 = 0x4;
/// How far about its foot a footprint is looked for, in cells, and the ring about that whose
/// cells, mostly walkable, tell an object that stands in the open; how often a cell must be
/// blocked to be in it, and in how many of the type's uses in the open at least.
const ABOUT: i64 = 3;
const RING: i64 = 4;
const SPAN: usize = 7;
const FOOTPRINT_SHARE: f64 = 0.85;
const FOOTPRINT_SEEN: u32 = 5;
/// How often a decal must lie at its place about the feet of a type's objects to be in its
/// ground stamp, and in how many of them at least.
const STAMP_SHARE: f64 = 0.6;
const STAMP_SEEN: u32 = 3;
/// How far a scattered miniature strays from its type's place in its cell, in pixels.
const STRAY: [i64; 2] = [24, 12];

/// What an object is, for the palette's lists and the agents' searches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Tree,
    Plant,
    Rock,
    /// Walls, fences, palisades and railings.
    Wall,
    /// The ground's small details: the miniatures.
    Detail,
    /// The parts and the furniture of the buildings, of the types mostly in their cells.
    Building,
    Other,
}

impl Group {
    pub const ALL: [Self; 7] = [
        Self::Tree,
        Self::Plant,
        Self::Rock,
        Self::Wall,
        Self::Detail,
        Self::Building,
        Self::Other,
    ];

    /// Its name for the agents.
    pub fn name(self) -> &'static str {
        match self {
            Self::Tree => "tree",
            Self::Plant => "plant",
            Self::Rock => "rock",
            Self::Wall => "wall",
            Self::Detail => "detail",
            Self::Building => "building",
            Self::Other => "other",
        }
    }

    /// Its label in the palette.
    pub fn label(self) -> &'static str {
        match self {
            Self::Tree => "Trees",
            Self::Plant => "Plants",
            Self::Rock => "Rocks",
            Self::Wall => "Walls, fences",
            Self::Detail => "Ground details",
            Self::Building => "Building parts",
            Self::Other => "Other",
        }
    }

    /// Its character on the diagram maps as text.
    pub fn letter(self) -> char {
        match self {
            Self::Tree => 'T',
            Self::Plant => 'p',
            Self::Rock => 'R',
            Self::Wall => 'W',
            Self::Detail => ',',
            Self::Building => 'B',
            Self::Other => 'o',
        }
    }

    /// Its colour on the diagram maps, sRGB.
    pub fn colour(self) -> [u8; 3] {
        match self {
            Self::Tree => [20, 110, 30],
            Self::Plant => [120, 220, 80],
            Self::Rock => [150, 150, 160],
            Self::Wall => [170, 110, 60],
            Self::Detail => [210, 200, 150],
            Self::Building => [200, 60, 60],
            Self::Other => [150, 80, 200],
        }
    }

    /// The group named `name`, as [`Group::name`] or its plural.
    pub fn named(name: &str) -> Option<Self> {
        let name = name.trim().to_lowercase();
        let name = name.strip_suffix('s').unwrap_or(&name);
        Self::ALL.into_iter().find(|g| g.name() == name)
    }
}

/// Words of the types' names, which the world's makers wrote mostly in German, and English
/// words for them, which the searches find them by: a stem in a name, written without its
/// umlauts, gives its words.
const WORDS: &[(&str, &str)] = &[
    ("baum", "tree"),
    ("busch", "bush"),
    ("strauch", "shrub"),
    ("hecke", "hedge"),
    ("pflanze", "plant"),
    ("blume", "flower"),
    ("bluete", "blossom flower"),
    ("gras", "grass"),
    ("farn", "fern plant"),
    ("schilf", "reed plant"),
    ("kaktus", "cactus plant"),
    ("pilz", "mushroom"),
    ("morchel", "mushroom"),
    ("shroom", "mushroom"),
    ("ranke", "vine plant"),
    ("liane", "vine plant"),
    ("palme", "palm tree"),
    ("tanne", "fir tree"),
    ("eiche", "oak tree"),
    ("birke", "birch tree"),
    ("weide", "willow tree"),
    ("bambus", "bamboo tree"),
    ("stumpf", "stump tree"),
    ("stamm", "trunk log tree"),
    ("laub", "leaves"),
    ("moos", "moss"),
    ("fels", "rock"),
    ("stein", "stone rock"),
    ("basalt", "basalt rock"),
    ("gebirge", "mountain rock"),
    ("klippe", "cliff rock"),
    ("stalag", "stalagmite rock"),
    ("kristall", "crystal"),
    ("mauer", "wall"),
    ("wand", "wall"),
    ("zaun", "fence"),
    ("latten", "fence"),
    ("palisade", "palisade fence"),
    ("gelaender", "railing"),
    ("saeule", "column pillar"),
    ("bogen", "arch"),
    ("bruecke", "bridge"),
    ("steg", "footbridge jetty"),
    ("turm", "tower"),
    ("eingang", "entrance"),
    ("ausgang", "exit"),
    ("treppe", "stairs"),
    ("leiter", "ladder"),
    ("tuer", "door"),
    ("fenster", "window"),
    ("dach", "roof"),
    ("keller", "cellar"),
    ("brunnen", "well fountain"),
    ("schmiede", "forge smithy"),
    ("zelt", "tent"),
    ("tisch", "table"),
    ("bank", "bench"),
    ("stuhl", "chair"),
    ("bett", "bed"),
    ("regal", "shelf"),
    ("schrank", "cupboard"),
    ("kiste", "crate box"),
    ("fass", "barrel"),
    ("faesser", "barrels"),
    ("krug", "jug"),
    ("korb", "basket"),
    ("heu", "hay"),
    ("stroh", "straw"),
    ("schild", "sign shield"),
    ("fackel", "torch"),
    ("laterne", "lantern"),
    ("lampe", "lamp"),
    ("kerze", "candle"),
    ("licht", "light"),
    ("feuer", "fire"),
    ("flamme", "flame fire"),
    ("skelett", "skeleton"),
    ("schaedel", "skull"),
    ("knochen", "bones"),
    ("leiche", "corpse"),
    ("grab", "grave"),
    ("sarkophag", "sarcophagus"),
    ("sarg", "coffin"),
    ("kreuz", "cross"),
    ("schnee", "snow"),
    ("eis", "ice"),
    ("sumpf", "swamp"),
    ("wueste", "desert"),
    ("vulkan", "volcano"),
    ("krater", "crater"),
    ("abgrund", "chasm"),
    ("schutt", "rubble"),
    ("truemmer", "debris rubble"),
    ("ruine", "ruin"),
    ("zerstoert", "destroyed"),
    ("kaputt", "broken"),
    ("defekt", "broken"),
    ("zerbrochen", "broken"),
    ("verbrannt", "burnt"),
    ("dunkel", "dark"),
    ("gross", "big"),
    ("klein", "small"),
    ("wagen", "wagon cart"),
    ("karren", "cart"),
    ("boot", "boat"),
    ("schiff", "ship"),
    ("wrack", "wreck"),
    ("anker", "anchor"),
    ("seil", "rope"),
    ("netz", "net"),
    ("galgen", "gallows"),
    ("kaefig", "cage"),
    ("folter", "torture"),
    ("thron", "throne"),
    ("fahne", "flag"),
    ("schatz", "treasure"),
    ("waffe", "weapon"),
    ("ruestung", "armour"),
    ("felle", "furs"),
    ("holz", "wood"),
    ("planke", "plank"),
    ("gebaelk", "beams"),
    ("burg", "castle"),
    ("festung", "fortress"),
    ("markt", "market"),
    ("wald", "forest"),
    ("haus", "house"),
    ("huette", "hut"),
    ("wasser", "water"),
    ("pfuetze", "puddle"),
    ("quelle", "spring"),
    ("spinnennetz", "cobweb"),
    ("pfahl", "stake post"),
    ("spiess", "spike"),
    ("insekt", "insect"),
    ("drache", "dragon"),
    ("baer", "bear"),
];

/// The words of the groups, by which a type's name and words place it.
const GROUP_WORDS: [(Group, &[&str]); 4] = [
    (Group::Wall, &["wall", "fence", "palisade", "railing"]),
    (
        Group::Tree,
        &["tree", "palm", "stump", "trunk", "bamboo", "log"],
    ),
    (
        Group::Plant,
        &[
            "bush", "shrub", "hedge", "plant", "flower", "grass", "cactus", "mushroom", "vine",
            "fern", "reed",
        ],
    ),
    (
        Group::Rock,
        &[
            "rock",
            "stone",
            "boulder",
            "basalt",
            "cliff",
            "mountain",
            "stalagmite",
            "stalactite",
            "iceberg",
            "crystal",
        ],
    ),
];

/// The type's byte of the trees and the walls (`items.pak +0x00`, OpenSacred's docs/02 §6.1).
const TREES_AND_WALLS: u32 = 25;

/// `name` in lower case, its umlauts written out.
fn plain(name: &str) -> String {
    name.to_lowercase()
        .replace('ä', "ae")
        .replace('ö', "oe")
        .replace('ü', "ue")
        .replace('ß', "ss")
}

/// The English words for the stems of `name`, each once.
pub fn words_of(name: &str) -> String {
    let name = plain(name);
    let mut found: Vec<&str> = Vec::new();
    for (stem, words) in WORDS {
        if name.contains(stem) {
            for word in words.split(' ') {
                if !found.contains(&word) {
                    found.push(word);
                }
            }
        }
    }
    found.join(" ")
}

/// The group of a type of `name` and `words`, a miniature's or one mostly in the buildings'
/// cells, of the type's byte `byte`.
fn group_of(name: &str, words: &str, miniature: bool, in_buildings: bool, byte: u32) -> Group {
    if miniature {
        return Group::Detail;
    }
    if in_buildings {
        return Group::Building;
    }
    let all = format!("{} {words}", plain(name));
    GROUP_WORDS
        .iter()
        .find(|(_, words)| words.iter().any(|w| all.contains(w)))
        .map(|&(group, _)| group)
        .unwrap_or(if byte == TREES_AND_WALLS {
            Group::Tree
        } else {
            Group::Other
        })
}

/// A type of object as the world places it, which the tools place the same way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectType {
    /// The type, an `Items.pak` record.
    pub kind: u32,
    /// 0 for a sprite's type; for a miniature's, the rank of its square among its kind's by
    /// their uses, the most used 0.
    pub variant: u16,
    /// The name the world's makers gave it, empty where the items' table has none.
    pub name: String,
    /// English words for its name's stems.
    pub words: String,
    pub group: Group,
    /// The objects of the world of the type.
    pub uses: u64,
    /// Its object placed on the cell `(0, 0)` at height 0: its flags, look and shadow, `x` and
    /// `y` its place from the cell's top corner.
    pub template: StaticObject,
    /// How the cells it stands on are blocked, where they mostly are.
    pub way: Option<Way>,
    /// The cells it blocks from its own, its own first; none where it blocks none.
    pub footprint: Vec<[i8; 2]>,
    /// Its picture's width and height on the screen at zoom 1.
    pub size: [u16; 2],
    /// Its ground stamp: the decals drawn on the cells about its foot, the most used first.
    #[serde(default)]
    pub stamp: Vec<Decal>,
}

/// A decal of a type's ground stamp: an overlay on the cell `at` from its object's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decal {
    pub at: [i8; 2],
    pub overlay: Overlay,
}

impl ObjectType {
    /// Its name, or its number where it has none; a miniature's square's rank after it.
    pub fn label(&self) -> String {
        let name = if self.name.is_empty() {
            format!("type {}", self.kind)
        } else {
            self.name.clone()
        };
        if self.template.flags & MINIATURE != 0 {
            format!("{name} #{}", self.variant)
        } else {
            name
        }
    }

    /// Whether every word of `query` is in its name, its English words or its group's name, or
    /// `query` is its number.
    pub fn matches(&self, query: &str) -> bool {
        let query = plain(query.trim());
        if query.is_empty() || query == self.kind.to_string() {
            return true;
        }
        let all = format!("{} {} {}", plain(&self.name), self.words, self.group.name());
        query.split_whitespace().all(|word| all.contains(word))
    }

    /// Whether it is a miniature's.
    pub fn miniature(&self) -> bool {
        self.template.flags & MINIATURE != 0
    }

    /// Where its picture comes from and the texels of it: a sprite's image whole, or a square
    /// of an atlas (`[x, y, width, height]`).
    pub fn picture(&self) -> Option<(Picture, [usize; 4])> {
        if self.miniature() {
            let mini = self.template.miniature?;
            let [a, b, c, _, _] = mini.params.map(usize::from);
            let atlas = usize::try_from(MINIATURE_ATLAS).ok()?;
            let region = if self.template.flags & ANIMATED != 0 {
                if a == 0 || b == 0 {
                    return None;
                }
                [0, 0, atlas / a, atlas / b]
            } else {
                [a, b, c, c]
            };
            return Some((Picture::Atlas(mini.atlas), region));
        }
        let [width, height] = self.size.map(usize::from);
        (self.template.sprite != 0 && width > 0 && height > 0)
            .then_some((Picture::Sprite(self.template.sprite), [0, 0, width, height]))
    }
}

/// An image a type's picture is cut from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Picture {
    /// A sprite's image, `world/sprites/<record>`.
    Sprite(u32),
    /// A miniatures' atlas, of the world's index's atlases.
    Atlas(u32),
}

/// The types of the world's objects.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectCatalog {
    pub version: u32,
    /// The converter's version of the assets it was mined from.
    pub assets_version: String,
    /// By type and variant.
    pub types: Vec<ObjectType>,
}

impl ObjectCatalog {
    /// Type `kind`'s variant `variant`.
    pub fn get(&self, kind: u32, variant: u16) -> Option<&ObjectType> {
        self.types
            .binary_search_by_key(&(kind, variant), |t| (t.kind, t.variant))
            .ok()
            .and_then(|i| self.types.get(i))
    }

    /// The variants of type `kind`.
    pub fn variants(&self, kind: u32) -> &[ObjectType] {
        let first = self.types.partition_point(|t| t.kind < kind);
        let end = self.types.partition_point(|t| t.kind <= kind);
        &self.types[first..end]
    }

    /// The type of `object`, its square's for a miniature.
    pub fn of_object(&self, object: &StaticObject) -> Option<&ObjectType> {
        let variants = self.variants(object.kind);
        if object.flags & MINIATURE == 0 {
            return variants.first();
        }
        variants
            .iter()
            .find(|t| t.template.miniature.map(|m| m.params) == object.miniature.map(|m| m.params))
    }

    /// The types that `query` matches, of `group` if given, the most used first.
    pub fn search(&self, query: &str, group: Option<Group>) -> Vec<&ObjectType> {
        let mut found: Vec<&ObjectType> = self
            .types
            .iter()
            .filter(|t| group.is_none_or(|g| t.group == g) && t.matches(query))
            .collect();
        found.sort_by_key(|t| (std::cmp::Reverse(t.uses), t.kind, t.variant));
        found
    }
}

/// The catalog cached in the directory `cache` for assets of `version`, if one is.
pub fn cached(cache: &std::path::Path, version: &str) -> Option<ObjectCatalog> {
    let text = std::fs::read_to_string(cache.join(CACHE_FILE)).ok()?;
    let catalog: ObjectCatalog = ron::from_str(&text).ok()?;
    (catalog.version == VERSION && catalog.assets_version == version).then_some(catalog)
}

/// Keeps `catalog` in the directory `cache`.
pub fn keep(cache: &std::path::Path, catalog: &ObjectCatalog) -> anyhow::Result<()> {
    let text = ron::to_string(catalog)?;
    crate::project::write_atomic(&cache.join(CACHE_FILE), text.as_bytes())?;
    Ok(())
}

/// What the mining counts of a type.
#[derive(Default)]
struct Tally {
    uses: u64,
    /// Its objects' flags and masks, how often each, and an object of each.
    looks: HashMap<(u32, u8), (u64, StaticObject)>,
    across: Vec<i64>,
    down: Vec<i64>,
    in_buildings: u64,
    /// Its feet walkable, open to arrows, solid.
    ways: [u64; 3],
    /// The cells about its foot seen in its sector, and blocked.
    seen: [[u32; SPAN]; SPAN],
    blocked: [[u32; SPAN]; SPAN],
    /// The cells about its foot seen for its stamp, and how often each overlay lay on each.
    looked: [[u32; SPAN]; SPAN],
    overlays: HashMap<(usize, usize, u32, Option<u32>), u32>,
}

/// The middle of `values`, none of none.
fn median(values: &mut [i64]) -> Option<i64> {
    if values.is_empty() {
        return None;
    }
    let middle = values.len() / 2;
    Some(*values.select_nth_unstable(middle).1)
}

/// A way's place in a tally.
fn way_index(way: Way) -> usize {
    match way {
        Way::Walkable => 0,
        Way::ArrowsPass => 1,
        Way::Solid => 2,
    }
}

/// The cells of `seen` blocked `blocked` that a type's footprint holds: those blocked in most of
/// its uses, joined to its foot.
fn footprint_of(seen: &[[u32; SPAN]; SPAN], blocked: &[[u32; SPAN]; SPAN]) -> Vec<[i8; 2]> {
    let centre = SPAN / 2;
    let held = |row: usize, column: usize| {
        let seen = seen[row][column];
        seen >= FOOTPRINT_SEEN
            && f64::from(blocked[row][column]) >= FOOTPRINT_SHARE * f64::from(seen)
    };
    let mut footprint = vec![[0i8, 0i8]];
    let mut reached: HashSet<(usize, usize)> = HashSet::from([(centre, centre)]);
    let mut queue = VecDeque::from([(centre, centre)]);
    while let Some((row, column)) = queue.pop_front() {
        let near = [
            (row.wrapping_sub(1), column),
            (row + 1, column),
            (row, column.wrapping_sub(1)),
            (row, column + 1),
        ];
        for (r, c) in near {
            if r < SPAN && c < SPAN && !reached.contains(&(r, c)) && held(r, c) {
                reached.insert((r, c));
                queue.push_back((r, c));
                let offset =
                    |v: usize| i8::try_from(v).unwrap_or(0) - i8::try_from(centre).unwrap_or(0);
                footprint.push([offset(c), offset(r)]);
            }
        }
    }
    footprint
}

/// The ground stamp of a type whose feet saw the cells `looked` about them with the overlays
/// `overlays`: those that lie at their place about most of its feet, on cells joined to its foot
/// through cells of the stamp (a neighbour's base, which trees in rows bring in, lies apart), the
/// most frequent first.
fn stamp_of(
    looked: &[[u32; SPAN]; SPAN],
    overlays: &HashMap<(usize, usize, u32, Option<u32>), u32>,
) -> Vec<Decal> {
    let centre = i8::try_from(SPAN / 2).unwrap_or(0);
    let mut stamp: Vec<(u32, Decal)> = overlays
        .iter()
        .filter(|&(&(r, c, _, _), &count)| {
            let seen = looked[r][c];
            seen >= STAMP_SEEN && f64::from(count) >= STAMP_SHARE * f64::from(seen)
        })
        .map(|(&(r, c, art, mask), &count)| {
            let offset = |v: usize| i8::try_from(v).unwrap_or(0) - centre;
            (
                count,
                Decal {
                    at: [offset(c), offset(r)],
                    overlay: Overlay { art, mask },
                },
            )
        })
        .collect();
    // The cells joined to the foot, side or corner, through cells that hold a decal.
    let mut joined: HashSet<[i8; 2]> = HashSet::from([[0, 0]]);
    let mut queue = VecDeque::from([[0i8, 0i8]]);
    while let Some([x, y]) = queue.pop_front() {
        for (dx, dy) in [
            (-1, -1),
            (0, -1),
            (1, -1),
            (-1, 0),
            (1, 0),
            (-1, 1),
            (0, 1),
            (1, 1),
        ] {
            let next = [x + dx, y + dy];
            if !joined.contains(&next) && stamp.iter().any(|(_, d)| d.at == next) {
                joined.insert(next);
                queue.push_back(next);
            }
        }
    }
    stamp.retain(|(_, decal)| joined.contains(&decal.at));
    stamp.sort_by_key(|(count, decal)| {
        (
            std::cmp::Reverse(*count),
            decal.at,
            decal.overlay.art,
            decal.overlay.mask,
        )
    });
    stamp.into_iter().map(|(_, decal)| decal).collect()
}

/// Mines the object catalog from sectors given one by one.
#[derive(Default)]
pub struct ObjectMiner {
    /// By type and, for a miniature, its square's parameters.
    tallies: HashMap<(u32, Option<[u8; 5]>), Tally>,
}

/// Cells per side of a sector, as a coordinate.
const SECTOR: i64 = 64;

impl ObjectMiner {
    /// Counts the objects of the sector, those the tools may place. An object's footprint is
    /// learnt from those that stand in the open, the ring of cells four from its foot mostly
    /// walkable: a forest's floor is blocked whole about its trees. A cell about an object's foot
    /// that holds a sprite's object of its own is not counted: a row of fences blocks the cells
    /// beside each fence by the fences on them.
    pub fn add(&mut self, sector: &Sector) {
        let occupied: HashSet<u16> = sector
            .statics
            .iter()
            .filter(|o| o.flags & (OWN | MINIATURE) == 0)
            .map(|o| o.cell)
            .collect();
        for object in &sector.statics {
            if object.flags & OWN != 0 || !object.children.is_empty() || object.kind == 0 {
                continue;
            }
            let miniature = object.flags & MINIATURE != 0;
            if (miniature && object.miniature.is_none()) || (!miniature && object.sprite == 0) {
                continue;
            }
            let index = usize::from(object.cell);
            let Some(cell) = sector.cells.get(index) else {
                continue;
            };
            let key = (
                object.kind,
                object.miniature.filter(|_| miniature).map(|m| m.params),
            );
            let tally = self.tallies.entry(key).or_default();
            tally.uses += 1;
            let index = i64::try_from(index).unwrap_or(0);
            let (row, column) = (index / SECTOR, index % SECTOR);
            let foot = GlobalCell::new(
                i64::from(sector.x) * SECTOR + column,
                i64::from(sector.y) * SECTOR + row,
            );
            let (x, y) = corner(foot);
            tally.across.push(i64::from(object.x) - x);
            tally.down.push(i64::from(object.y) - y);
            if cell.flags & STRUCTURE != 0 {
                tally.in_buildings += 1;
            }
            tally.ways[way_index(Way::of(cell))] += 1;
            // The cell `(dx, dy)` from the foot within the sector, unless another object stands
            // on it.
            let near = |dx: i64, dy: i64| -> Option<&Cell> {
                let (row, column) = (row + dy, column + dx);
                if !(0..SECTOR).contains(&row) || !(0..SECTOR).contains(&column) {
                    return None;
                }
                let index = row * SECTOR + column;
                if (dx, dy) != (0, 0) && u16::try_from(index).is_ok_and(|i| occupied.contains(&i)) {
                    return None;
                }
                sector.cells.get(usize::try_from(index).ok()?)
            };
            if !miniature {
                for (r, dy) in (-ABOUT..=ABOUT).enumerate() {
                    for (c, dx) in (-ABOUT..=ABOUT).enumerate() {
                        let (row, column) = (row + dy, column + dx);
                        if !(0..SECTOR).contains(&row) || !(0..SECTOR).contains(&column) {
                            continue;
                        }
                        let Some(near) = usize::try_from(row * SECTOR + column)
                            .ok()
                            .and_then(|i| sector.cells.get(i))
                        else {
                            continue;
                        };
                        tally.looked[r][c] += 1;
                        let mut counted: Vec<&Overlay> = Vec::new();
                        for overlay in &near.overlays {
                            if !counted.contains(&overlay) {
                                counted.push(overlay);
                                *tally
                                    .overlays
                                    .entry((r, c, overlay.art, overlay.mask))
                                    .or_default() += 1;
                            }
                        }
                    }
                }
            }
            let (mut ring, mut open) = (0u32, 0u32);
            for dy in -RING..=RING {
                for dx in -RING..=RING {
                    if dx.abs().max(dy.abs()) == RING
                        && let Some(cell) = near(dx, dy)
                    {
                        ring += 1;
                        open += u32::from(Way::of(cell) == Way::Walkable);
                    }
                }
            }
            if ring > 0 && 2 * open >= ring {
                for (r, dy) in (-ABOUT..=ABOUT).enumerate() {
                    for (c, dx) in (-ABOUT..=ABOUT).enumerate() {
                        if let Some(cell) = near(dx, dy) {
                            tally.seen[r][c] += 1;
                            if Way::of(cell) != Way::Walkable {
                                tally.blocked[r][c] += 1;
                            }
                        }
                    }
                }
            }
            let look = tally
                .looks
                .entry((object.flags, object.mask))
                .or_insert_with(|| {
                    let mut sample = object.clone();
                    sample.children.clear();
                    (0, sample)
                });
            look.0 += 1;
        }
    }

    /// The catalog of the sectors added for assets of `version`, the types named by `name`, the
    /// sprites' sizes from `sprites`.
    pub fn finish(
        self,
        version: &str,
        name: impl Fn(u32) -> Option<String>,
        sprites: &Sprites,
    ) -> ObjectCatalog {
        let mut types: Vec<(Option<[u8; 5]>, ObjectType)> = Vec::new();
        for ((kind, params), mut tally) in self.tallies {
            let Some((_, template)) = tally.looks.into_values().max_by_key(|(count, sample)| {
                (*count, std::cmp::Reverse((sample.flags, sample.mask)))
            }) else {
                continue;
            };
            let (Some(across), Some(down)) = (median(&mut tally.across), median(&mut tally.down))
            else {
                continue;
            };
            let mut template = template;
            template.cell = 0;
            template.record = 0;
            template.x = i32::try_from(across).unwrap_or(0);
            template.y = i32::try_from(down).unwrap_or(0);
            let miniature = template.flags & MINIATURE != 0;
            let size = if miniature {
                let Some(mini) = template.miniature else {
                    continue;
                };
                let [a, b, c, _, _] = mini.params.map(u32::from);
                let side = if template.flags & ANIMATED != 0 {
                    if a == 0 || b == 0 {
                        continue;
                    }
                    (MINIATURE_ATLAS / a).max(MINIATURE_ATLAS / b)
                } else {
                    c
                };
                let side = u16::try_from(side).unwrap_or(0);
                [side, side]
            } else {
                let Some(Some(sprite)) = usize::try_from(template.sprite)
                    .ok()
                    .and_then(|i| sprites.sprites.get(i))
                else {
                    continue;
                };
                let [x0, y0, x1, y1] = sprite.rect;
                [x1.saturating_sub(x0), y1.saturating_sub(y0)]
            };
            if size.contains(&0) {
                continue;
            }
            // A ground detail blocks nothing of its own: those in a forest lie on its blocked floor.
            let blocked = tally.ways[1] + tally.ways[2];
            let way = (!miniature && blocked * 2 > tally.uses).then(|| {
                if tally.ways[1] > tally.ways[2] {
                    Way::ArrowsPass
                } else {
                    Way::Solid
                }
            });
            let footprint = if way.is_some() {
                footprint_of(&tally.seen, &tally.blocked)
            } else {
                Vec::new()
            };
            let stamp = stamp_of(&tally.looked, &tally.overlays);
            let name = name(kind).unwrap_or_default();
            let words = words_of(&name);
            let group = group_of(
                &name,
                &words,
                miniature,
                tally.in_buildings * 2 > tally.uses,
                template.type_flags & 0xFF,
            );
            types.push((
                params,
                ObjectType {
                    kind,
                    variant: 0,
                    name,
                    words,
                    group,
                    uses: tally.uses,
                    template,
                    way,
                    footprint,
                    size,
                    stamp,
                },
            ));
        }
        // A miniature's squares ranked by their uses within their kind.
        types.sort_by_key(|(params, t)| (t.kind, std::cmp::Reverse(t.uses), *params));
        let mut last = None;
        let mut rank = 0u16;
        for (_, t) in &mut types {
            if last == Some(t.kind) {
                rank = rank.saturating_add(1);
            } else {
                rank = 0;
                last = Some(t.kind);
            }
            t.variant = rank;
        }
        let mut types: Vec<ObjectType> = types.into_iter().map(|(_, t)| t).collect();
        types.sort_by_key(|t| (t.kind, t.variant));
        ObjectCatalog {
            version: VERSION,
            assets_version: version.to_owned(),
            types,
        }
    }
}

/// The top corner of `cell` on the original's screen at zoom 1.
fn corner(cell: GlobalCell) -> (i64, i64) {
    (48 * (cell.x - cell.y), 24 * (cell.x + cell.y))
}

/// The ground's height at the middle of `cell`, in pixels: its corners' mean, rounded.
pub fn ground_height(cell: &Cell) -> i64 {
    let sum: i64 = cell.heights.iter().map(|&h| i64::from(h)).sum();
    (sum + 2).div_euclid(4)
}

/// `ty`'s object placed on the cell `at`, whose ground stands `height` pixels at its middle,
/// `stray` pixels from the type's place.
pub fn placed(ty: &ObjectType, at: GlobalCell, height: i64, stray: (i64, i64)) -> StaticObject {
    let (x, y) = corner(at);
    let mut object = ty.template.clone();
    object.cell = u16::try_from(at.index()).unwrap_or(0);
    object.x = i32::try_from(x + i64::from(ty.template.x) + stray.0).unwrap_or(object.x);
    object.y = i32::try_from(y + i64::from(ty.template.y) + stray.1 - height).unwrap_or(object.y);
    object
}

/// Puts `object` into `statics` after the objects of the cells up to its own; answers its slot
/// among its cell's.
pub fn insert(statics: &mut Vec<StaticObject>, object: StaticObject) -> usize {
    let first = statics.partition_point(|o| o.cell < object.cell);
    let end = statics.partition_point(|o| o.cell <= object.cell);
    statics.insert(end, object);
    end - first
}

/// The index in `statics` of the object of slot `slot` of the cell `cell`.
pub fn index_of(statics: &[StaticObject], cell: u16, slot: usize) -> Option<usize> {
    let index = statics.partition_point(|o| o.cell < cell) + slot;
    (statics.get(index)?.cell == cell).then_some(index)
}

/// The objects of the cell `cell`, in their slots' order.
pub fn in_cell(statics: &[StaticObject], cell: u16) -> &[StaticObject] {
    let first = statics.partition_point(|o| o.cell < cell);
    let end = statics.partition_point(|o| o.cell <= cell);
    &statics[first..end]
}

/// Whether `object` is a building's own, which the tools leave alone.
pub fn locked(object: &StaticObject) -> bool {
    object.flags & OWN != 0 || !object.children.is_empty()
}

/// Whether the cell is one the tools block and free: not a stair's, a teleport's, an entrance's,
/// a door's, a building's or a liquid's.
fn may_block(cell: &Cell) -> bool {
    !matches!(cell.ground & 0xF, 3 | 5..=10)
        && cell.flags & (DOOR | STRUCTURE) == 0
        && !LIQUIDS.contains(&(cell.ground >> 4))
}

/// Blocks `cell` as `way`, never opening it further; answers whether it changed.
fn block(cell: &mut Cell, way: Way) -> bool {
    let now = Way::of(cell);
    if !may_block(cell) || now == Way::Solid || now == way {
        return false;
    }
    Paint::Way(way).apply(GlobalCell::default(), cell)
}

/// Frees `cell` where it is blocked as `way`; answers whether it changed.
fn free(cell: &mut Cell, way: Way) -> bool {
    if !may_block(cell) || Way::of(cell) != way {
        return false;
    }
    Paint::Way(Way::Walkable).apply(GlobalCell::default(), cell)
}

/// The cells that `ty` blocks standing on `foot`.
pub fn footprint(ty: &ObjectType, foot: GlobalCell) -> Vec<GlobalCell> {
    ty.footprint
        .iter()
        .map(|&[dx, dy]| GlobalCell::new(foot.x + i64::from(dx), foot.y + i64::from(dy)))
        .collect()
}

/// An object of the world: its cell, and its place among the cell's objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Slot {
    pub cell: GlobalCell,
    pub slot: usize,
}

/// Where the sectors come from: the document's, else `base`'s.
pub type Base<'a> = &'a dyn Fn(At) -> Option<Arc<Sector>>;

/// Sector `at` as the document has it, else as `base` has it.
pub(crate) fn sector_of(doc: &Doc, base: Base, at: At) -> Option<Arc<Sector>> {
    doc.sector(at).cloned().or_else(|| base(at))
}

/// The cell `cell` as the document has it.
pub(crate) fn cell_of(doc: &Doc, base: Base, cell: GlobalCell) -> Option<Cell> {
    sector_of(doc, base, cell.sector()?)?
        .cells
        .get(cell.index())
        .cloned()
}

/// What an edit of the objects did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Done {
    /// The objects placed, or where those moved or copied are now.
    pub objects: Vec<Slot>,
    /// The cells blocked and freed.
    pub blocked: usize,
    pub freed: usize,
    /// The cells whose decals a ground stamp laid or took off.
    pub painted: usize,
}

/// Why the cell `cell` takes no object, if it does not.
fn refused(doc: &Doc, base: Base, cell: GlobalCell) -> Option<String> {
    let Some(data) = cell_of(doc, base, cell) else {
        return Some(format!(
            "cell {},{}: the world has no area there",
            cell.x, cell.y
        ));
    };
    (data.flags & STRUCTURE != 0).then(|| {
        format!(
            "cell {},{} belongs to a building, which takes no objects from these tools",
            cell.x, cell.y
        )
    })
}

/// Blocks the cells of `ty`'s footprint on `foot`; answers how many changed.
fn block_footprint(doc: &mut Doc, base: Base, ty: &ObjectType, foot: GlobalCell) -> usize {
    let Some(way) = ty.way else {
        return 0;
    };
    footprint(ty, foot)
        .into_iter()
        .filter(|&cell| doc.paint(cell, base, |data| block(data, way)))
        .count()
}

/// Whether an object of the world other than those on `gone` holds the cell `cell` blocked as
/// `way` by its type's footprint.
fn held(doc: &Doc, base: Base, catalog: &ObjectCatalog, cell: GlobalCell, way: Way) -> bool {
    for dy in -ABOUT..=ABOUT {
        for dx in -ABOUT..=ABOUT {
            let foot = GlobalCell::new(cell.x - dx, cell.y - dy);
            let Some(sector) = foot.sector().and_then(|at| sector_of(doc, base, at)) else {
                continue;
            };
            let index = u16::try_from(foot.index()).unwrap_or(0);
            for object in in_cell(&sector.statics, index) {
                let Some(ty) = catalog.of_object(object) else {
                    continue;
                };
                if ty.way == Some(way) && footprint(ty, foot).contains(&cell) {
                    return true;
                }
            }
        }
    }
    false
}

/// Whether the object on `foot` stands in the open: the ring of cells four from it mostly
/// walkable, as for the footprints learnt ([`ObjectMiner::add`]).
fn in_the_open(doc: &Doc, base: Base, foot: GlobalCell) -> bool {
    let (mut ring, mut open) = (0u32, 0u32);
    for dy in -RING..=RING {
        for dx in -RING..=RING {
            if dx.abs().max(dy.abs()) != RING {
                continue;
            }
            if let Some(cell) = cell_of(doc, base, GlobalCell::new(foot.x + dx, foot.y + dy)) {
                ring += 1;
                open += u32::from(Way::of(&cell) == Way::Walkable);
            }
        }
    }
    ring > 0 && 2 * open >= ring
}

/// Frees the cells of the footprints of `gone`'s objects that stood in the open and that no other
/// object holds; answers how many changed. Within a forest, whose floor its makers blocked whole,
/// the cells stay as they are.
fn free_footprints(
    doc: &mut Doc,
    base: Base,
    catalog: &ObjectCatalog,
    gone: &[(GlobalCell, StaticObject)],
) -> usize {
    let mut freed = 0;
    for (foot, object) in gone {
        let Some(ty) = catalog.of_object(object) else {
            continue;
        };
        let Some(way) = ty.way else {
            continue;
        };
        if !in_the_open(doc, base, *foot) {
            continue;
        }
        for cell in footprint(ty, *foot) {
            if !held(doc, base, catalog, cell, way) && doc.paint(cell, base, |data| free(data, way))
            {
                freed += 1;
            }
        }
    }
    freed
}

/// Lays `ty`'s ground stamp about `foot`, each decal over a cell's own unless it lies there
/// already or the cell has the most it may; answers the cells changed.
fn stamp(doc: &mut Doc, base: Base, ty: &ObjectType, foot: GlobalCell) -> usize {
    let mut cells: Vec<GlobalCell> = Vec::new();
    for decal in &ty.stamp {
        let cell = GlobalCell::new(
            foot.x + i64::from(decal.at[0]),
            foot.y + i64::from(decal.at[1]),
        );
        let laid = doc.paint(cell, base, |data| {
            if data.overlays.contains(&decal.overlay) || data.overlays.len() >= MOST_BLENDS {
                return false;
            }
            data.overlays.push(decal.overlay);
            true
        });
        if laid && !cells.contains(&cell) {
            cells.push(cell);
        }
    }
    cells.len()
}

/// Whether an object of the world holds `overlay` on the cell `cell` by its type's stamp.
fn stamped(
    doc: &Doc,
    base: Base,
    catalog: &ObjectCatalog,
    cell: GlobalCell,
    overlay: Overlay,
) -> bool {
    for dy in -ABOUT..=ABOUT {
        for dx in -ABOUT..=ABOUT {
            let foot = GlobalCell::new(cell.x - dx, cell.y - dy);
            let Some(sector) = foot.sector().and_then(|at| sector_of(doc, base, at)) else {
                continue;
            };
            let index = u16::try_from(foot.index()).unwrap_or(0);
            for object in in_cell(&sector.statics, index) {
                let Some(ty) = catalog.of_object(object) else {
                    continue;
                };
                let at = [i8::try_from(dx).unwrap_or(0), i8::try_from(dy).unwrap_or(0)];
                if ty.stamp.iter().any(|d| d.at == at && d.overlay == overlay) {
                    return true;
                }
            }
        }
    }
    false
}

/// Takes off the ground stamps of `gone`'s objects, each decal that no other object's stamp
/// holds; answers the cells changed.
fn unstamp(
    doc: &mut Doc,
    base: Base,
    catalog: &ObjectCatalog,
    gone: &[(GlobalCell, StaticObject)],
) -> usize {
    let mut cells: Vec<GlobalCell> = Vec::new();
    for (foot, object) in gone {
        let Some(ty) = catalog.of_object(object) else {
            continue;
        };
        for decal in &ty.stamp {
            let cell = GlobalCell::new(
                foot.x + i64::from(decal.at[0]),
                foot.y + i64::from(decal.at[1]),
            );
            if stamped(doc, base, catalog, cell, decal.overlay) {
                continue;
            }
            let taken = doc.paint(cell, base, |data| {
                let Some(i) = data.overlays.iter().rposition(|o| *o == decal.overlay) else {
                    return false;
                };
                data.overlays.remove(i);
                true
            });
            if taken && !cells.contains(&cell) {
                cells.push(cell);
            }
        }
    }
    cells.len()
}

/// Places `ty`'s object on the cell `at`, `stray` pixels from its type's place, its footprint
/// blocked if `block`; answers where it is.
pub fn place(
    doc: &mut Doc,
    base: Base,
    ty: &ObjectType,
    at: GlobalCell,
    stray: (i64, i64),
    block: bool,
    done: &mut Done,
) -> Result<(), String> {
    if let Some(why) = refused(doc, base, at) {
        return Err(why);
    }
    let sector = at.sector().ok_or("outside the world")?;
    let height = cell_of(doc, base, at).map_or(0, |c| ground_height(&c));
    let object = placed(ty, at, height, stray);
    let mut slot = 0;
    doc.set_statics(sector, base, |list| {
        slot = insert(list, object);
        true
    });
    done.objects.push(Slot { cell: at, slot });
    done.painted += stamp(doc, base, ty, at);
    if block {
        done.blocked += block_footprint(doc, base, ty, at);
    }
    Ok(())
}

/// The objects at `slots`, each with its index in its sector's list; an error names one that is
/// not there or that is a building's own.
fn found(
    doc: &Doc,
    base: Base,
    slots: &[Slot],
) -> Result<Vec<(Slot, At, usize, StaticObject)>, String> {
    let mut found = Vec::new();
    for &slot in slots {
        let cell = slot.cell;
        let at = cell
            .sector()
            .ok_or_else(|| format!("cell {},{}: outside the world", cell.x, cell.y))?;
        let sector = sector_of(doc, base, at)
            .ok_or_else(|| format!("cell {},{}: the world has no area there", cell.x, cell.y))?;
        let index = u16::try_from(cell.index())
            .ok()
            .and_then(|i| index_of(&sector.statics, i, slot.slot))
            .ok_or_else(|| {
                format!(
                    "cell {},{} has no object in slot {}: see objects_list",
                    cell.x, cell.y, slot.slot
                )
            })?;
        let object = sector.statics[index].clone();
        if locked(&object) {
            return Err(format!(
                "the object in slot {} of cell {},{} is a building's own, which these tools \
                 leave alone",
                slot.slot, cell.x, cell.y
            ));
        }
        found.push((slot, at, index, object));
    }
    found.sort_by_key(|(slot, ..)| *slot);
    found.dedup_by_key(|(slot, ..)| *slot);
    Ok(found)
}

/// Takes the objects at `slots` away, freeing the cells their footprints held if `free`.
pub fn remove(
    doc: &mut Doc,
    base: Base,
    catalog: &ObjectCatalog,
    slots: &[Slot],
    free: bool,
    done: &mut Done,
) -> Result<(), String> {
    let gone = take(doc, base, slots)?;
    done.painted += unstamp(doc, base, catalog, &gone);
    if free {
        done.freed += free_footprints(doc, base, catalog, &gone);
    }
    Ok(())
}

/// Takes the objects at `slots` out of their sectors; answers them with their cells.
fn take(
    doc: &mut Doc,
    base: Base,
    slots: &[Slot],
) -> Result<Vec<(GlobalCell, StaticObject)>, String> {
    let found = found(doc, base, slots)?;
    let mut by_sector: HashMap<At, Vec<usize>> = HashMap::new();
    for (_, at, index, _) in &found {
        by_sector.entry(*at).or_default().push(*index);
    }
    for (at, mut indices) in by_sector {
        indices.sort_unstable_by(|a, b| b.cmp(a));
        doc.set_statics(at, base, |list| {
            for index in indices {
                list.remove(index);
            }
            true
        });
    }
    Ok(found
        .into_iter()
        .map(|(slot, _, _, object)| (slot.cell, object))
        .collect())
}

/// Moves the objects at `slots` by `by` cells, or copies them there if `copy`: each keeps its
/// place in its cell's picture and follows the ground's height there; the cells their footprints
/// held are freed and the new ones blocked if `block`.
#[expect(
    clippy::too_many_arguments,
    reason = "a carry's own arguments and those every edit of the objects takes"
)]
pub fn carry(
    doc: &mut Doc,
    base: Base,
    catalog: &ObjectCatalog,
    slots: &[Slot],
    by: (i64, i64),
    copy: bool,
    block: bool,
    done: &mut Done,
) -> Result<(), String> {
    let found = found(doc, base, slots)?;
    for (slot, ..) in &found {
        let to = GlobalCell::new(slot.cell.x + by.0, slot.cell.y + by.1);
        if let Some(why) = refused(doc, base, to) {
            return Err(why);
        }
    }
    let heights: Vec<(i64, i64)> = found
        .iter()
        .map(|(slot, ..)| {
            let to = GlobalCell::new(slot.cell.x + by.0, slot.cell.y + by.1);
            let height = |cell| cell_of(doc, base, cell).map_or(0, |c| ground_height(&c));
            (height(slot.cell), height(to))
        })
        .collect();
    let carried: Vec<(GlobalCell, StaticObject)> = if copy {
        found
            .into_iter()
            .map(|(slot, _, _, object)| (slot.cell, object))
            .collect()
    } else {
        let slots: Vec<Slot> = found.iter().map(|(slot, ..)| *slot).collect();
        let gone = take(doc, base, &slots)?;
        done.painted += unstamp(doc, base, catalog, &gone);
        if block {
            done.freed += free_footprints(doc, base, catalog, &gone);
        }
        gone
    };
    let (dx, dy) = (48 * (by.0 - by.1), 24 * (by.0 + by.1));
    for ((from, mut object), (was, is)) in carried.into_iter().zip(heights) {
        let to = GlobalCell::new(from.x + by.0, from.y + by.1);
        let Some(at) = to.sector() else {
            continue;
        };
        object.cell = u16::try_from(to.index()).unwrap_or(0);
        object.x = i32::try_from(i64::from(object.x) + dx).unwrap_or(object.x);
        object.y = i32::try_from(i64::from(object.y) + dy - (is - was)).unwrap_or(object.y);
        let ty = catalog.of_object(&object).cloned();
        let mut slot = 0;
        doc.set_statics(at, base, |list| {
            slot = insert(list, object);
            true
        });
        done.objects.push(Slot { cell: to, slot });
        if let Some(ty) = ty {
            done.painted += stamp(doc, base, &ty, to);
            if block {
                done.blocked += block_footprint(doc, base, &ty, to);
            }
        }
    }
    Ok(())
}

/// Lifts the objects of `statics` on the cells of `lifts` by the rise of their ground there, in
/// pixels, the objects attached to them too; answers how many moved.
pub fn lift(statics: &mut [StaticObject], lifts: &HashMap<u16, i64>) -> usize {
    fn up(object: &mut StaticObject, rise: i64) {
        object.y = i32::try_from(i64::from(object.y) - rise).unwrap_or(object.y);
        for child in &mut object.children {
            up(child, rise);
        }
    }
    let mut moved = 0;
    for object in statics {
        if let Some(&rise) = lifts.get(&object.cell)
            && rise != 0
        {
            up(object, rise);
            moved += 1;
        }
    }
    moved
}

/// Sets each cell of `changed` in `doc`, within the gesture under way, the objects on a cell
/// whose ground rose or sank lifted with it; answers the cells changed and the objects lifted.
pub fn put_land(doc: &mut Doc, base: Base, changed: Vec<(GlobalCell, Cell)>) -> (usize, usize) {
    let mut lifts: HashMap<At, HashMap<u16, i64>> = HashMap::new();
    let mut count = 0;
    for (cell, data) in changed {
        let Some(at) = cell.sector() else {
            continue;
        };
        let before = cell_of(doc, base, cell).map_or(0, |c| ground_height(&c));
        let rise = ground_height(&data) - before;
        let painted = doc.paint(cell, base, |now| {
            *now = data;
            true
        });
        if painted {
            count += 1;
            if rise != 0 {
                *lifts
                    .entry(at)
                    .or_default()
                    .entry(u16::try_from(cell.index()).unwrap_or(0))
                    .or_default() += rise;
            }
        }
    }
    let mut lifted = 0;
    for (at, lifts) in lifts {
        doc.set_statics(at, base, |list| {
            lifted += lift(list, &lifts);
            true
        });
    }
    (count, lifted)
}

/// A small generator of numbers, the same for the same seed.
pub struct Dice(u64);

impl Dice {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    /// A number below `n`, 0 for none.
    pub fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        if n == 0 { 0 } else { self.0 % n }
    }

    /// Whether a chance of `share` of 1 comes up.
    pub fn chance(&mut self, share: f32) -> bool {
        let roll = self.below(1_000_000);
        f64::from(u32::try_from(roll).unwrap_or(0)) < f64::from(share) * 1_000_000.0
    }

    /// A number from `-most` to `most`.
    pub fn about(&mut self, most: i64) -> i64 {
        let span = u64::try_from(2 * most + 1).unwrap_or(1);
        i64::try_from(self.below(span)).unwrap_or(0) - most
    }
}

/// Scatters `types` over `cells`, about `density` of those free for them each taking one of them
/// at random from a generator of `seed`: a cell is free where it may be walked, is no building's
/// and no liquid's, and holds no object other than the ground's details unless the types are
/// those; a ground detail strays a little about its place. Answers what it placed.
#[expect(
    clippy::too_many_arguments,
    reason = "a scatter's own arguments and those every edit of the objects takes"
)]
pub fn scatter(
    doc: &mut Doc,
    base: Base,
    types: &[&ObjectType],
    cells: &[GlobalCell],
    density: f32,
    seed: u64,
    block: bool,
    done: &mut Done,
) {
    if types.is_empty() {
        return;
    }
    let mut dice = Dice::new(seed);
    let count = u64::try_from(types.len()).unwrap_or(1);
    for &cell in cells {
        if !dice.chance(density) {
            continue;
        }
        let ty = types[usize::try_from(dice.below(count)).unwrap_or(0)];
        let stray = if ty.miniature() {
            (dice.about(STRAY[0]), dice.about(STRAY[1]))
        } else {
            (0, 0)
        };
        let Some(data) = cell_of(doc, base, cell) else {
            continue;
        };
        if Way::of(&data) != Way::Walkable
            || data.flags & STRUCTURE != 0
            || LIQUIDS.contains(&(data.ground >> 4))
        {
            continue;
        }
        let crowded = cell
            .sector()
            .and_then(|at| sector_of(doc, base, at))
            .is_some_and(|s| {
                let index = u16::try_from(cell.index()).unwrap_or(0);
                in_cell(&s.statics, index)
                    .iter()
                    .any(|o| o.flags & MINIATURE == 0 || ty.miniature())
            });
        if crowded {
            continue;
        }
        let _ = place(doc, base, ty, cell, stray, block, done);
    }
}

/// A picture `side` pixels square of the texels `region` (`[x, y, width, height]`) of `image`,
/// scaled to fit and centred, its alpha over a dark grey.
pub fn thumbnail(image: &Rgba, region: [usize; 4], side: usize) -> Vec<u8> {
    const BEHIND: u64 = 52;
    let [x0, y0, width, height] = region;
    let most = width.max(height).max(1);
    let (shift_x, shift_y) = ((most - width) / 2, (most - height) / 2);
    let mut pixels = Vec::with_capacity(side * side * 4);
    for v in 0..side {
        for u in 0..side {
            // The texels under the pixel, the region's longer side across the picture.
            let (left, top) = (u * most / side, v * most / side);
            let right = ((u + 1) * most / side).max(left + 1);
            let bottom = ((v + 1) * most / side).max(top + 1);
            // The colours weighed by their alpha, and the alpha, summed.
            let mut sum = [0u64; 4];
            let mut count = 0u64;
            for ty in top..bottom {
                for tx in left..right {
                    count += 1;
                    let (Some(x), Some(y)) = (tx.checked_sub(shift_x), ty.checked_sub(shift_y))
                    else {
                        continue;
                    };
                    if x >= width || y >= height {
                        continue;
                    }
                    let (x, y) = (x0 + x, y0 + y);
                    if x >= image.width || y >= image.height {
                        continue;
                    }
                    let at = (y * image.width + x) * 4;
                    let texel = &image.pixels[at..at + 4];
                    let alpha = u64::from(texel[3]);
                    for (total, &channel) in sum.iter_mut().zip(&texel[..3]) {
                        *total += u64::from(channel) * alpha / 255;
                    }
                    sum[3] += alpha;
                }
            }
            let count = count.max(1);
            let alpha = sum[3] / count;
            for total in &sum[..3] {
                let colour = total / count + BEHIND * (255 - alpha) / 255;
                pixels.push(u8::try_from(colour.min(255)).unwrap_or(255));
            }
            pixels.push(255);
        }
    }
    pixels
}

/// Pictures of `side` pixels square laid out `columns` a row, with a pixel of grey between them,
/// as a PNG.
pub fn contact_sheet(pictures: &[Vec<u8>], side: usize, columns: usize) -> anyhow::Result<Vec<u8>> {
    let columns = columns.max(1);
    let rows = pictures.len().div_ceil(columns).max(1);
    let (width, height) = (columns * (side + 1) + 1, rows * (side + 1) + 1);
    let mut image = vec![90u8; width * height * 4];
    for (i, picture) in pictures.iter().enumerate() {
        let (left, top) = (
            (i % columns) * (side + 1) + 1,
            (i / columns) * (side + 1) + 1,
        );
        for y in 0..side {
            let from = y * side * 4;
            let to = ((top + y) * width + left) * 4;
            if let Some(row) = picture.get(from..from + side * 4) {
                image[to..to + side * 4].copy_from_slice(row);
            }
        }
    }
    let mut out = Vec::new();
    {
        let mut encoder =
            png::Encoder::new(&mut out, u32::try_from(width)?, u32::try_from(height)?);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&image)?;
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests;
