use std::path::PathBuf;

pub use app_core::eq_profiles::*;

pub fn folder() -> Option<PathBuf> {
    dirs::data_dir().map(|dir| dir.join("pawse").join("equalizer"))
}
