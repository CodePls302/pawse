use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::{Error, Jar, now_secs};

const RELEASES: &str = "https://github.com/yt-dlp/yt-dlp/releases";
const SUMS: &str = "SHA2-256SUMS";
const CURRENT: &str = "current";
const CHECKED: &str = "checked";
const UPDATE_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(60 * 60);
const MAX_DOWNLOAD_BYTES: u64 = 256 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(50);
const COOKIE_TIMEOUT: Duration = Duration::from_secs(90);
const NO_URL: &str = "pawse:cookies";
const PRIVATE: &str = "private";
const NETSCAPE_HEADER: &str = "# Netscape HTTP Cookie File\n";
const MAX_ERROR_CHARS: usize = 240;
const SYSTEM_DIRS: [&str; 4] = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"];
const JS_RUNTIMES: [&str; 3] = ["deno", "node", "bun"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Browser {
    Chrome,
    Safari,
    Firefox,
    Floorp,
    Zen,
    LibreWolf,
    Waterfox,
    Edge,
    Brave,
    Chromium,
    Opera,
    Vivaldi,
}

impl Browser {
    /// The browsers offered for cookie import on this platform. Firefox forks
    /// are listed only when their profile folder exists, since yt-dlp has no
    /// name for them and is pointed at that folder instead.
    pub fn all() -> Vec<Browser> {
        #[cfg(target_os = "macos")]
        let candidates = [
            Browser::Chrome,
            Browser::Safari,
            Browser::Firefox,
            Browser::Floorp,
            Browser::Zen,
            Browser::LibreWolf,
            Browser::Waterfox,
            Browser::Edge,
            Browser::Brave,
            Browser::Opera,
            Browser::Vivaldi,
        ];
        #[cfg(not(target_os = "macos"))]
        let candidates = [
            Browser::Chrome,
            Browser::Firefox,
            Browser::Floorp,
            Browser::Zen,
            Browser::LibreWolf,
            Browser::Waterfox,
            Browser::Edge,
            Browser::Brave,
            Browser::Chromium,
            Browser::Opera,
            Browser::Vivaldi,
        ];
        candidates
            .into_iter()
            .filter(|browser| browser.fork_folder().is_none() || browser.profile_root().is_some())
            .collect()
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Browser::Chrome => "chrome",
            Browser::Safari => "safari",
            Browser::Firefox => "firefox",
            Browser::Floorp => "floorp",
            Browser::Zen => "zen",
            Browser::LibreWolf => "librewolf",
            Browser::Waterfox => "waterfox",
            Browser::Edge => "edge",
            Browser::Brave => "brave",
            Browser::Chromium => "chromium",
            Browser::Opera => "opera",
            Browser::Vivaldi => "vivaldi",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Browser::Chrome => "Chrome",
            Browser::Safari => "Safari",
            Browser::Firefox => "Firefox",
            Browser::Floorp => "Floorp",
            Browser::Zen => "Zen",
            Browser::LibreWolf => "LibreWolf",
            Browser::Waterfox => "Waterfox",
            Browser::Edge => "Edge",
            Browser::Brave => "Brave",
            Browser::Chromium => "Chromium",
            Browser::Opera => "Opera",
            Browser::Vivaldi => "Vivaldi",
        }
    }

    /// Chromium-based browsers, whose cookie store is locked while the browser
    /// runs and, for Chrome on Windows, encrypted so only Chrome can read it.
    pub fn is_chromium(self) -> bool {
        matches!(
            self,
            Browser::Chrome
                | Browser::Edge
                | Browser::Brave
                | Browser::Chromium
                | Browser::Opera
                | Browser::Vivaldi
        )
    }

    /// Folder names of a Firefox fork's data directory: the one under the
    /// platform config dir (Windows, macOS) and the dot-folder in home (Linux).
    fn fork_folder(self) -> Option<(&'static str, &'static str)> {
        match self {
            Browser::Floorp => Some(("Floorp", ".floorp")),
            Browser::Zen => Some(("zen", ".zen")),
            Browser::LibreWolf => Some(("librewolf", ".librewolf")),
            Browser::Waterfox => Some(("Waterfox", ".waterfox")),
            _ => None,
        }
    }

    /// Where a Firefox fork keeps its profiles, if it is installed.
    fn profile_root(self) -> Option<PathBuf> {
        let (config_name, home_name) = self.fork_folder()?;
        let root = if cfg!(any(target_os = "windows", target_os = "macos")) {
            dirs::config_dir()?.join(config_name)
        } else {
            dirs::home_dir()?.join(home_name)
        };
        root.is_dir().then_some(root)
    }

    /// The `--cookies-from-browser` value. yt-dlp searches a profile path for
    /// `cookies.sqlite`, including under `Profiles/*`, and takes the newest.
    pub(crate) fn cookie_source(self) -> Result<OsString, Error> {
        if self.fork_folder().is_none() {
            return Ok(self.as_str().into());
        }
        let root = self.profile_root().ok_or_else(|| {
            Error::Server(format!("No {} profile folder was found", self.title()))
        })?;
        let mut source = OsString::from("firefox:");
        source.push(root.as_os_str());
        Ok(source)
    }
}

