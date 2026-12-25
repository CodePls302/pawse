//! See `doc.md`.

pub mod version;

#[cfg(feature = "download")]
mod download;
#[cfg(feature = "download")]
mod github;

#[cfg(feature = "download")]
pub use download::{Download, Stopped, WrongDigest};
#[cfg(feature = "download")]
pub use github::{Asset, GITHUB, Release, latest};
pub use semver::Version;

/// `release.yml` looks for this in the builds that must, or must not, contain an updater.
#[cfg(feature = "download")]
const USER_AGENT: &str = "pawse-updater";
