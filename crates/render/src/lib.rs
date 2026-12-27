//! A software renderer that reproduces the original client pixel for pixel.
//!
//! Decoded data is immutable and shared; nothing in this crate is global or mutable behind the scenes.

#![allow(clippy::too_many_arguments)]

#[cfg(test)]
extern crate self as lc_render;

mod anim;
mod assets;
mod build;
mod canvas;
mod draw;
mod flames;
mod font;
mod ground;
mod map;
mod mobile;
mod model;
mod occlude;
mod palette;
mod raster;
mod renderer;
mod replay;
mod sprite;
mod tables;
mod terrain;
#[cfg(test)]
mod tests;
mod walk;
mod world;

pub use anim::AnimFrame;
pub use assets::{Figure, Outfit, RenderAssets};
pub use build::{load_locs, missing_models};
pub use canvas::{Canvas, Clip};
pub use flames::{FLAMES, Flames};
pub use font::{Font, Wave};
pub use mobile::{Body, BodySpot, CarriedLoc, Look, Mobile, MobileKind, Motion};
pub use model::{Bounds, Model};
pub use occlude::Visibility;
pub use palette::{Palette, TextureSet};
pub use raster::{Pen, Raster, TexturePlane, Triangle};
pub use renderer::{ObjectView, Renderer, View};
pub use sprite::{Frame, IndexedSprite, Sprite};
pub use tables::{cos, sin};
pub use terrain::{Grid, Relief, Terrain, read_locs};
pub use world::{Build, World};
