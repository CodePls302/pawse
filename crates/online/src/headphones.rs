//! AutoEq profiles, kept once fetched.

use std::io;
use std::path::{Path, PathBuf};

use autoeq::{Client, Entry};
use equalizer::Band;

const CACHE_FOLDER: &str = "autoeq";
const SOURCE_ORDER: [&str; 2] = ["oratory1990", "crinacle"];

pub fn cache_file(entry: &Entry) -> Option<PathBuf> {
    Some(
        crate::paths::cache()
            .join(CACHE_FOLDER)
            .join(entry.cache_name()?),
    )
}

pub fn load_profile(
    client: &Client,
    entry: &Entry,
    cached: Option<&Path>,
) -> Result<Vec<Band>, String> {
    let hit = cached
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| equalizer::parse(&text).ok());
    if let Some(bands) = hit {
        return Ok(bands);
    }
    let text = client.parametric_eq(entry).map_err(|e| e.to_string())?;
    let bands = equalizer::parse(&text).map_err(|e| e.to_string())?;
    if let Some(file) = cached
        && let Err(e) = store(file, &text)
    {
        log::warn!("equalizer: AutoEq cache {}: {e}", file.display());
    }
    Ok(bands)
}

fn store(file: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, file)
}

/// Lower is better: the measurements AutoEq itself recommends come first.
pub fn rank(source: &str) -> usize {
    SOURCE_ORDER
        .iter()
        .position(|preferred| *preferred == source)
        .unwrap_or(SOURCE_ORDER.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cached_profile_is_read_without_the_network() {
        let folder =
            std::env::temp_dir().join(format!("pawse-autoeq-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let entry = autoeq::parse_index("- [HD 600](./a/b/HD%20600) by a").remove(0);
        let file = folder.join(entry.cache_name().unwrap());
        store(&file, "Filter 1: ON PK Fc 1000 Hz Gain 3.0 dB Q 1.00\n").unwrap();
        let bands = load_profile(&Client::new(), &entry, Some(&file)).unwrap();
        assert_eq!(bands.len(), 1);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
