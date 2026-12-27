use std::collections::HashMap;

/// An item stack in an inventory slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Item {
    pub id: u16,
    pub count: i32,
}

/// A model that the server put in an interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelRef {
    None,
    Model(u16),
    NpcHead(u16),
    /// The player's own head, as it looked at the time.
    OwnHead,
    Object { id: u16, zoom: i32 },
}

/// What the server changed about one component. `None` keeps the original.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Overrides {
    pub text: Option<Box<str>>,
    pub hide: Option<bool>,
    pub colour: Option<i32>,
    pub model: Option<ModelRef>,
    pub anim: Option<i32>,
    pub position: Option<(i32, i32)>,
    pub scroll: Option<i32>,
}

/// Open interfaces and everything the server changed in them.
#[derive(Debug, Clone)]
pub struct Ui {
    pub main: Option<u16>,
    pub side: Option<u16>,
    pub chat: Option<u16>,
    pub overlay: Option<u16>,
    pub tutorial: Option<u16>,
    /// Interface per side tab.
    pub tabs: [Option<u16>; 15],
    pub active_tab: u8,
    pub flashing_tab: Option<u8>,
    /// Whether a "click here to continue" was already answered.
    pub resumed: bool,
    pub count_dialog: bool,
    /// The latest game message while a tutorial interface is open. It covers the chat area until
    /// it is dismissed.
    pub tutorial_message: Option<Box<str>>,
    pub overrides: HashMap<u16, Overrides>,
    pub inventories: HashMap<u16, Box<[Option<Item>]>>,
}

impl Default for Ui {
    fn default() -> Self {
        Ui {
            main: None,
            side: None,
            chat: None,
            overlay: None,
            tutorial: None,
            tabs: [None; 15],
            active_tab: 3,
            flashing_tab: None,
            resumed: false,
            count_dialog: false,
            tutorial_message: None,
            overrides: HashMap::new(),
            inventories: HashMap::new(),
        }
    }
}

impl Ui {
    /// Slots of an inventory component; empty if the server never sent it.
    pub fn inventory(&self, component: u16) -> &[Option<Item>] {
        self.inventories.get(&component).map_or(&[], |i| i)
    }

    pub(crate) fn entry(&mut self, component: i32) -> &mut Overrides {
        self.overrides.entry(component as u16).or_default()
    }

    /// Opens a set of modals, closing whatever was open in the other places.
    pub(crate) fn open(&mut self, main: Option<u16>, side: Option<u16>, chat: Option<u16>) {
        (self.main, self.side, self.chat) = (main, side, chat);
        self.resumed = false;
    }
}
