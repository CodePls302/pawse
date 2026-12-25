//! Download and verification of the YourMT3+ ONNX graphs.
//!
//! Both files are fetched once into `<models_dir>/yourmt3-plus/`, streamed to a
//! `.partial` file, SHA-256 checked, then renamed into place, so a cancelled or
//! corrupt download never leaves a file that looks complete.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::TranscribeError;

pub struct ModelSpec<'a> {
    pub url: &'a str,
    pub file_name: &'a str,
    pub size: u64,
    pub sha256: &'a str,
}

/// Unofficial ONNX export of YourMT3+ YPTF.MoE+Multi (noPS), Apache-2.0 weights.
pub const ENCODER: ModelSpec<'static> = ModelSpec {
    url: "https://huggingface.co/ONLY4DarkKnight/YourMT3-plus-onnx/resolve/main/encoder.onnx",
    file_name: "encoder.onnx",
    size: 97_415_964,
    sha256: "c1bd9de8bb59e6320b6eaec51ae730ac22636024efd17c6329670bb82cddb307",
};

pub const DECODER: ModelSpec<'static> = ModelSpec {
    url: "https://huggingface.co/ONLY4DarkKnight/YourMT3-plus-onnx/resolve/main/decoder_step.onnx",
    file_name: "decoder_step.onnx",
    size: 92_788_188,
    sha256: "cf03a33ffaaa54402b712df8637b2de0d03fb82600628edf958e1ae8ee5cb3f6",
};

pub const FILES: [ModelSpec<'static>; 2] = [ENCODER, DECODER];

/// Bytes downloaded on first use (~190 MB).
pub const TOTAL_DOWNLOAD_BYTES: u64 = ENCODER.size + DECODER.size;

/// Sub-directory of the app's model cache holding the two graphs.
pub const MODEL_SUBDIR: &str = "yourmt3-plus";

/// Overrides the model directory (a folder holding `encoder.onnx` and
/// `decoder_step.onnx`), e.g. for tests or an offline copy.
pub const MODEL_DIR_ENV: &str = "PAWSE_TRANSCRIPTION_MODEL_DIR";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// Caps the whole transfer, not only the headers: ureq checks the body against it too.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// Armed again on every read.
const STALL_TIMEOUT: Duration = Duration::from_secs(60);

static DOWNLOADING: Mutex<()> = Mutex::new(());

/// Where the graphs live for an app model cache at `models_root`:
/// `$PAWSE_TRANSCRIPTION_MODEL_DIR` if set, else `<models_root>/yourmt3-plus`.
pub fn model_dir(models_root: &Path) -> PathBuf {
    match std::env::var_os(MODEL_DIR_ENV) {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => models_root.join(MODEL_SUBDIR),
    }
}

/// Paths of the two verified graphs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPaths {
    pub encoder: PathBuf,
    pub decoder: PathBuf,
}

impl ModelPaths {
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            encoder: dir.join(ENCODER.file_name),
            decoder: dir.join(DECODER.file_name),
        }
    }
}

fn present(dir: &Path, spec: &ModelSpec) -> bool {
    std::fs::metadata(dir.join(spec.file_name)).is_ok_and(|m| m.is_file() && m.len() == spec.size)
}

/// Both graphs are in `dir` at their published sizes (no download needed).
pub fn models_cached(dir: &Path) -> bool {
    FILES.iter().all(|spec| present(dir, spec))
}

/// Bytes still to download into `dir`.
pub fn bytes_missing(dir: &Path) -> u64 {
    FILES
        .iter()
        .filter(|spec| !present(dir, spec))
        .map(|spec| spec.size)
        .sum()
}

/// Make sure both graphs are in `dir`, downloading what is missing.
/// `progress(done, total)` reports bytes across both files, counting cached ones
/// as done. `cancelled` is polled between network reads.
pub fn ensure(
    dir: &Path,
    progress: &dyn Fn(u64, u64),
    cancelled: &dyn Fn() -> bool,
) -> Result<ModelPaths, TranscribeError> {
    ensure_specs(dir, &FILES, progress, cancelled)?;
    Ok(ModelPaths::in_dir(dir))
}

/// Remove any graph in `dir` whose SHA-256 is wrong (size checks alone pass a
/// same-length corrupt file). Returns whether anything was removed.
pub fn discard_if_corrupt(dir: &Path) -> Result<bool, TranscribeError> {
    let mut removed = false;
    for spec in &FILES {
        removed |= discard_if_corrupt_spec(dir, spec)?;
    }
    Ok(removed)
}

