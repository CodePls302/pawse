use std::path::PathBuf;

use gpui::App;
use gpui_component::theme::ThemeRegistry;

fn stage_bundled_themes() -> anyhow::Result<PathBuf> {
    let dir = dirs::data_dir()
        .ok_or_else(|| anyhow::anyhow!("data dir unavailable"))?
        .join("pawse")
        .join("themes");
    std::fs::create_dir_all(&dir)?;
    for (name, body) in look::themes::BUNDLED {
        let path = dir.join(name);
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, body)?;
        std::fs::rename(&tmp, &path)?;
    }
    Ok(dir)
}

/// Write bundled theme JSON files to disk and register them with `ThemeRegistry`.
/// `on_loaded` is called after the initial load completes.
pub fn register_bundled_themes<F: Fn(&mut App) + 'static>(cx: &mut App, on_loaded: F) {
    match stage_bundled_themes() {
        Ok(dir) => {
            if let Err(e) = ThemeRegistry::watch_dir(dir, cx, on_loaded) {
                log::warn!("failed to register bundled themes: {e}");
            }
        }
        Err(e) => log::warn!("failed to stage bundled themes: {e}"),
    }
}
