//! md-view: a read-only desktop viewer for Markdown, Mermaid, CSV, SVG and images.
//! Rust port of py-md-view.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unimplemented,
        clippy::todo,
        clippy::unreachable
    )
)]

pub mod assets;
pub mod association;
pub mod bridge;
pub mod cache;
pub mod cli;
pub mod config;
pub mod documents;
pub mod host;
pub mod html;
pub mod icon;
pub mod instance;
pub mod links;
pub mod markdown_render;
pub mod page;
pub mod security;
pub mod sidebar;
pub mod tabs;
pub mod viewer;
pub mod watcher;
pub mod window;
