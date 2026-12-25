# updater::install

Per-platform backends behind `download_and_stage`: download the asset (on macOS and Linux
also install it) and return a `Staged`, which `lib.rs` applies (`../doc.md`, "Behavior").

Not here: when to check, which asset, toasts (`../doc.md`); the feature-off stand-ins
(`../disabled/doc.md`).

## Files

- `mod.rs` — `Staged` (carries the installer path on Windows only), dispatch by OS,
  `finalize_on_quit` (runs the installer on Windows, no-op elsewhere), `download_file` over
  `release_feed::Download`.
- `macos.rs`, `windows.rs`, `linux.rs` — one backend each.

## Download

`crates/release_feed/src/doc.md`. The digest is enforced only when the API gave a `sha256:`
one, otherwise it warns and proceeds. It covers bytes altered in transit or on the CDN; it is
not a substitute for signing.

## macOS

- The new bundle is rsynced from the mounted dmg over the running one (`app_path()`) during
  the download, so it is already new at `Ready` and the running process carries on. The bundle
  must be writable by the user.
- `relaunch` is a detached `bash` that waits for our pid to go, then for `lsappinfo find
  pid=…` to come back empty (LaunchServices has let go; capped at 5 s), then `open`s the
  bundle. `apply_and_restart` calls it, then `cx.quit()`.
- Not `cx.restart()`: gpui's script waits only for the pid. LaunchServices learns of the exit
  later, and an `open` in that gap resolves to the old, dead instance and launches nothing
  (`-600 procNotFound`); the gap grows under load. Waiting on the LaunchServices view is what
  Sparkle does.
- Not `open -n`: `crates/pawse/Info.plist` sets `LSMultipleInstancesProhibited` (macOS's
  single-instance guard; `single_instance.rs` is compiled out there), and with it
  LaunchServices ignores `-n` and picks the stale instance.

## Windows

- The `-setup.exe` goes to `cache_dir/pawse/updates` (a running `.exe` cannot be overwritten)
  and runs once, from the quit handler: detached and windowless, `/S`, plus a `start` of the
  exe after an explicit apply.
- Unverified: that `/S` is silent for the cargo-packager NSIS installer
  (`installer-mode = "currentUser"`), that it handles the running instance, and whether it
  relaunches itself (making the `start` shim redundant). Check against a generated installer
  before relying on any of it.

## Linux

- The AppImage is downloaded as `<name>.new` beside `$APPIMAGE`, set to 0755 and renamed
  over it. A permission error becomes "update Pawse the same way it was installed".
