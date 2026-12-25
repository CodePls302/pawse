#![doc = include_str!("doc.md")]

mod accounts;
mod app;
mod art;
mod casting;
mod chords;
mod commands;
mod events;
mod exact;
mod jni;
mod jobs;
mod library;
mod mesh;
mod network;
mod online_commands;
mod player;
mod prefs;
// Radio and mixes, see `similar_none.rs`.
#[cfg_attr(target_pointer_width = "32", expect(dead_code))]
mod queue;
mod relay;
mod resample;
mod rows;
mod scrobble_commands;
#[cfg(test)]
mod server_tests;
#[cfg_attr(target_pointer_width = "32", path = "similar_none.rs")]
mod similar;
mod stream;
mod timeline;
mod timer;
mod updates;
mod visual;
mod web_remote;
