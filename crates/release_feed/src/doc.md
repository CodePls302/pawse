# release_feed

What a GitHub repository released last, and fetching a file of it. Shared by the desktop's
`updater` and `pawse_android`'s `updates.rs`; knows no platform, no UI and no asset names.

## Files

- `github.rs` — `latest`: `releases/latest` (GitHub leaves out drafts and prereleases), the
  assets with their `digest` and size. No release at all is `None`, not an error.
- `download.rs` — `Download`: blocking, retries and resumes, stream-hashed.
- `version.rs` — tag parsing (leading `v` stripped), `is_newer` (strictly greater).

## Download

- Resumes with `Range`; any reply but `206` restarts from zero. The partial file is removed
  once every attempt is spent or the download was stopped.
- The body is compared with the asset's `digest`. A mismatch re-downloads from scratch (also
  how a bad resume heals), `wrong_digests` times. A missing or non-`sha256:` digest only
  warns: the desktop wants that (`crates/updater/src/doc.md`, "Decisions"), and Android
  refuses such an asset before it gets here.
- ureq's timeouts are not independent: `RecvBody` is checked against `RecvResponse` too, so
  `recv_response` (15 min) caps the whole transfer and `recv_body` (60 s) is the stall
  detector, re-armed on every read. Do not shorten `recv_response` as if it were a headers
  timeout: it fails slow downloads of a healthy file.

The `download` feature holds everything but `version.rs`. The Windows portable build of the
desktop is compiled without it, and `release.yml` proves that by looking for the user agent
`pawse-updater`, so keep that string here.