struct Asset {
    archive: &'static str,
    executable: &'static str,
}

fn asset() -> Option<Asset> {
    let (archive, executable) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", _) => ("yt-dlp_macos.zip", "yt-dlp_macos"),
        ("linux", "x86_64") => ("yt-dlp_linux.zip", "yt-dlp_linux"),
        ("linux", "aarch64") => ("yt-dlp_linux_aarch64.zip", "yt-dlp_linux_aarch64"),
        ("windows", "x86_64") => ("yt-dlp_win.zip", "yt-dlp.exe"),
        ("windows", "aarch64") => ("yt-dlp_win_arm64.zip", "yt-dlp_arm64.exe"),
        ("windows", "x86") => ("yt-dlp_win_x86.zip", "yt-dlp_x86.exe"),
        _ => return None,
    };
    Some(Asset {
        archive,
        executable,
    })
}

pub struct Output {
    pub status_ok: bool,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

#[derive(Default)]
struct State {
    executable: Option<PathBuf>,
    install_failed_at: Option<Instant>,
    updating: bool,
}

pub struct Tool {
    dir: Option<PathBuf>,
    state: Mutex<State>,
    install: Mutex<()>,
    swept: Once,
}

pub(crate) struct Scratch(PathBuf);

impl Scratch {
    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl Tool {
    pub fn new(dir: PathBuf) -> Self {
        Self::with_dir(Some(dir))
    }

    pub fn system_only() -> Self {
        Self::with_dir(None)
    }

    fn with_dir(dir: Option<PathBuf>) -> Self {
        Self {
            dir,
            state: Mutex::new(State::default()),
            install: Mutex::new(()),
            swept: Once::new(),
        }
    }

    fn managed_dir(&self) -> Result<&Path, Error> {
        self.dir
            .as_deref()
            .ok_or_else(|| Error::Server("Pawse has no private app data folder for yt-dlp".into()))
    }

    pub(crate) fn scratch(&self, prefix: &str, contents: &[u8]) -> Result<Scratch, Error> {
        let dir = self.managed_dir()?.join(PRIVATE);
        create_private_dir(&dir).map_err(io_error)?;
        self.swept.call_once(|| sweep(&dir));
        let path = dir.join(format!("{prefix}-{}.txt", unique()));
        write_private(&path, contents).map_err(io_error)?;
        Ok(Scratch(path))
    }

    pub fn executable(&self) -> Result<PathBuf, Error> {
        if let Some(known) = self.state.lock().unwrap().executable.clone()
            && known.is_file()
        {
            return Ok(known);
        }
        if self.dir.is_none() {
            return system_executable()
                .ok_or_else(|| Error::Server("yt-dlp is not installed".into()));
        }
        let _installing = self.install.lock().unwrap();
        if let Some(installed) = self.installed() {
            self.state.lock().unwrap().executable = Some(installed.clone());
            return Ok(installed);
        }
        let recently_failed = self
            .state
            .lock()
            .unwrap()
            .install_failed_at
            .is_some_and(|at| at.elapsed() < RETRY_AFTER_FAILURE);
        let installed = if recently_failed {
            Err(Error::Transient("the last yt-dlp download failed".into()))
        } else {
            let installed = self.install_latest();
            let mut state = self.state.lock().unwrap();
            match &installed {
                Ok(path) => {
                    state.executable = Some(path.clone());
                    state.install_failed_at = None;
                }
                Err(_) => state.install_failed_at = Some(Instant::now()),
            }
            installed
        };
        match installed {
            Ok(path) => Ok(path),
            Err(error) => match system_executable() {
                Some(system) => {
                    log::warn!(
                        "yt-dlp: download failed ({error}); using {}",
                        system.display()
                    );
                    Ok(system)
                }
                None => Err(error),
            },
        }
    }

    pub fn installed(&self) -> Option<PathBuf> {
        let dir = self.dir.as_deref()?;
        let version = self.installed_version()?;
        let executable = dir.join(version).join(asset()?.executable);
        let meta = std::fs::symlink_metadata(&executable).ok()?;
        meta.file_type().is_file().then_some(executable)
    }

    pub fn installed_version(&self) -> Option<String> {
        let text = std::fs::read_to_string(self.dir.as_deref()?.join(CURRENT)).ok()?;
        let version = text.trim();
        is_version(version).then(|| version.to_string())
    }

    pub fn update_in_background(self: &std::sync::Arc<Self>) {
        let Some(dir) = self.dir.as_deref() else {
            return;
        };
        let due = std::fs::metadata(dir.join(CHECKED))
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|at| at.elapsed().ok())
            .is_none_or(|age| age >= UPDATE_EVERY);
        if !due || self.installed().is_none() {
            return;
        }
        {
            let mut state = self.state.lock().unwrap();
            if state.updating {
                return;
            }
            state.updating = true;
        }
        let tool = self.clone();
        let spawned = std::thread::Builder::new()
            .name("yt-dlp-update".into())
            .spawn(move || {
                if let Err(error) = tool.update() {
                    log::warn!("yt-dlp: update check failed: {error}");
                }
                tool.state.lock().unwrap().updating = false;
            });
        if spawned.is_err() {
            self.state.lock().unwrap().updating = false;
        }
    }

