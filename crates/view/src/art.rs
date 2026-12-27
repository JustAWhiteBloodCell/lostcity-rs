//! The pictures and fonts of the user interface. Immutable, so one copy serves every view.

use lc_cache::interface::{Graphic, Interfaces, Kind};
use lc_io::JagFile;
use lc_render::{Font, IndexedSprite, Palette, Sprite, TextureSet};
use std::{
    collections::HashMap,
    fmt,
    ops::Range,
    sync::{Arc, OnceLock},
};

/// A picture that every version of the game has is not there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing(pub String);

impl fmt::Display for Missing {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "the game files have no usable {}", self.0)
    }
}
impl std::error::Error for Missing {}

/// The stone behind the selected tab, with where it goes on the strip.
pub(crate) struct Stone {
    pub sprite: IndexedSprite,
    pub x: i32,
    pub y: i32,
}

pub struct Art {
    /// Plain 11 and 12, bold 12 and quill 8, which is how interfaces number them.
    pub(crate) fonts: [Font; 4],
    /// Pieces of the border, with their places on the screen.
    pub(crate) border: Vec<(Sprite, i32, i32)>,
    pub(crate) side_back: IndexedSprite,
    pub(crate) chat_back: IndexedSprite,
    pub(crate) map_back: IndexedSprite,
    pub(crate) modes_back: IndexedSprite,
    pub(crate) top_tabs: IndexedSprite,
    pub(crate) bottom_tabs: IndexedSprite,
    /// By tab.
    pub(crate) stones: Vec<Stone>,
    pub(crate) tab_icons: Vec<IndexedSprite>,
    pub(crate) scroll_arrows: [IndexedSprite; 2],
    pub(crate) staff_icons: [IndexedSprite; 2],
    pub(crate) compass: Sprite,
    /// Points to a hint beyond the edge of the map.
    pub(crate) map_edge: Sprite,
    pub(crate) map_markers: [Sprite; 2],
    /// Items, NPCs, players and friends.
    pub(crate) map_dots: [Sprite; 4],
    pub(crate) map_functions: Vec<Sprite>,
    pub(crate) map_scenes: Vec<IndexedSprite>,
    pub(crate) hit_marks: Vec<Sprite>,
    pub(crate) head_icons: Vec<Sprite>,
    pub(crate) crosses: Vec<Sprite>,
    /// The round holes that the compass and the map show through, as (start, length) per row.
    pub(crate) compass_rows: Vec<(i32, i32)>,
    pub(crate) map_rows: Vec<(i32, i32)>,
    graphics: Vec<Sprite>,
    /// Normal and active picture of a component.
    pictures: HashMap<u16, [Option<usize>; 2]>,
    /// Pictures of empty inventory slots.
    slots: HashMap<(u16, u8), usize>,
    textures: Arc<TextureSet>,
    palettes: [OnceLock<Arc<Palette>>; 4],
}

/// Everything in a group, up to the first number that is not there.
fn all<T>(load: impl Fn(usize) -> Option<T>) -> Vec<T> {
    (0..100).map_while(load).collect()
}

