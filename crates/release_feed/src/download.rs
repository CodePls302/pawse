use std::io::{Read as _, Write as _};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context as _, Result};
use sha2::{Digest as _, Sha256};

use crate::USER_AGENT;

const RETRY_DELAY: Duration = Duration::from_secs(3);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// Caps the whole transfer, see `doc.md`.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const STALL_TIMEOUT: Duration = Duration::from_secs(60);

/// A file to fetch, resumed where it broke off.
pub struct Download<'a> {
    pub url: &'a str,
    /// `sha256:…`. Anything else is not checked, so a caller that insists looks at it first.
    pub digest: Option<&'a str>,
    pub attempts: u32,
    /// How many times the whole file may arrive with another digest than this.
    pub wrong_digests: u32,
    /// Gets how much has arrived, and says whether to go on.
    pub go_on: &'a dyn Fn(u64) -> bool,
}

/// What arrived is not the file that was published.
#[derive(Debug)]
pub struct WrongDigest {
    expected: String,
    actual: String,
}

impl std::fmt::Display for WrongDigest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { expected, actual } = self;
        write!(
            f,
            "downloaded file failed SHA-256 verification (expected {expected}, got {actual})"
        )
    }
}

impl std::error::Error for WrongDigest {}

/// [`Download::go_on`] said no.
#[derive(Debug)]
pub struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the download was stopped")
    }
}

impl std::error::Error for Stopped {}

#[derive(Default)]
struct Progress {
    hasher: Sha256,
    received: u64,
}

impl Download<'_> {
    /// Leaves nothing at `dest` unless it is the whole file.
    pub fn to(&self, dest: &Path) -> Result<()> {
        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .timeout_connect(Some(CONNECT_TIMEOUT))
                .timeout_recv_response(Some(TOTAL_TIMEOUT))
                .timeout_recv_body(Some(STALL_TIMEOUT))
                .build(),
        );
        let mut progress = Progress::default();
        let mut wrong = 0;
        let mut last_error = None;
        for attempt in 1..=self.attempts {
            if attempt > 1 {
                std::thread::sleep(RETRY_DELAY);
            }
            if let Err(error) = self.fetch_into(&agent, dest, &mut progress) {
                let stopped = error.is::<Stopped>();
                log::warn!(
                    "updater: download attempt {attempt}/{} failed at {} bytes: {error:#}",
                    self.attempts,
                    progress.received
                );
                last_error = Some(error);
                if stopped {
                    break;
                }
                continue;
            }
            match verify(progress.hasher.clone(), self.digest) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    log::warn!("updater: {error:#}; re-downloading from scratch");
                    progress = Progress::default();
                    last_error = Some(error.into());
                    wrong += 1;
                    if wrong >= self.wrong_digests {
                        break;
                    }
                }
            }
        }
        let _ = std::fs::remove_file(dest);
        Err(last_error.unwrap_or_else(|| anyhow::anyhow!("download failed")))
    }

    fn fetch_into(&self, agent: &ureq::Agent, dest: &Path, progress: &mut Progress) -> Result<()> {
        let mut request = agent.get(self.url).header("User-Agent", USER_AGENT);
        if progress.received > 0 {
            request = request.header("Range", format!("bytes={}-", progress.received));
        }
        let response = request.call().context("download request failed")?;
        if progress.received > 0 && response.status().as_u16() != 206 {
            *progress = Progress::default();
        }
        let mut file = if progress.received > 0 {
            std::fs::OpenOptions::new()
                .append(true)
                .open(dest)
                .with_context(|| format!("opening {}", dest.display()))?
        } else {
            std::fs::File::create(dest).with_context(|| format!("creating {}", dest.display()))?
        };
        let mut reader = response.into_body().into_reader();
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let read = match reader.read(&mut buffer) {
                Ok(0) => return Ok(()),
                Ok(read) => read,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e).context("writing downloaded file"),
            };
            file.write_all(&buffer[..read])
                .context("writing downloaded file")?;
            progress.hasher.update(&buffer[..read]);
            progress.received += read as u64;
            if !(self.go_on)(progress.received) {
                return Err(Stopped.into());
            }
        }
    }
}

fn verify(hasher: Sha256, digest: Option<&str>) -> Result<(), WrongDigest> {
    let Some(digest) = digest else {
        log::warn!("updater: release asset has no digest; skipping SHA-256 verification");
        return Ok(());
    };
    let Some(expected) = digest.strip_prefix("sha256:") else {
        log::warn!(
            "updater: release asset digest {digest:?} is not SHA-256; skipping verification"
        );
        return Ok(());
    };
    let actual = format!("{:x}", hasher.finalize());
    if actual.eq_ignore_ascii_case(expected) {
        return Ok(());
    }
    Err(WrongDigest {
        expected: expected.to_string(),
        actual,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead as _, BufReader};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    const FILE: &[u8] = b"0123456789";

    /// Serves `FILE`, the first time only half of it. Returns its address and how often it
    /// was asked.
    fn server(breaks_off: bool) -> (String, Arc<AtomicU32>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/file", listener.local_addr().unwrap());
        let asked = Arc::new(AtomicU32::new(0));
        let count = Arc::clone(&asked);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let first = count.fetch_add(1, Ordering::Relaxed) == 0;
                let mut from = 0;
                for line in BufReader::new(stream.try_clone().unwrap()).lines() {
                    let line = line.unwrap().to_ascii_lowercase();
                    if let Some(range) = line.strip_prefix("range: bytes=") {
                        from = range.trim_end_matches('-').parse().unwrap();
                    }
                    if line.is_empty() {
                        break;
                    }
                }
                let rest = &FILE[from..];
                let status = if from > 0 { "206 Partial" } else { "200 OK" };
                let length = rest.len();
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
                )
                .unwrap();
                let sent = if breaks_off && first { 5 } else { length };
                stream.write_all(&rest[..sent]).unwrap();
            }
        });
        (address, asked)
    }

    fn target(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("pawse_release_feed_{}_{name}", std::process::id()))
    }

    fn digest() -> String {
        format!("sha256:{:x}", Sha256::digest(FILE))
    }

    #[test]
    fn a_download_goes_on_where_it_broke_off() {
        let (url, asked) = server(true);
        let (dest, digest) = (target("resume"), digest());
        let download = Download {
            url: &url,
            digest: Some(&digest),
            attempts: 2,
            wrong_digests: 1,
            go_on: &|_| true,
        };
        download.to(&dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), FILE);
        assert_eq!(asked.load(Ordering::Relaxed), 2);
        std::fs::remove_file(dest).unwrap();
    }

    #[test]
    fn another_file_than_the_published_one_is_not_kept() {
        let (url, asked) = server(false);
        let dest = target("digest");
        let wrong = format!("sha256:{}", "0".repeat(64));
        let download = Download {
            url: &url,
            digest: Some(&wrong),
            attempts: 5,
            wrong_digests: 1,
            go_on: &|_| true,
        };
        let error = download.to(&dest).unwrap_err();
        assert!(error.is::<WrongDigest>(), "{error:#}");
        assert_eq!(asked.load(Ordering::Relaxed), 1);
        assert!(!dest.exists());
    }

    #[test]
    fn a_download_can_be_stopped() {
        let (url, _) = server(false);
        let dest = target("stop");
        let download = Download {
            url: &url,
            digest: None,
            attempts: 5,
            wrong_digests: 5,
            go_on: &|arrived| arrived == 0,
        };
        assert!(download.to(&dest).unwrap_err().is::<Stopped>());
        assert!(!dest.exists());
    }
}
