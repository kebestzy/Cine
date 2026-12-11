//! libmpv client calls live on a worker; OpenGL calls live on the caller's GL thread.
//!
//! Create the renderer before sending `loadfile`. Call [`Player::shutdown`], make
//! the original GL context current, and drop [`RenderContext`]. Core termination
//! then happens on the worker without joining it on the UI thread.
#![deny(unsafe_op_in_unsafe_fn)]

mod client;
mod event;
mod ffi;
mod property;
mod render;

pub use client::Player;
pub use event::Event;
pub use render::{GetProcAddress, RenderContext};