    pub fn update(&self) -> Result<bool, Error> {
        let dir = self.managed_dir()?;
        let _installing = self.install.lock().unwrap();
        let latest = latest_tag()?;
        touch(&dir.join(CHECKED));
        if self.installed_version().as_deref() == Some(latest.as_str()) {
            return Ok(false);
        }
        let path = self.install(&latest)?;
        self.state.lock().unwrap().executable = Some(path);
        log::info!("yt-dlp: updated to {latest}");
        Ok(true)
    }

    fn install_latest(&self) -> Result<PathBuf, Error> {
        let latest = latest_tag()?;
        let path = self.install(&latest)?;
        touch(&self.managed_dir()?.join(CHECKED));
        log::info!("yt-dlp: installed {latest}");
        Ok(path)
    }

    fn install(&self, tag: &str) -> Result<PathBuf, Error> {
        let asset = asset().ok_or_else(|| {
            Error::Server(format!(
                "no yt-dlp build for {} {}; install yt-dlp yourself",
                std::env::consts::OS,
                std::env::consts::ARCH
            ))
        })?;
        let dir = self.managed_dir()?;
        create_private_dir(dir).map_err(io_error)?;
        let previous = self.installed_version();
        let sums = String::from_utf8_lossy(&download_small(&format!(
            "{RELEASES}/download/{tag}/{SUMS}"
        ))?)
        .into_owned();
        let expected = expected_sum(&sums, asset.archive)
            .ok_or_else(|| Error::Server(format!("{} is not in {SUMS}", asset.archive)))?;
        let archive = dir.join(format!("{tag}.zip.partial"));
        let actual = download_to(
            &format!("{RELEASES}/download/{tag}/{}", asset.archive),
            &archive,
        )?;
        if actual != expected {
            let _ = std::fs::remove_file(&archive);
            return Err(Error::Server(
                "the yt-dlp download does not match its published checksum".into(),
            ));
        }
        let staging = dir.join(format!("{tag}.partial"));
        let _ = std::fs::remove_dir_all(&staging);
        let extracted = extract(&archive, &staging);
        let _ = std::fs::remove_file(&archive);
        extracted?;
        let executable = staging.join(asset.executable);
        if !executable.is_file() {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(Error::Server(format!(
                "{} is missing from the yt-dlp archive",
                asset.executable
            )));
        }
        make_executable(&executable)?;
        let target = dir.join(tag);
        let _ = std::fs::remove_dir_all(&target);
        std::fs::rename(&staging, &target).map_err(io_error)?;
        write_atomic(&dir.join(CURRENT), tag.as_bytes())?;
        remove_other_versions(dir, &[Some(tag), previous.as_deref()]);
        Ok(target.join(asset.executable))
    }

