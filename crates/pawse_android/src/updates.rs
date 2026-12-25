//! New versions of the app, from the releases of its own repository and nowhere else.
//!
//! This side finds the release and fetches its APK, which has to have the digest GitHub
//! published for it. `Updater.java` then looks into the APK, whether it is this app, signed with
//! the same key, and newer, and hands it to Android's installer, which asks the listener.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use i18n::{phone_text, strings};
use release_feed::{Asset, Download, GITHUB, Release, Stopped, Version, WrongDigest};
use serde_json::{Value, json};

use crate::app::lock;
use crate::commands::{Answer, Args, text_of};
use crate::events;
use crate::jobs::{Jobs, Progress};

const REPOSITORY: &str = "CodePls302/pawse";
/// A server to use instead of GitHub, for testing the updater. Built in or not at all: no
/// setting, file or other app can point a released build elsewhere.
const TEST_SERVER: Option<&str> = option_env!("PAWSE_UPDATE_TEST_SERVER");

const FETCHING: &str = "update";
const ATTEMPTS: u32 = 4;
/// Not zero: a connection can resume badly. Not more: an APK is some 20 MB.
const WRONG_DIGESTS: u32 = 2;

/// What the version codes of releases start at. Builds that are none have the code of the
/// version in `Cargo.toml`, 10000, so that every release goes over them. The other half of
/// this is in `android/app/build.gradle.kts`.
const FIRST_RELEASE: u64 = 1_000_000;

