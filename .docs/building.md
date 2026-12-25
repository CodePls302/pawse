# Building from source

Desktop first; [Android](#android) is at the end.

Requirements:

- **Rust** — stable toolchain, edition 2024
- **CMake** and a C toolchain — Opus and AWS-LC are compiled from source
- **Node.js 20+** — builds the remote-control web UI embedded into the binary

Platform libraries:

**Windows** — MSVC C++ build tools (Desktop development with C++); NASM on
x64, `clang-cl` on ARM64:

```sh
winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
winget install Kitware.CMake
winget install NASM.NASM
```

**macOS** — Xcode Command Line Tools, Metal toolchain (GPUI), CMake:

```sh
xcodebuild -downloadComponent MetalToolchain
brew install cmake
```

**Linux** — Debian/Ubuntu:

```sh
sudo apt-get install -y libasound2-dev libfontconfig-dev libwayland-dev \
  libxkbcommon-x11-dev libssl-dev libzstd-dev libgit2-dev \
  build-essential cmake clang
```

## Build

```sh
# remote-control web UI (build before the app)
cd web && npm ci && npm run build && cd ..
cargo run --release
```

Release binary: `target/release/pawse` (`pawse.exe` on Windows).

# Android

The Android app is a separate front end: `android/` is a plain Java project without any
libraries, `crates/pawse_android` is the native half, described in
[`crates/pawse_android/src/doc.md`](../crates/pawse_android/src/doc.md). What it can do is in
[Android parity](android-parity.md).

Requirements, next to Rust and CMake:

- **JDK 17 or newer**
- **Node.js 20+**, for the web remote
- **Android SDK** with platform 36 and NDK `30.0.16248370`, found through `ANDROID_HOME` or
  `sdk.dir` in `android/local.properties`:

  ```sh
  sdkmanager "platforms;android-36" "build-tools;36.0.0" "ndk;30.0.16248370"
  ```

- the Rust targets:

  ```sh
  rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
  ```

## Build

```sh
cd web && npm ci && npm run build && cd ..   # the page of the web remote, missing in the app otherwise
cd android
./gradlew assembleRelease -Pabi=arm64-v8a   # one APK; without -Pabi all three
adb install -r app/build/outputs/apk/release/app-arm64-v8a-release.apk
```

Gradle calls Cargo (profile `android` in the root `Cargo.toml`), so there is no separate
step for the native library. `arm64-v8a` is right for practically every phone,
`armeabi-v7a` is for old or very cheap ones, `x86_64` for emulators and Chromebooks.
Android 8.0 or newer.

## Signing

The [test builds](https://github.com/CodePls302/pawse/actions/workflows/test-build.yml) of this
repository are signed with one permanent key, from its secrets, so each installs over the one
before and keeps library, playlists and settings. Builds from before 2026-12-24 had a key of
their own each: uninstall such a one first.

Your own build is signed with the debug key of your machine unless you set up another. Android
installs an update only if it carries the same signature, so **a debug-signed build cannot
update a test build or one from another machine**: uninstall the old one first, which also
deletes its library, playlists and settings.

For builds of your own that update each other, make a key once and keep it private:

```sh
keytool -genkeypair -keystore pawse.keystore -alias pawse -keyalg RSA -keysize 4096 -validity 10000
export PAWSE_ANDROID_KEYSTORE=/path/to/pawse.keystore
export PAWSE_ANDROID_KEYSTORE_PASSWORD=...
export PAWSE_ANDROID_KEY_ALIAS=pawse
export PAWSE_ANDROID_KEY_PASSWORD=...        # only if it differs from the keystore's
```

The test build workflow does the same with repository secrets of those names, where
`PAWSE_ANDROID_KEYSTORE_BASE64` holds the file as `base64 < pawse.keystore`. Without them, as
in a fork, it falls back to a debug key made for that run, and no build updates another.

## Releases and updates

`release.yml` builds the APKs next to the desktop's packages and names them
`pawse_<version>_<abi>.apk`, which is how the app's updater finds them. The updater looks only at
the releases of `CodePls302/pawse`, and takes an APK only with the SHA-256 digest GitHub publishes for it,
the app's own package name and signature, and a higher version code.

- The version code of release 1.2.3 is 1010203. Only the workflow passes `-Prelease`, which adds
  the million; every other build has the code of the version in `Cargo.toml` (10000) and is called
  `…-test`. So any release installs over any test build, whatever its number, and a test build
  over a release only after uninstalling that. Minor and patch numbers go up to 99.
- A release has to be signed with the key of the test builds, from the secrets above, or nobody
  who has one can update. Without the secret the workflow refuses to release.
- To try the updater, build with `PAWSE_UPDATE_TEST_SERVER=http://127.0.0.1:<port>`, and let
  that address answer like `api.github.com` and `github.com`, through `adb reverse`. It is
  compiled in; an app built without it cannot be pointed anywhere else.

## Last.fm

As on the desktop, scrobbling to Last.fm needs an API key at compile time: `LASTFM_API_KEY` and
`LASTFM_API_SECRET` in the environment or in `.env` at the root. Without them the app says that
Last.fm is unavailable; Libre.fm, ListenBrainz and everything else work. Test builds go without.

## Google Play

The manifest declares `MANAGE_EXTERNAL_STORAGE` for the opt-in "Read all files" setting.
Play allows that permission only after a review. An upload there may have to drop it, and
with it APE, DSD, cue sheets, folder covers, `.lrc` files and saving covers next to the music.
