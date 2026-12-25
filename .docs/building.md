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
cd android
./gradlew assembleRelease -Pabi=arm64-v8a   # one APK; without -Pabi all three
adb install -r app/build/outputs/apk/release/app-arm64-v8a-release.apk
```

Gradle calls Cargo (profile `android` in the root `Cargo.toml`), so there is no separate
step for the native library. `arm64-v8a` is right for practically every phone,
`armeabi-v7a` is for old or very cheap ones, `x86_64` for emulators and Chromebooks.
Android 8.0 or newer.

## Signing

Without further setup the APK is signed with the debug key of the machine that built it.
Android installs an update only if it carries the same signature, so **debug-signed builds
from different machines cannot update each other**, and every CI run counts as another
machine: uninstall the old one first, which also deletes its library, playlists and
settings.

For builds that do update each other, make a key once and keep it private:

```sh
keytool -genkeypair -keystore pawse.keystore -alias pawse -keyalg RSA -keysize 4096 -validity 10000
export PAWSE_ANDROID_KEYSTORE=/path/to/pawse.keystore
export PAWSE_ANDROID_KEYSTORE_PASSWORD=...
export PAWSE_ANDROID_KEY_ALIAS=pawse
export PAWSE_ANDROID_KEY_PASSWORD=...        # only if it differs from the keystore's
```

The test build workflow does the same with repository secrets of those names, where
`PAWSE_ANDROID_KEYSTORE_BASE64` holds the file as `base64 < pawse.keystore`. They are
optional.

## Google Play

The manifest declares `MANAGE_EXTERNAL_STORAGE` for the opt-in "Read all files" setting.
Play allows that permission only after a review. An upload there may have to drop it, and
with it APE, DSD, cue sheets, folder covers, `.lrc` files and saving covers next to the music.