fn discard_if_corrupt_spec(dir: &Path, spec: &ModelSpec) -> Result<bool, TranscribeError> {
    let path = dir.join(spec.file_name);
    let mut file = match File::open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut hasher)?;
    if format!("{:x}", hasher.finalize()).eq_ignore_ascii_case(spec.sha256) {
        return Ok(false);
    }
    log::warn!("transcription: discarding corrupt {}", path.display());
    std::fs::remove_file(&path)?;
    Ok(true)
}

fn ensure_specs(
    dir: &Path,
    specs: &[ModelSpec],
    progress: &dyn Fn(u64, u64),
    cancelled: &dyn Fn() -> bool,
) -> Result<(), TranscribeError> {
    let _one_at_a_time = DOWNLOADING.lock().unwrap_or_else(PoisonError::into_inner);
    let total: u64 = specs.iter().map(|s| s.size).sum();
    let mut done: u64 = specs
        .iter()
        .filter(|s| present(dir, s))
        .map(|s| s.size)
        .sum();
    progress(done, total);
    for spec in specs {
        if present(dir, spec) {
            continue;
        }
        if cancelled() {
            return Err(TranscribeError::Cancelled);
        }
        std::fs::create_dir_all(dir)?;
        let partial = dir.join(format!("{}.partial", spec.file_name));
        log::info!("transcription: downloading {}", spec.url);
        let base = done;
        let fetched = download(spec, &partial, &|n| progress(base + n, total), cancelled);
        let digest = match fetched {
            Ok(digest) => digest,
            Err(e) => {
                let _ = std::fs::remove_file(&partial);
                return Err(e);
            }
        };
        if !digest.eq_ignore_ascii_case(spec.sha256) {
            let _ = std::fs::remove_file(&partial);
            log::warn!(
                "transcription: {} has SHA-256 {digest}, expected {}",
                spec.file_name,
                spec.sha256
            );
            return Err(TranscribeError::Checksum);
        }
        std::fs::rename(&partial, dir.join(spec.file_name))?;
        done += spec.size;
        progress(done, total);
    }
    Ok(())
}

