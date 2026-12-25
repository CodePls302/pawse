//! In place of `similar.rs` on 32-bit phones: the analysis needs more memory than their
//! address space has to spare next to a graphics driver, and nothing can be found without it.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use music_library::{LibraryRepository, SoundGenres};
use serde_json::json;

use crate::commands::{Answer, Args};
use crate::jobs::Jobs;
use crate::library::Library;
use crate::network::Network;
use crate::player::Player;
use crate::prefs::{Preferences, Store};

pub struct Similar;

pub fn heard_genres(_: &Preferences) -> Option<SoundGenres<'static>> {
    None
}

pub fn heard_in_albums(
    _: &dyn LibraryRepository,
    _: &HashMap<i64, Vec<String>>,
    _: Option<i64>,
) -> HashMap<i64, Vec<String>> {
    HashMap::new()
}

impl Similar {
    pub fn new(
        _: Arc<Library>,
        _: Arc<Player>,
        _: Arc<Network>,
        _: Arc<Store>,
        _: Jobs,
        _: &Path,
        _: &Path,
    ) -> Self {
        Self
    }

    pub fn stop(&self) {}

    pub fn run(&self, action: &str, _: &Args) -> Answer {
        Ok(match action {
            "go_on" | "analyse" => json!(false),
            _ => json!({ "supported": false }),
        })
    }
}
