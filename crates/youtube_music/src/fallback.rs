use std::ffi::OsString;
use std::time::Duration;

use serde_json::Value;

use crate::streams::{DEFAULT_LIFETIME_SECS, EXTENSION, Stream, Streams, UNAVAILABLE, query_param};
use crate::ytdlp::last_error;
use crate::{Error, Jar, now_secs};

const FORMATS: &str = "141/140/bestaudio[ext=m4a]";
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(60);
const NETWORK: [&str; 5] = [
    "Unable to download",
    "timed out",
    "getaddrinfo",
    "Connection reset",
    "Temporary failure",
];

impl Streams {
    pub(crate) fn resolve_ytdlp(
        &self,
        video_id: &str,
        jar: &Jar,
        _why: &str,
    ) -> Result<Stream, Error> {
        if jar.signed_in() {
            match self.run_resolve(video_id, Some(jar)) {
                Ok(stream) => return Ok(stream),
                Err(Error::NotFound(message)) => return Err(Error::NotFound(message)),
                Err(error) => {
                    log::info!(
                        "yt-dlp: signed-in resolve of {video_id} failed ({error}); retrying signed out"
                    );
                }
            }
        }
        let resolved = self.run_resolve(video_id, None);
        if let Err(Error::Server(_)) = &resolved {
            self.tool.update_in_background();
        }
        resolved
    }

    fn run_resolve(&self, video_id: &str, jar: Option<&Jar>) -> Result<Stream, Error> {
        let cookie_file = match jar {
            Some(jar) => Some(
                self.tool
                    .scratch("session", jar.netscape().as_bytes())
                    .map_err(|e| {
                        Error::Server(format!("cannot pass the YouTube sign-in to yt-dlp: {e}"))
                    })?,
            ),
            None => None,
        };
        let mut args: Vec<OsString> = vec![
            "--no-playlist".into(),
            "--no-warnings".into(),
            "--extractor-args".into(),
            "youtube:skip=hls".into(),
            "-f".into(),
            FORMATS.into(),
            "-J".into(),
        ];
        if let Some(file) = &cookie_file {
            args.push("--cookies".into());
            args.push(file.path().into());
        }
        args.push(format!("https://music.youtube.com/watch?v={video_id}").into());
        let output = self.tool.run(&args, RESOLVE_TIMEOUT);
        drop(cookie_file);
        let output = output?;
        if !output.status_ok {
            return Err(classify_failure(&output.stderr));
        }
        let value: Value = serde_json::from_slice(&output.stdout)
            .map_err(|e| Error::Server(format!("yt-dlp printed something unexpected: {e}")))?;
        stream_from(&value).ok_or_else(|| Error::Server("yt-dlp found no audio stream".into()))
    }
}

pub fn stream_from(value: &Value) -> Option<Stream> {
    let url = value.get("url")?.as_str()?;
    if !url.starts_with("https://") {
        return None;
    }
    let extension = value
        .get("ext")
        .and_then(Value::as_str)
        .unwrap_or(EXTENSION);
    if extension != EXTENSION {
        return None;
    }
    let extension = extension.to_string();
    let size = value
        .get("filesize")
        .and_then(Value::as_u64)
        .or_else(|| value.get("filesize_approx").and_then(Value::as_u64));
    let bitrate_kbps = value
        .get("abr")
        .and_then(Value::as_f64)
        .filter(|abr| *abr > 0.0)
        .map(|abr| abr.round() as u32);
    let headers = value
        .get("http_headers")
        .and_then(Value::as_object)
        .map(|headers| {
            headers
                .iter()
                .filter(|(name, _)| !name.eq_ignore_ascii_case("cookie"))
                .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let expires_at = query_param(url, "expire")
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| now_secs() + DEFAULT_LIFETIME_SECS);
    let available_at = value.get("available_at").and_then(Value::as_u64);
    Some(Stream {
        available_at,
        url: url.to_string(),
        extension,
        size,
        bitrate_kbps,
        headers,
        expires_at,
        direct: false,
    })
}

pub fn classify_failure(stderr: &str) -> Error {
    let message = last_error(stderr).unwrap_or_else(|| "yt-dlp failed".to_string());
    if UNAVAILABLE.iter().any(|needle| message.contains(needle)) {
        Error::NotFound(message)
    } else if NETWORK.iter().any(|needle| message.contains(needle)) {
        Error::Transient(message)
    } else {
        Error::Server(message)
    }
}