fn download(
    spec: &ModelSpec,
    dest: &Path,
    progress: &dyn Fn(u64),
    cancelled: &dyn Fn() -> bool,
) -> Result<String, TranscribeError> {
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_recv_response(Some(TOTAL_TIMEOUT))
            .timeout_recv_body(Some(STALL_TIMEOUT))
            .build(),
    );
    let response = agent
        .get(spec.url)
        .header("User-Agent", "pawse")
        .call()
        .map_err(|e| TranscribeError::Network(e.to_string()))?;
    let mut reader = response
        .into_body()
        .into_with_config()
        .limit(spec.size + 1)
        .reader();
    let mut file = File::create(dest)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut written = 0u64;
    loop {
        if cancelled() {
            return Err(TranscribeError::Cancelled);
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(TranscribeError::Network(e.to_string())),
        };
        file.write_all(&buf[..n])?;
        hasher.update(&buf[..n]);
        written += n as u64;
        progress(written.min(spec.size));
    }
    file.sync_all()?;
    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    struct Server {
        base: String,
        hits: Arc<AtomicUsize>,
    }

    /// Serves `body` for any path.
    fn serve(body: Vec<u8>) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = hits.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                counter.fetch_add(1, Ordering::SeqCst);
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                    line.clear();
                }
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        Server { base, hits }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("pawse-transcription-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn sha_of(body: &[u8]) -> String {
        format!("{:x}", Sha256::digest(body))
    }

    struct Fixture {
        urls: [String; 2],
        shas: [String; 2],
        size: u64,
    }

    impl Fixture {
        fn new(server: &Server, body: &[u8], sha: &str) -> Self {
            Self {
                urls: [
                    format!("{}/enc", server.base),
                    format!("{}/dec", server.base),
                ],
                shas: [sha.to_string(), sha.to_string()],
                size: body.len() as u64,
            }
        }

        fn specs(&self) -> [ModelSpec<'_>; 2] {
            [
                ModelSpec {
                    url: &self.urls[0],
                    file_name: "encoder.onnx",
                    size: self.size,
                    sha256: &self.shas[0],
                },
                ModelSpec {
                    url: &self.urls[1],
                    file_name: "decoder_step.onnx",
                    size: self.size,
                    sha256: &self.shas[1],
                },
            ]
        }
    }

    #[test]
    fn both_graphs_download_verify_and_report_progress() {
        let body = b"onnx graph".repeat(50_000);
        let server = serve(body.clone());
        let dir = temp_dir("ok");
        let fx = Fixture::new(&server, &body, &sha_of(&body));
        let last = AtomicU64::new(0);
        let monotonic = AtomicUsize::new(1);
        let total = 2 * body.len() as u64;

        ensure_specs(
            &dir,
            &fx.specs(),
            &|done, t| {
                assert_eq!(t, total);
                if done < last.swap(done, Ordering::SeqCst) {
                    monotonic.store(0, Ordering::SeqCst);
                }
            },
            &|| false,
        )
        .unwrap();

        assert_eq!(last.load(Ordering::SeqCst), total);
        assert_eq!(
            monotonic.load(Ordering::SeqCst),
            1,
            "progress went backwards"
        );
        assert_eq!(std::fs::read(dir.join("encoder.onnx")).unwrap(), body);
        assert_eq!(std::fs::read(dir.join("decoder_step.onnx")).unwrap(), body);
        assert!(!dir.join("encoder.onnx.partial").exists());
        assert_eq!(server.hits.load(Ordering::SeqCst), 2);

        // Second call: nothing to fetch.
        ensure_specs(&dir, &fx.specs(), &|_, _| {}, &|| false).unwrap();
        assert_eq!(server.hits.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_wrong_checksum_leaves_nothing_behind() {
        let body = b"tampered".to_vec();
        let server = serve(body.clone());
        let dir = temp_dir("bad");
        let fx = Fixture::new(&server, &body, &sha_of(b"genuine!"));

        let err = ensure_specs(&dir, &fx.specs(), &|_, _| {}, &|| false).unwrap_err();

        assert!(matches!(err, TranscribeError::Checksum), "{err}");
        assert!(!dir.join("encoder.onnx").exists());
        assert!(!dir.join("encoder.onnx.partial").exists());
    }

    #[test]
    fn a_cancelled_download_leaves_nothing_behind() {
        let body = b"weights".repeat(100_000);
        let server = serve(body.clone());
        let dir = temp_dir("cancelled");
        let fx = Fixture::new(&server, &body, &sha_of(&body));
        let calls = AtomicUsize::new(0);

        let err = ensure_specs(&dir, &fx.specs(), &|_, _| {}, &|| {
            calls.fetch_add(1, Ordering::SeqCst) > 2
        })
        .unwrap_err();

        assert!(matches!(err, TranscribeError::Cancelled), "{err}");
        assert!(!dir.join("encoder.onnx").exists());
        assert!(!dir.join("encoder.onnx.partial").exists());
    }

    #[test]
    fn an_unreachable_server_is_a_network_error() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/enc", listener.local_addr().unwrap());
        drop(listener);
        let dir = temp_dir("offline");
        let spec = ModelSpec {
            url: &url,
            file_name: "encoder.onnx",
            size: 1,
            sha256: "00",
        };

        let err = ensure_specs(&dir, &[spec], &|_, _| {}, &|| false).unwrap_err();

        assert!(matches!(err, TranscribeError::Network(_)), "{err}");
        assert!(!dir.join("encoder.onnx.partial").exists());
    }

    #[test]
    fn cached_detection_and_corrupt_files_are_discarded() {
        let dir = temp_dir("cached");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!models_cached(&dir));
        assert_eq!(bytes_missing(&dir), TOTAL_DOWNLOAD_BYTES);

        let genuine = b"genuine".to_vec();
        let sha = sha_of(&genuine);
        let spec = ModelSpec {
            url: "http://127.0.0.1:9/unused",
            file_name: "encoder.onnx",
            size: 7,
            sha256: &sha,
        };
        std::fs::write(dir.join("encoder.onnx"), &genuine).unwrap();
        assert!(!discard_if_corrupt_spec(&dir, &spec).unwrap());
        std::fs::write(dir.join("encoder.onnx"), b"garbage").unwrap();
        assert!(discard_if_corrupt_spec(&dir, &spec).unwrap());
        assert!(!dir.join("encoder.onnx").exists());
        assert!(
            !discard_if_corrupt_spec(&dir, &spec).unwrap(),
            "missing is not corrupt"
        );
    }

    #[test]
    fn the_published_graphs_are_pinned() {
        for spec in &FILES {
            assert!(spec.url.ends_with(spec.file_name));
            assert!(spec.url.starts_with(
                "https://huggingface.co/ONLY4DarkKnight/YourMT3-plus-onnx/resolve/main/"
            ));
            assert_eq!(spec.sha256.len(), 64);
        }
        assert_eq!(TOTAL_DOWNLOAD_BYTES, 190_204_152);
    }

    #[test]
    fn model_dir_defaults_under_the_app_cache() {
        if std::env::var_os(MODEL_DIR_ENV).is_none() {
            assert_eq!(
                model_dir(Path::new("/models")),
                Path::new("/models").join(MODEL_SUBDIR)
            );
        }
    }
}
