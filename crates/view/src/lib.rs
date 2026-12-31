//! The original client's screen, drawn from a session. A session never depends on this.

mod art;
mod camera;
mod debug;
mod icons;
mod input;
mod interface;
mod local;
mod menu;
mod overlays;
mod panels;
mod special;
mod stage;
mod title;
mod view;

pub use art::{Art, Missing};
pub use debug::Request;
pub use input::{Button, Key};
pub use panels::setting;
pub use title::{Form, Title, starting};
pub use view::{HEIGHT, View, WIDTH, noise};
pub(crate) use local::Local;