fn version_code(version: &Version) -> Option<u64> {
    let Version {
        major,
        minor,
        patch,
        ..
    } = *version;
    (version.pre.is_empty() && minor < 100 && patch < 100 && major < 100)
        .then_some(FIRST_RELEASE + major * 10_000 + minor * 100 + patch)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Found {
    version: String,
    code: u64,
    url: String,
    digest: String,
    size: u64,
}

pub struct Updates {
    jobs: Jobs,
    folder: PathBuf,
    found: Mutex<Option<Found>>,
}

/// Where a release and its files have to come from.
struct Source {
    api: String,
    files: String,
}

impl Source {
    fn new(test: Option<&str>) -> Self {
        let site = test.unwrap_or("https://github.com");
        Self {
            api: test.unwrap_or(GITHUB).to_string(),
            files: format!("{site}/{REPOSITORY}/releases/download/"),
        }
    }
}

fn is_sha256(digest: &str) -> bool {
    digest
        .strip_prefix("sha256:")
        .is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The APK of `release` for a phone that has this `installed` and runs code for `abis`, the
/// best first.
fn choose(
    release: &Release,
    source: &Source,
    installed: u64,
    abis: &[String],
) -> Result<Option<Found>, String> {
    let Some(code) = version_code(&release.version) else {
        return Err(format!("unusable version {}", release.version));
    };
    if code <= installed {
        return Ok(None);
    }
    let made_for = |abi: &String| -> Option<&Asset> {
        let end = format!("_{abi}.apk");
        release
            .assets
            .iter()
            .find(|asset| asset.name.starts_with("pawse_") && asset.name.ends_with(&end))
    };
    let asset = abis
        .iter()
        .find_map(made_for)
        .ok_or_else(|| phone_text("update_no_apk_t", &[&release.version.to_string()]))?;
    if !asset.url.starts_with(&source.files) {
        return Err(format!("{} is not a file of {REPOSITORY}", asset.url));
    }
    let digest = asset.digest.clone().filter(|digest| is_sha256(digest));
    Ok(Some(Found {
        version: release.version.to_string(),
        code,
        url: asset.url.clone(),
        digest: digest.ok_or_else(|| phone_text("update_no_digest", &[]))?,
        size: asset.size,
    }))
}

fn fetch(found: &Found, dest: &Path, progress: &Progress) -> Result<(), String> {
    let folder = dest.parent().ok_or("no folder")?;
    // What is left of others is of no use any more.
    let _ = std::fs::remove_dir_all(folder);
    std::fs::create_dir_all(folder).map_err(text_of)?;
    let partial = dest.with_extension("partial");
    progress.expect(found.size);
    let fetched = Download {
        url: &found.url,
        digest: Some(&found.digest),
        attempts: ATTEMPTS,
        wrong_digests: WRONG_DIGESTS,
        go_on: &|arrived| {
            progress.reached(arrived);
            !progress.is_stopped()
        },
    }
    .to(&partial);
    match fetched {
        Ok(()) => std::fs::rename(&partial, dest).map_err(text_of),
        Err(error) if error.is::<Stopped>() => Ok(()),
        Err(error) if error.is::<WrongDigest>() => {
            log::warn!("update: {error:#}");
            Err(phone_text("update_wrong_digest", &[]))
        }
        Err(error) => Err(phone_text(
            "update_download_failed_t",
            &[&format!("{error:#}")],
        )),
    }
}

impl Updates {
    pub fn new(jobs: Jobs, cache: &Path) -> Self {
        Self {
            jobs,
            folder: cache.join("updates"),
            found: Mutex::default(),
        }
    }

    pub fn run(&self, action: &str, args: &Args) -> Answer {
        match action {
            "state" => {}
            "check" => {
                let installed = u64::try_from(args.id("code")?).map_err(text_of)?;
                self.check(&Source::new(TEST_SERVER), installed, &args.texts("abis"))?;
            }
            "fetch" => self.fetch(),
            "stop" => self.jobs.stop(FETCHING),
            // The APK turned out to be none to install.
            "discard" => {
                let _ = std::fs::remove_dir_all(&self.folder);
                events::changed("update");
            }
            _ => return Err(format!("no such command: update.{action}")),
        }
        Ok(self.state())
    }

    fn file(&self, found: &Found) -> PathBuf {
        self.folder.join(format!("pawse_{}.apk", found.version))
    }

    fn state(&self) -> Value {
        let found = lock(&self.found).clone();
        let Some(found) = found else {
            return json!({ "version": null });
        };
        let file = self.file(&found);
        let fetching = self.jobs.progress(FETCHING).map(|(done, _)| {
            let s = strings();
            phone_text("update_fetching_t", &[&s.size(done), &s.size(found.size)])
        });
        json!({
            "version": found.version,
            "code": found.code,
            "size": strings().size(found.size),
            "file": file.is_file().then_some(file),
            "fetching": fetching,
            "failure": self.jobs.failure(FETCHING),
        })
    }

    fn check(&self, source: &Source, installed: u64, abis: &[String]) -> Result<(), String> {
        let release = release_feed::latest(&source.api, REPOSITORY)
            .map_err(|error| strings().update_check_failed(&format!("{error:#}")))?;
        let found = match release {
            Some(release) => choose(&release, source, installed, abis)?,
            None => None,
        };
        if found.is_none() && self.jobs.progress(FETCHING).is_none() {
            // The APK of the version that runs now.
            let _ = std::fs::remove_dir_all(&self.folder);
        }
        *lock(&self.found) = found;
        events::changed("update");
        Ok(())
    }

    fn fetch(&self) {
        let Some(found) = lock(&self.found).clone() else {
            return;
        };
        let file = self.file(&found);
        if file.is_file() {
            events::changed("update");
            return;
        }
        self.jobs
            .run(FETCHING, move |progress| fetch(&found, &file, progress));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABIS: [&str; 2] = ["arm64-v8a", "armeabi-v7a"];

    fn abis() -> Vec<String> {
        ABIS.iter().map(ToString::to_string).collect()
    }

    fn release(version: &str) -> Release {
        let asset = |name: String| Asset {
            url: format!("https://github.com/{REPOSITORY}/releases/download/v{version}/{name}"),
            digest: Some(format!("sha256:{}", "ab".repeat(32))),
            size: 20 << 20,
            name,
        };
        let name = |rest: &str| format!("pawse_{version}_{rest}");
        let names = [
            "aarch64.AppImage",
            "arm64.deb",
            "armeabi-v7a.apk",
            "arm64-v8a.apk",
            "x64-setup.exe",
            "x86_64.AppImage",
            "x86_64.apk",
        ];
        Release {
            version: Version::parse(version).unwrap(),
            assets: names.iter().map(|rest| asset(name(rest))).collect(),
        }
    }

    fn chosen(release: &Release, installed: u64, abis: &[String]) -> Result<Option<Found>, String> {
        choose(release, &Source::new(None), installed, abis)
    }

    #[test]
    fn version_codes_rise_with_every_release_and_above_all_other_builds() {
        let codes = [
            "0.0.1", "0.10.1", "0.10.2", "0.11.0", "1.0.0", "1.0.1", "2.0.0",
        ]
        .map(|version| version_code(&Version::parse(version).unwrap()).unwrap());
        assert!(codes[0] > 10_000);
        assert!(codes.is_sorted_by(|a, b| a < b));
        for version in ["1.0.0-rc.1", "1.100.0", "1.0.100"] {
            assert_eq!(version_code(&Version::parse(version).unwrap()), None);
        }
    }

    /// The Gradle build computes them too.
    #[test]
    fn the_build_gives_releases_the_same_version_codes() {
        let build = include_str!("../../../android/app/build.gradle.kts");
        assert!(build.contains("val firstRelease = 1_000_000"));
        assert!(build.contains("code * 100 + part"));
    }

    #[test]
    fn a_phone_gets_the_apk_of_the_best_code_it_runs() {
        let newer = release("0.11.0");
        let found = chosen(&newer, 10_000, &abis()).unwrap().unwrap();
        assert!(found.url.ends_with("/pawse_0.11.0_arm64-v8a.apk"));
        assert_eq!(found.code, 1_001_100);
        let old = chosen(&newer, 10_000, &["armeabi-v7a".into()]);
        assert!(old.unwrap().unwrap().url.ends_with("_armeabi-v7a.apk"));
        assert!(chosen(&newer, 10_000, &["riscv64".into()]).is_err());
    }

    #[test]
    fn the_installed_version_and_older_ones_are_no_update() {
        assert_eq!(chosen(&release("0.11.0"), 1_001_100, &abis()), Ok(None));
        assert_eq!(chosen(&release("0.10.9"), 1_001_100, &abis()), Ok(None));
    }

    #[test]
    fn a_file_without_a_digest_or_from_elsewhere_is_refused() {
        for digest in [None, Some("md5:00"), Some("sha256:12")] {
            let mut release = release("0.11.0");
            for asset in &mut release.assets {
                asset.digest = digest.map(str::to_string);
            }
            assert!(chosen(&release, 10_000, &abis()).is_err(), "{digest:?}");
        }
        let mut release = release("0.11.0");
        for asset in &mut release.assets {
            asset.url = asset.url.replace("CodePls302", "somebody");
        }
        assert!(chosen(&release, 10_000, &abis()).is_err());
    }
}
