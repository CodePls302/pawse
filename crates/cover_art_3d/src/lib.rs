#![doc = include_str!("doc.md")]

pub mod beat;
mod geometry;
#[cfg(feature = "offscreen")]
mod gpu;
pub mod layout;
mod math;
mod mesh;
pub mod physics;
#[cfg(feature = "offscreen")]
mod renderer;
pub mod scene;
#[cfg(feature = "offscreen")]
mod shade;
#[cfg(feature = "offscreen")]
mod software;
mod texture;

pub use app_core::settings::CoverArt3DStyle;
pub use geometry::Mesh;
pub use mesh::build as model;
#[cfg(feature = "offscreen")]
pub use renderer::{Art3DRenderer, Warmup};
pub use texture::{CoverTexture, MipLevel};