    pub fn run(&self, args: &[OsString], timeout: Duration) -> Result<Output, Error> {
        let executable = self.executable()?;
        let mut command = Command::new(&executable);
        command
            .args(["--ignore-config", "--no-progress", "--color", "never"])
            .args(js_runtime_args())
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_console(&mut command);
        let mut child = command
            .spawn()
            .map_err(|e| Error::Server(format!("cannot start yt-dlp: {e}")))?;
        let stdout = child.stdout.take().map(drain);
        let stderr = child.stderr.take().map(drain);
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() >= timeout => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Error::Transient(format!(
                        "yt-dlp took longer than {} s",
                        timeout.as_secs()
                    )));
                }
                Ok(None) => std::thread::sleep(POLL),
                Err(e) => return Err(Error::Server(format!("yt-dlp: {e}"))),
            }
        };
        let stdout = stdout
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        let stderr = stderr
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        Ok(Output {
            status_ok: status.success(),
            stdout,
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        })
    }

    pub fn import_browser_cookies(&self, browser: Browser) -> Result<Jar, Error> {
        let scratch = self.scratch("cookies", NETSCAPE_HEADER.as_bytes())?;
        let args: Vec<OsString> = vec![
            "--cookies-from-browser".into(),
            browser.cookie_source()?,
            "--cookies".into(),
            scratch.path().into(),
            "--skip-download".into(),
            NO_URL.into(),
        ];
        let output = self.run(&args, COOKIE_TIMEOUT);
        let text = std::fs::read_to_string(scratch.path()).unwrap_or_default();
        drop(scratch);
        let output = output?;
        let jar = Jar::from_netscape(&text);
        if jar.signed_in() {
            return Ok(jar);
        }
        let reason = output
            .stderr
            .lines()
            .rev()
            .filter_map(|line| line.strip_prefix("ERROR: "))
            .find(|line| !line.contains(NO_URL))
            .map(sanitize);
        match reason {
            Some(reason) if jar.is_empty() => Err(Error::Server(reason)),
            _ => Err(Error::Auth),
        }
    }
}

pub fn last_error(stderr: &str) -> Option<String> {
    stderr
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("ERROR: "))
        .map(sanitize)
}

fn sanitize(line: &str) -> String {
    let words: Vec<&str> = line
        .split_whitespace()
        .map(|word| {
            if word.contains("://") {
                "<address>"
            } else {
                word
            }
        })
        .collect();
    let text = server_http::redact(&words.join(" "));
    match text.char_indices().nth(MAX_ERROR_CHARS) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

fn remove_other_versions(dir: &Path, keep: &[Option<&str>]) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let version = name.trim_end_matches(".partial");
        let kept = keep.iter().flatten().any(|keep| *keep == name);
        if !kept && is_version(version) && entry.path().is_dir() {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

fn sweep(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.path().extension().is_some_and(|ext| ext == "txt") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        builder.mode(0o700);
        builder.create(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    builder.create(dir)
}

pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(bytes)
}

fn drain<R: Read + Send + 'static>(mut reader: R) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = reader.read_to_end(&mut bytes);
        bytes
    })
}

