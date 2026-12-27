//! What a player has going on at the screen that the server knows nothing about.

use crate::menu::Menu;
use lc_client::Design;
use std::collections::HashMap;

/// Parts of the screen that interfaces open in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Area {
    Game,
    Side,
    Chat,
}

/// An inventory slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Slot {
    pub component: u16,
    pub slot: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Drag {
    pub from: Slot,
    pub area: Area,
    /// Where the mouse took hold, which follows a layer that scrolls along.
    pub grab: (i32, i32),
    pub cycles: i32,
    /// Moved far enough not to be a click.
    pub moved: bool,
}

/// What the next click is for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Aim {
    #[default]
    None,
    Item { slot: Slot, id: u16, name: String },
    Spell { component: u16, mask: u16, prompt: String },
}

impl Aim {
    pub fn is_spell(&self) -> bool {
        matches!(self, Aim::Spell { .. })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Frame {
    pub index: i32,
    pub cycle: i32,
}

/// What a name or message being typed is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Purpose {
    AddFriend,
    RemoveFriend,
    Message(String),
    AddIgnore,
    RemoveIgnore,
}

/// A question in the chat area that the player is typing an answer to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Prompt {
    pub purpose: Purpose,
    pub question: String,
    pub typed: String,
}

/// Shows where the player clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cross {
    pub at: (i32, i32),
    pub used: bool,
    pub start: i64,
}

pub(crate) struct Local {
    /// Number of the world played on, counted from 10 as the friend list does.
    pub world: u8,
    pub mouse: (i32, i32),
    /// The component under the mouse, per [`Area`].
    pub over: [Option<u16>; 3],
    pub drag: Option<Drag>,
    pub cross: Option<Cross>,
    /// A slot that was just clicked, and for how many more cycles it shows that.
    pub pressed: Option<(Slot, i32)>,
    pub aim: Aim,
    pub menu: Option<Menu>,
    /// Animated models in open interfaces.
    pub frames: HashMap<u16, Frame>,
    pub design: Option<Design>,
    /// The line of public chat being typed.
    pub typed: String,
    pub prompt: Option<Prompt>,
    /// The amount being typed, while the server asks for one.
    pub count: String,
    pub report_name: String,
    pub report_mute: bool,
}

impl Default for Local {
    fn default() -> Self {
        Local {
            world: 10,
            mouse: (0, 0),
            over: [None; 3],
            drag: None,
            cross: None,
            pressed: None,
            aim: Aim::None,
            menu: None,
            frames: HashMap::new(),
            design: None,
            typed: String::new(),
            prompt: None,
            count: String::new(),
            report_name: String::new(),
            report_mute: false,
        }
    }
}
