use std::path::PathBuf;
use std::sync::OnceLock;

struct Folders {
    data: PathBuf,
    cache: PathBuf,
}

static FOLDERS: OnceLock<Folders> = OnceLock::new();

/// Set once at start on a platform where `dirs` knows no folders.
pub fn set(data: PathBuf, cache: PathBuf) {
    let _ = FOLDERS.set(Folders { data, cache });
}

fn folders() -> &'static Folders {
    FOLDERS.get_or_init(|| Folders {
        data: dirs::data_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("pawse"),
        cache: dirs::cache_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("pawse"),
    })
}

pub fn data() -> PathBuf {
    folders().data.clone()
}

pub fn cache() -> PathBuf {
    folders().cache.clone()
}
