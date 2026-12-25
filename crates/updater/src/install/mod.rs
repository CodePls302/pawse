use anyhow::Result;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

pub struct Staged {
    #[cfg(target_os = "windows")]
    installer: std::path::PathBuf,
}

pub fn download_and_stage(
    url: &str,
    digest: Option<&str>,
    app_bundle: Option<std::path::PathBuf>,
) -> Result<Staged> {
    #[cfg(target_os = "macos")]
    {
        let bundle =
            app_bundle.ok_or_else(|| anyhow::anyhow!("running app path is unavailable"))?;
        macos::install(url, digest, &bundle)?;
        Ok(Staged {})
    }
    #[cfg(target_os = "windows")]
    {
        let _ = app_bundle;
        let installer = windows::download(url, digest)?;
        Ok(Staged { installer })
    }
    #[cfg(target_os = "linux")]
    {
        let _ = app_bundle;
        linux::install(url, digest)?;
        Ok(Staged {})
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        let _ = (url, digest, app_bundle);
        anyhow::bail!("auto-update is not supported on this platform")
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn appimage_path() -> Option<std::path::PathBuf> {
    linux::appimage_path()
}

#[cfg(target_os = "macos")]
pub(crate) fn relaunch(app_bundle: &std::path::Path) -> Result<()> {
    macos::relaunch(app_bundle)
}

impl Staged {
    pub fn finalize_on_quit(&self, relaunch: bool) {
        #[cfg(target_os = "windows")]
        windows::launch_installer(&self.installer, relaunch);
        #[cfg(not(target_os = "windows"))]
        let _ = relaunch;
    }
}

const DOWNLOAD_ATTEMPTS: u32 = 5;

pub(crate) fn download_file(
    url: &str,
    dest: &std::path::Path,
    expected_digest: Option<&str>,
) -> Result<()> {
    release_feed::Download {
        url,
        digest: expected_digest,
        attempts: DOWNLOAD_ATTEMPTS,
        wrong_digests: DOWNLOAD_ATTEMPTS,
        go_on: &|_| true,
    }
    .to(dest)
}