impl Art {
    /// From the `title`, `media` and `textures` archives.
    pub fn load(title: &JagFile, media: &JagFile, textures: &JagFile, interfaces: &Interfaces) -> Result<Self, Missing> {
        let missing = |name: &str| Missing(name.to_owned());
        let font = |name, quill| Font::load(title, name, quill).ok_or_else(|| missing(name));
        let sprite = |name: &str, n| Sprite::load(media, name, n).ok_or_else(|| missing(name));
        let indexed = |name: &str, n| IndexedSprite::load(media, name, n).ok_or_else(|| missing(name));

        let border = [
            ("backleft1", 0, 4),
            ("backleft2", 0, 357),
            ("backright1", 722, 4),
            ("backright2", 743, 205),
            ("backtop1", 0, 0),
            ("backvmid1", 516, 4),
            ("backvmid2", 516, 205),
            ("backvmid3", 496, 357),
            ("backhmid2", 0, 338),
        ];
        let stone = |name, x, y, hflip, vflip| {
            let mut sprite = indexed(name, 0)?;
            if hflip {
                sprite.hflip();
            }
            if vflip {
                sprite.vflip();
            }
            Ok(Stone { sprite, x, y })
        };
        let map_back = indexed("mapback", 0)?;
        let mut map_edge = sprite("mapedge", 0)?;
        map_edge.trim();

        let mut art = Art {
            fonts: [font("p11_full", false)?, font("p12_full", false)?, font("b12_full", false)?, font("q8_full", true)?],
            border: border.into_iter().map(|(name, x, y)| Ok((sprite(name, 0)?, x, y))).collect::<Result<_, _>>()?,
            side_back: indexed("invback", 0)?,
            chat_back: indexed("chatback", 0)?,
            modes_back: indexed("backbase1", 0)?,
            top_tabs: indexed("backhmid1", 0)?,
            bottom_tabs: indexed("backbase2", 0)?,
            stones: vec![
                stone("redstone1", 22, 10, false, false)?,
                stone("redstone2", 54, 8, false, false)?,
                stone("redstone2", 82, 8, false, false)?,
                stone("redstone3", 110, 8, false, false)?,
                stone("redstone2", 153, 8, true, false)?,
                stone("redstone2", 181, 8, true, false)?,
                stone("redstone1", 209, 9, true, false)?,
                stone("redstone1", 42, 0, false, true)?,
                stone("redstone2", 74, 0, false, true)?,
                stone("redstone2", 102, 0, false, true)?,
                stone("redstone3", 130, 1, false, true)?,
                stone("redstone2", 173, 0, true, true)?,
                stone("redstone2", 201, 0, true, true)?,
                stone("redstone1", 229, 0, true, true)?,
            ],
            tab_icons: (0..13).map(|n| indexed("sideicons", n)).collect::<Result<_, _>>()?,
            scroll_arrows: [indexed("scrollbar", 0)?, indexed("scrollbar", 1)?],
            staff_icons: [indexed("mod_icons", 0)?, indexed("mod_icons", 1)?],
            compass: sprite("compass", 0)?,
            map_edge,
            map_markers: [sprite("mapmarker", 0)?, sprite("mapmarker", 1)?],
            map_dots: [sprite("mapdots", 0)?, sprite("mapdots", 1)?, sprite("mapdots", 2)?, sprite("mapdots", 3)?],
            map_functions: all(|n| Sprite::load(media, "mapfunction", n)),
            map_scenes: all(|n| IndexedSprite::load(media, "mapscene", n)),
            hit_marks: all(|n| Sprite::load(media, "hitmarks", n)),
            head_icons: all(|n| Sprite::load(media, "headicons", n)),
            crosses: all(|n| Sprite::load(media, "cross", n)),
            compass_rows: holes(&map_back, 0..34, 0..33, |_, _| true),
            map_rows: holes(&map_back, 25..172, 5..156, |x, y| x > 34 || y > 34),
            map_back,
            graphics: Vec::new(),
            pictures: HashMap::new(),
            slots: HashMap::new(),
            textures: Arc::new(TextureSet::load(textures)),
            palettes: Default::default(),
        };
        art.load_graphics(media, interfaces);
        Ok(art)
    }

    /// Loads every picture that components refer to, once.
    fn load_graphics<'a>(&mut self, media: &JagFile, interfaces: &'a Interfaces) {
        let graphics = &mut self.graphics;
        let mut known: HashMap<(&'a str, usize), Option<usize>> = HashMap::new();
        let mut find = |g: &'a Option<Graphic>| {
            let g = g.as_ref()?;
            *known.entry((&g.name, g.index)).or_insert_with(|| {
                graphics.push(Sprite::load(media, &g.name, g.index)?);
                Some(graphics.len() - 1)
            })
        };
        for (id, c) in interfaces.iter() {
            match &c.kind {
                Kind::Graphic { normal, active } => {
                    self.pictures.insert(id, [find(normal), find(active)]);
                }
                Kind::Inv { backgrounds, .. } => {
                    self.slots.extend(backgrounds.iter().filter_map(|s| Some(((id, s.slot), find(&s.graphic)?))));
                }
                _ => {}
            }
        }
    }

    pub(crate) fn picture(&self, component: u16, active: bool) -> Option<&Sprite> {
        self.graphics.get(self.pictures.get(&component)?[active as usize]?)
    }

    pub(crate) fn empty_slot(&self, component: u16, slot: u8) -> Option<&Sprite> {
        self.graphics.get(*self.slots.get(&(component, slot))?)
    }

    /// Colours at one of the brightness settings, from 1 (dark) to 4 (very bright).
    pub fn palette(&self, setting: i32) -> &Arc<Palette> {
        let i = if (1..=4).contains(&setting) { setting as usize - 1 } else { 1 };
        self.palettes[i].get_or_init(|| Arc::new(Palette::new(self.textures.clone(), [0.9, 0.8, 0.7, 0.6][i], false)))
    }
}

/// The transparent part of each row of a picture, relative to the left of `columns`.
fn holes(image: &IndexedSprite, columns: Range<i32>, rows: Range<i32>, counts: impl Fn(i32, i32) -> bool) -> Vec<(i32, i32)> {
    let open = |x: i32, y: i32| counts(x, y) && image.pixels.get((x + y * image.frame.width as i32) as usize) == Some(&0);
    rows.map(|y| {
        let Some(left) = columns.clone().find(|&x| open(x, y)) else { return (0, 0) };
        // A row that is open up to the last column counts as closed, as in the original.
        let right = (left..columns.end).find(|&x| !open(x, y)).unwrap_or(left);
        (left - columns.start, right - left)
    })
    .collect()
}