fn js_runtime_args() -> Vec<OsString> {
    for name in JS_RUNTIMES {
        if let Some(path) = find_program(name) {
            let mut value = OsString::from(format!("{name}:"));
            value.push(path.as_os_str());
            return vec!["--js-runtimes".into(), value];
        }
    }
    Vec::new()
}

fn system_executable() -> Option<PathBuf> {
    find_program("yt-dlp")
}

fn find_program(name: &str) -> Option<PathBuf> {
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let home = dirs::home_dir();
    let extra = SYSTEM_DIRS
        .iter()
        .map(PathBuf::from)
        .chain(home.iter().flat_map(|home| {
            [
                home.join(".deno/bin"),
                home.join(".bun/bin"),
                home.join(".volta/bin"),
            ]
        }));
    std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .chain(extra)
        .map(|dir| dir.join(&file))
        .find(|candidate| candidate.is_file())
}

fn latest_tag() -> Result<String, Error> {
    let agent = server_http::agent();
    let response = agent
        .get(&format!("{RELEASES}/latest"))
        .header("User-Agent", "pawse")
        .config()
        .max_redirects(0)
        .build()
        .call()
        .map_err(|e| Error::Transient(e.to_string()))?;
    let location = response
        .headers()
        .get("location")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| Error::Transient(format!("GitHub answered HTTP {}", response.status())))?;
    let tag = location.rsplit('/').next().unwrap_or_default();
    if is_version(tag) {
        Ok(tag.to_string())
    } else {
        Err(Error::Server(format!(
            "unexpected yt-dlp release name {tag}"
        )))
    }
}

fn download_small(url: &str) -> Result<Vec<u8>, Error> {
    let response = server_http::agent()
        .get(url)
        .header("User-Agent", "pawse")
        .call()
        .map_err(|e| Error::Transient(e.to_string()))?;
    if !response.status().is_success() {
        return Err(Error::Transient(format!(
            "HTTP {} for {url}",
            response.status()
        )));
    }
    server_http::read_capped(response.into_body(), 1024 * 1024).map_err(io_error)
}

fn download_to(url: &str, dest: &Path) -> Result<String, Error> {
    let response = server_http::agent()
        .get(url)
        .header("User-Agent", "pawse")
        .call()
        .map_err(|e| Error::Transient(e.to_string()))?;
    if !response.status().is_success() {
        return Err(Error::Transient(format!(
            "HTTP {} for {url}",
            response.status()
        )));
    }
    let mut reader = response.into_body().into_reader().take(MAX_DOWNLOAD_BYTES);
    let mut file = std::fs::File::create(dest).map_err(io_error)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        let read = reader.read(&mut buffer).map_err(|e| {
            let _ = std::fs::remove_file(dest);
            Error::Transient(e.to_string())
        })?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read]).map_err(io_error)?;
    }
    file.sync_all().map_err(io_error)?;
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

pub fn expected_sum(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let sum = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        (name == file && sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| sum.to_ascii_lowercase())
    })
}

fn extract(archive: &Path, dest: &Path) -> Result<(), Error> {
    let file = std::fs::File::open(archive).map_err(io_error)?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| Error::Server(e.to_string()))?;
    std::fs::create_dir_all(dest).map_err(io_error)?;
    zip.extract(dest)
        .map_err(|e| Error::Server(format!("cannot unpack yt-dlp: {e}")))
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), Error> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).map_err(io_error)
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> Result<(), Error> {
    Ok(())
}

#[cfg(windows)]
fn hide_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_console(_command: &mut Command) {}

pub fn is_version(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    (3..=4).contains(&parts.len())
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

fn touch(path: &Path) {
    let _ = write_atomic(path, now_secs().to_string().as_bytes());
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(io_error)?;
    }
    let tmp = path.with_extension(format!("tmp{}", unique()));
    std::fs::write(&tmp, bytes).map_err(io_error)?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        io_error(e)
    })
}

pub(crate) fn unique() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}-{}-{}",
        std::process::id(),
        now_secs(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

fn io_error(error: std::io::Error) -> Error {
    Error::Server(error.to_string())
}
