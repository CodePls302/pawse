use std::time::Duration;

use anyhow::{Context as _, Result};
use semver::Version;
use serde::Deserialize;

use crate::{USER_AGENT, version};

/// Where GitHub's API is.
pub const GITHUB: &str = "https://api.github.com";

const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Deserialize)]
struct Answer {
    tag_name: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub name: String,
    #[serde(rename = "browser_download_url")]
    pub url: String,
    /// `sha256:…`, as GitHub computed it when the file was uploaded.
    pub digest: Option<String>,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct Release {
    pub version: Version,
    pub assets: Vec<Asset>,
}

/// The latest release of `repo` that is neither a draft nor a prerelease. `None` if there is
/// none at all. `api` is [`GITHUB`], except in tests.
pub fn latest(api: &str, repo: &str) -> Result<Option<Release>> {
    let url = format!("{api}/repos/{repo}/releases/latest");
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .timeout_connect(Some(TIMEOUT))
            .timeout_recv_response(Some(TIMEOUT))
            .timeout_recv_body(Some(TIMEOUT))
            .build(),
    );
    let answer = agent
        .get(&url)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .call();
    let mut response = match answer {
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        answer => answer.context("GitHub releases request failed")?,
    };
    let body = response
        .body_mut()
        .read_to_string()
        .context("reading GitHub releases response")?;
    let release: Answer =
        serde_json::from_str(&body).context("parsing GitHub releases response")?;
    Ok(Some(Release {
        version: version::parse(&release.tag_name)?,
        assets: release.assets,
    }))
}
