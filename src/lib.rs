//! natter: a lightweight native Slack desktop client written in Rust.
//!
//! The crate is a library plus a thin binary so the whole client (state, backend, UI) can be
//! tested without a window or a network.

pub mod backend;
pub mod compose;
pub mod config;
pub mod emoji;
pub mod images;
pub mod model;
pub mod mrkdwn;
pub mod notify;
pub mod secrets;
pub mod slack;
pub mod state;
pub mod ui;
