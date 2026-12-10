//! Quiet's own hosted sync (docs/design/cloud-sync.md). A top-level folder
//! syncs with one library in the account; the library is content-addressed
//! objects ([`object`]) behind a head the service moves only by
//! compare-and-swap ([`api`]). [`QuietCloud`] is that library as a
//! [`SyncRemote`](super::SyncRemote), so [`engine::sync`](super::engine::sync)
//! merges and pushes exactly as it does with GitHub. [`FakeCloud`] is the
//! service in memory, for tests and for building on before it is deployed.
//!
//! The runtime and the interface meet at [`status::CloudStatus`]; conflicts
//! found here are kept as [`conflict`] records. On the desktop, [`local`] is
//! what the app's runtime and `quiet sync` share (the session, the links, one
//! sync of a folder), [`signin`] the browser sign-in and [`live`] the feed;
//! the web client's sync worker (`crates/web-sync`) runs the same [`local`]
//! sync on a folder kept in memory, with the browser's HTTP and WebSocket.
//!
//! The same client syncs with a server someone deployed on their own Cloudflare
//! account (cloud-self-host.md): [`local::Connection`] and [`local::connect`]
//! pair with it, [`deploy`] puts it there.

pub mod api;
mod client;
pub mod conflict;
#[cfg(not(target_family = "wasm"))]
pub mod deploy;
pub mod e2ee;
mod fake;
#[cfg(not(target_family = "wasm"))]
pub mod history;
#[cfg(not(target_family = "wasm"))]
pub mod live;
pub mod local;
pub mod object;
#[cfg(not(target_family = "wasm"))]
pub mod signin;
pub mod status;

pub use client::{Ahead, QuietCloud, Session, now};
pub use fake::FakeCloud;
pub use object::Kind;

#[cfg(test)]
mod tests;
