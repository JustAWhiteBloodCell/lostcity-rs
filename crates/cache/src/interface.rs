//! Interface components. Only their initial state lives here; sessions keep what the server changes.

use crate::CacheError;
use lc_io::{JagFile, Reader};

type Text = Box<str>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    None,
    Ok,
    Target,
    Close,
    Toggle,
    Select,
    Continue,
}

#[derive(Debug, Clone, Copy)]
pub struct Child {
    pub id: u16,
    pub x: i16,
    pub y: i16,
}

/// A sprite reference such as `staticons,4`.
#[derive(Debug, Clone)]
pub struct Graphic {
    pub name: Text,
    pub index: usize,
}

/// What an empty inventory slot shows, and where.
#[derive(Debug, Clone)]
pub struct SlotGraphic {
    pub slot: u8,
    pub x: i32,
    pub y: i32,
    pub graphic: Option<Graphic>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Font {
    pub id: u8,
    pub centre: bool,
    pub shadow: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Colours {
    pub normal: i32,
    pub active: i32,
    pub over: i32,
    pub active_over: i32,
}

#[derive(Debug, Clone)]
pub enum Kind {
    Layer { scroll_height: i32, hide: bool, children: Box<[Child]> },
    Unused,
    Inv { swap: bool, ops: bool, usable: bool, replace: bool, margin: (i32, i32), backgrounds: Box<[SlotGraphic]> },
    Rect { fill: bool, colours: Colours },
    Text { font: Font, text: Text, active_text: Text, colours: Colours },
    Graphic { normal: Option<Graphic>, active: Option<Graphic> },
    Model { model: i32, active_model: i32, anim: i32, active_anim: i32, zoom: i32, xan: i32, yan: i32 },
    InvText { font: Font, colour: i32, margin: (i32, i32), ops: bool },
}

/// How a component derives a value from session state, and what it compares it with.
#[derive(Debug, Clone, Copy)]
pub struct Condition {
    pub comparator: u8,
    pub operand: u16,
}

#[derive(Debug, Clone)]
pub struct Component {
    /// The root layer this component belongs to.
    pub layer: u16,
    pub kind: Kind,
    pub button: Button,
    pub clientcode: u16,
    pub width: i32,
    pub height: i32,
    pub trans: i32,
    pub over_layer: i32,
    pub conditions: Box<[Condition]>,
    pub scripts: Box<[Box<[u16]>]>,
    /// Item options, for inventories.
    pub iop: [Option<Text>; 5],
    pub target_verb: Text,
    pub target_base: Text,
    pub target_mask: u16,
    pub button_text: Text,
}

impl Component {
    /// Number of item slots, zero unless this is an inventory.
    pub fn slots(&self) -> usize {
        match self.kind {
            Kind::Inv { .. } | Kind::InvText { .. } => (self.width * self.height) as usize,
            _ => 0,
        }
    }

    pub fn children(&self) -> &[Child] {
        match &self.kind {
            Kind::Layer { children, .. } => children,
            _ => &[],
        }
    }

    /// The varp a toggle or select button changes, if any.
    pub fn button_varp(&self) -> Option<u16> {
        match self.scripts.first().map(|s| &**s) {
            Some([5, varp, ..]) => Some(*varp),
            _ => None,
        }
    }
}

fn graphic(r: &mut Reader) -> Option<Graphic> {
    let s = r.gstr();
    let (name, index) = s.rsplit_once(',')?;
    Some(Graphic { name: name.into(), index: index.trim().parse().ok()? })
}

/// An id stored in one or two bytes, where a zero first byte means "none".
fn short_id(r: &mut Reader) -> i32 {
    match r.g1() {
        0 => -1,
        high => ((high - 1) << 8) + r.g1(),
    }
}

fn options(r: &mut Reader) -> [Option<Text>; 5] {
    std::array::from_fn(|_| Some(r.gstr()).filter(|s| !s.is_empty()).map(Into::into))
}

fn font(r: &mut Reader) -> Font {
    Font { centre: r.g1() == 1, id: r.g1() as u8, shadow: r.g1() == 1 }
}

fn colours(r: &mut Reader) -> Colours {
    Colours { normal: r.g4(), active: r.g4(), over: r.g4(), active_over: r.g4() }
}

fn component(r: &mut Reader, layer: u16, id: usize) -> Result<Component, CacheError> {
    let kind = r.g1();
    let button = match r.g1() {
        1 => Button::Ok,
        2 => Button::Target,
        3 => Button::Close,
        4 => Button::Toggle,
        5 => Button::Select,
        6 => Button::Continue,
        _ => Button::None,
    };
    let clientcode = r.g2() as u16;
    let (width, height) = (r.g2(), r.g2());
    let trans = r.g1b();
    let over_layer = short_id(r);
    let conditions = (0..r.g1()).map(|_| Condition { comparator: r.g1() as u8, operand: r.g2() as u16 }).collect();
    let scripts = (0..r.g1()).map(|_| (0..r.g2()).map(|_| r.g2() as u16).collect()).collect();

    let mut iop = Default::default();
    let kind = match kind {
        0 => Kind::Layer {
            scroll_height: r.g2(),
            hide: r.g1() == 1,
            children: (0..r.g2()).map(|_| Child { id: r.g2() as u16, x: r.g2b() as i16, y: r.g2b() as i16 }).collect(),
        },
        1 => {
            r.skip(3);
            font(r);
            r.g4();
            Kind::Unused
        }
        2 => {
            let (swap, ops, usable, replace) = (r.g1() == 1, r.g1() == 1, r.g1() == 1, r.g1() == 1);
            let margin = (r.g1(), r.g1());
            let backgrounds = (0..20)
                .filter_map(|slot| if r.g1() == 1 { Some(SlotGraphic { slot, x: r.g2b(), y: r.g2b(), graphic: graphic(r) }) } else { None })
                .collect();
            iop = options(r);
            Kind::Inv { swap, ops, usable, replace, margin, backgrounds }
        }
        3 => Kind::Rect { fill: r.g1() == 1, colours: colours(r) },
        4 => Kind::Text { font: font(r), text: r.gstr().into(), active_text: r.gstr().into(), colours: colours(r) },
        5 => Kind::Graphic { normal: graphic(r), active: graphic(r) },
        6 => Kind::Model {
            model: short_id(r),
            active_model: short_id(r),
            anim: short_id(r),
            active_anim: short_id(r),
            zoom: r.g2(),
            xan: r.g2(),
            yan: r.g2(),
        },
        7 => {
            let kind = Kind::InvText { font: font(r), colour: r.g4(), margin: (r.g2b(), r.g2b()), ops: r.g1() == 1 };
            iop = options(r);
            kind
        }
        code => return Err(CacheError::UnknownCode { file: "interface data", id, code }),
    };

    let (mut target_verb, mut target_base, mut target_mask) = (Text::default(), Text::default(), 0);
    if button == Button::Target || matches!(kind, Kind::Inv { .. }) {
        target_verb = r.gstr().into();
        target_base = r.gstr().into();
        target_mask = r.g2() as u16;
    }
    let default = match button {
        Button::Ok => Some("Ok"),
        Button::Toggle | Button::Select => Some("Select"),
        Button::Continue => Some("Continue"),
        _ => None,
    };
    let button_text = default.map_or_else(Text::default, |default| {
        let s = r.gstr();
        if s.is_empty() { default.into() } else { s.into() }
    });
    Ok(Component {
        layer, kind, button, clientcode, width, height, trans, over_layer, conditions, scripts, iop,
        target_verb, target_base, target_mask, button_text,
    })
}

/// Every component, indexed by id. Unused ids are `None`.
pub struct Interfaces(Vec<Option<Component>>);

impl Interfaces {
    pub fn load(archive: &JagFile) -> Result<Self, CacheError> {
        let data = archive.read("data")?;
        let mut r = Reader::new(&data);
        let mut list: Vec<Option<Component>> = Vec::new();
        list.resize_with(r.g2() as usize, || None);
        let mut layer = 0;
        while r.remaining() > 0 {
            let mut id = r.g2();
            if id == 0xffff {
                layer = r.g2() as u16;
                id = r.g2();
            }
            let com = component(&mut r, layer, id as usize)?;
            *list.get_mut(id as usize).ok_or(CacheError::Truncated("interface data"))? = Some(com);
        }
        if r.overrun() { Err(CacheError::Truncated("interface data")) } else { Ok(Interfaces(list)) }
    }

    pub fn get(&self, id: impl TryInto<usize>) -> Option<&Component> {
        self.0.get(id.try_into().ok()?)?.as_ref()
    }

    pub fn iter(&self) -> impl Iterator<Item = (u16, &Component)> {
        self.0.iter().enumerate().filter_map(|(id, c)| Some((id as u16, c.as_ref()?)))
    }

    /// The root layer of the first component with this client code.
    pub fn layer_with_code(&self, clientcode: u16) -> Option<u16> {
        self.iter().find(|(_, c)| c.clientcode == clientcode).map(|(_, c)| c.layer)
    }
}
