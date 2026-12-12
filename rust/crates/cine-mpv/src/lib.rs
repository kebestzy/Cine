//! libmpv client calls live on a worker; OpenGL calls live on the caller's GL thread.
//!
//! Create the renderer before sending `loadfile`. Call [`Player::shutdown`], make
//! the original GL context current, and drop [`RenderContext`]. Core termination
//! then happens on the worker without joining it on the UI thread.
//!
//! On Windows, [`Player::new_native_window`] instead embeds mpv's D3D11 output
//! in a live host HWND. It does not use [`RenderContext`]. Keep the host alive
//! until the event receiver is drained and closed by the worker after teardown;
//! [`Event::Shutdown`] alone is only a request to begin closing.
#![deny(unsafe_op_in_unsafe_fn)]

mod client;
mod event;
mod ffi;
mod property;
mod render;

pub use client::Player;
pub use event::Event;
pub use render::{GetProcAddress, RenderContext};
