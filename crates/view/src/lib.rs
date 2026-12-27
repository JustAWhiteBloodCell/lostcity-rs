//! The original client's screen, drawn from a session. A session never depends on this.

mod art;
mod icons;
mod interface;
mod local;
mod panels;
mod special;
mod view;

pub use art::{Art, Missing};
pub use view::{HEIGHT, View, WIDTH};
pub(crate) use local::Local;
