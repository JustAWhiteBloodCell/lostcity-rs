//! One game session, without any I/O: feed it bytes, read its state, call actions, and send what it
//! writes. It never needs a renderer, a clock or a socket of its own, so one thread can run many.

mod actions;
mod decode;
mod entity;
mod event;
mod game;
mod motion;
mod path;
mod prot;
mod script;
mod session;
mod tracker;
mod ui;
mod watched;

pub use entity::{COLOURS as DESIGN_COLOURS, Anims, Appearance, Carried, Chat, Entity, ExactMove, Hit, Motion, Npc, Player, Spotanim, Step, Target};
pub use event::{Event, LoginError, Message, MessageKind, ProtocolError};
pub use actions::{Design, MapClick, Verb};
pub use game::{Blow, Camera, CameraTarget, Friend, Game, GroundItem, Hint, LocChange, LocMotion, MapAnim, PlacedLoc, Projectile, Record, Stat, Welcome};
pub use path::{Goal, Reach, find_route};
pub use prot::REVISION;
pub use session::{Credentials, Failure, Options, Session, Status, Traffic};
pub use tracker::Hands;
pub use ui::{Item, ModelRef, Overrides, Ui};

/// Length of a client cycle. Animation and timed effects count in these.
pub const CYCLE_MS: u64 = 20;
