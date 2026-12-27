use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    Game,
    Public,
    /// Public chat by a moderator (1) or administrator (2, 3).
    StaffPublic(u8),
    PrivateFrom,
    StaffPrivateFrom(u8),
    PrivateTo,
    /// A friend logging in or out.
    FriendStatus,
    TradeRequest,
    DuelRequest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub kind: MessageKind,
    /// Empty for messages from the game.
    pub sender: String,
    pub text: String,
}

/// Something that happened since the events were last drained.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    LoggedIn,
    /// The server ended the session.
    LoggedOut,
    /// The surroundings are loaded, so pathfinding and locs work.
    SceneReady,
    /// The server finished a game tick (about every 600 ms) for this player.
    Tick,
    Message(Message),
    /// Experience or level changed, by skill index.
    Stat(u8),
    Varp(u16),
    /// Contents of an inventory component changed.
    Inventory(u16),
    /// Which interfaces are open changed.
    Interfaces,
    /// A dialogue asks for a number.
    CountDialog,
    Sound { id: u16, loops: u8, delay: u16 },
    /// A loc plays an animation once. Tile in world coordinates.
    LocAnim { x: i32, z: i32, shape: u8, angle: u8, anim: u16 },
    Song(Option<u16>),
    Jingle { id: u16, delay: u16 },
}

/// The server's refusal, by response code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoginError(pub u8);

impl LoginError {
    /// Whether trying again shortly can help.
    pub fn is_temporary(self) -> bool {
        matches!(self.0, 1 | 5 | 7 | 8 | 9 | 11 | 13 | 14 | 16 | 21)
    }
}

impl fmt::Display for LoginError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self.0 {
            1 => "the server asked to try again",
            3 => "invalid username or password",
            4 => "account disabled",
            5 => "already logged in",
            6 => "wrong revision or outdated game files",
            7 => "world is full",
            8 => "login server offline",
            9 => "too many connections from this address",
            10 => "bad session id",
            11 => "login server rejected the session",
            12 => "members account needed",
            13 => "could not complete login",
            14 => "server is being updated",
            16 => "login attempts exceeded",
            17 => "standing in a members-only area",
            20 => "invalid login server",
            21 => "only just left another world",
            code => return write!(f, "unknown login response {code}"),
        })
    }
}
impl std::error::Error for LoginError {}

/// A packet that did not make sense. The connection cannot continue after one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolError {
    pub reason: &'static str,
    pub opcode: u8,
    pub size: usize,
    /// The two packets before it, latest first.
    pub previous: [u8; 2],
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} in packet {} ({} bytes) after {:?}", self.reason, self.opcode, self.size, self.previous)
    }
}
impl std::error::Error for ProtocolError {}
