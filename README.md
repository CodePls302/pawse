<div align="center">

<img src=".docs/screenshots/icon.png" width="96" alt="Pawse icon" />

# Pawse

**A fast, native music player for your library, built in Rust and GPUI**, with a buttery-smooth, customizable 120+ fps interface, exclusive (bit-perfect) output, and a rich feature set.

macOS · Windows · Linux · [Android](#android)

[Download](#download) · [Build from source](#building-from-source)

</div>

<table>
  <tr>
    <td width="50%"><img alt="Artists" src=".docs/screenshots/artists.webp"></td>
    <td width="50%"><img alt="Lyrics" src=".docs/screenshots/lyrics.webp"></td>
  </tr>
  <tr>
    <td width="50%"><img alt="Cover view" src=".docs/screenshots/cover_view.webp"></td>
    <td width="50%"><img alt="Album" src=".docs/screenshots/album.webp"></td>
  </tr>
</table>

<table>
  <tr>
    <td colspan="2" align="center"><b>Remote control</b> — desktop &amp; mobile</td>
  </tr>
  <tr>
    <td align="center"><img alt="Remote control on desktop" src=".docs/screenshots/remote-desktop.webp" height="360"></td>
    <td align="center"><img alt="Remote control on mobile" src=".docs/screenshots/remote-mobile.jpg" height="360"></td>
  </tr>
</table>

## What's different in this fork

This is a personal fork of [popovpsk/pawse](https://github.com/popovpsk/pawse) with a few extras:

- **New spectrum styles:** Monstercat (flat-topped bars smoothed into hills), SoundCloud (thin bars with a reflection) and Dubstep Gutter (a mirrored ring around a disc that pulses with the kick).
- **Spectrum quick menu in Cover view:** a small translucent panel (gear button on the left) to change style, colour (including Rainbow), height, smoothing and font live while music plays.
- **Spotify and YouTube Music:** connect your accounts in Settings → Library. Liked songs, saved albums and your playlists join the library and play inside Pawse, with the spectrum, equalizer, cache and gapless playback. Audio comes from YouTube Music, fetched with yt-dlp, which Pawse downloads, verifies and keeps updated. Spotify tracks are matched to the same recording there, because Spotify does not let other apps play its streams. Spotify needs Premium and your own free developer app (the settings group walks you through it). A track that is not cached takes about 8 seconds to start, because YouTube makes players wait; the next track is fetched ahead of time.
- **Font picker:** in Settings → Appearance and in the quick menu, with each option drawn in its own font. Fonts are looked up by family name, so they need to be installed on the system (for example Figtree, JetBrains Mono, Share Tech Mono, VT323, Orbitron, Space Mono, IBM Plex Mono, Rajdhani, Major Mono Display).
- **Spectrum backdrop:** the live spectrum glows, blurred, behind the whole app (library, playlists, settings, side panels). On by default; blur and intensity are in Settings → Appearance → Spectrum, and it can be toggled from the quick menu.
- **Playlist header:** playlist pages get a cover mosaic, track count, total time and top artists, with a live mini spectrum filling the rest of the header while music plays.
- **Right-click track menu:** Play, Add to queue, Add to playlist, Like, Go to artist/album, Details, Edit tags, Show in Finder/Explorer and Remove, on every track list and in the queue. Artist and album columns get more room.
- **Spotify-style queue:** "Add to queue" puts tracks right after the current one and anything queued before, ahead of the rest of the playlist; the queue panel shows "Next in queue" / "Next from" sections.
- **Crossfade:** Settings → General → Crossfade, 0–12 s with an equal-power curve; albums stay gapless by default. It falls back to gapless when casting, in exclusive mode, or when the next track's format differs.
- **Easier-to-read settings:** dashed leader lines join each setting's name to its control, and rows highlight on hover.

Build it the same way as upstream (see [Building from source](#building-from-source)). Turn off auto-update in Settings, or the updater will replace this build with the official release.

## Highlights

- **Bit-perfect playback** — **exclusive output** on Windows and macOS, **native sample rate** on Linux, with automatic sample-rate / bit-depth matching and a live bit-perfect indicator.
- **Fluid, minimal UI** — smooth at 120+ fps, 20+ themes plus an adaptive one that follows the cover art, 20 UI languages; hide any control, label or column you never use.
- **One library, many sources** — local files, Subsonic/Navidrome, Jellyfin, DLNA/UPnP servers and torrents, mixed into one library.
- **Parametric equalizer** — editable bands with automatic preamp, headphone profiles from the AutoEq database, Equalizer APO import/export; works with exclusive output.
- **Cast anywhere** — AirPlay 1 & 2, Chromecast and DLNA renderers, switchable mid-track.
- **Sound-based radio** — optional on-device analysis finds tracks that sound alike, for radio, queue mixes and genres detected from the audio.
- **Remote control** — a built-in web remote for any phone or browser on your network: player, queue and full library browsing.
- **Scrobbling** — Last.fm, Libre.fm, ListenBrainz and a local CSV log, all at once, with rewrite rules and loved-track sync.

## Everything you'd expect

- **Formats** — FLAC, ALAC, AAC, MP3, WAV, Ogg Vorbis, Opus, APE, DSD (DSF/DFF) and more; CUE sheets split into tracks; gapless playback and click-free fades.
- **Lyrics** — time-synced, with karaoke highlighting, from your files, the web (BiniLyrics, LRCLIB, lrcmux) or your media server.
- **Tag editor** — per track or per album.
- **System integration** — OS media controls, media keys, keyboard shortcuts, Discord status.
- **Mini player** — a compact window that replaces the main one, with an option to keep it above all other windows.
- **Sleep timer** and **automatic updates**.

## Download

### macOS

**Apple Silicon (M1 and newer)** — [`arm64-dmg`](https://popovpsk.github.io/pawse/dl/macos-arm64)

Open the dmg and move `Pawse.app` to Applications. Builds are unsigned, so macOS blocks the first launch — clear it either way:

- Launch Pawse, then open **System Settings → Privacy & Security**, find the message about Pawse near the bottom and click **Open Anyway**.
- Or drop the quarantine flag from a terminal and launch normally:

  ```sh
  xattr -dr com.apple.quarantine /Applications/Pawse.app
  ```

After that it opens like any other app, and updates install themselves.

### Windows

|  | x64 *(almost every PC)* | ARM64 *(Snapdragon laptops)* |
|---|---|---|
| **Installer** *(recommended, self-updating)* | [`x64-installer`](https://popovpsk.github.io/pawse/dl/windows-x64) | [`arm64-installer`](https://popovpsk.github.io/pawse/dl/windows-arm64) |
| **Portable** — runs unpacked from anywhere | [`x64-portable`](https://popovpsk.github.io/pawse/dl/windows-x64-portable) | [`arm64-portable`](https://popovpsk.github.io/pawse/dl/windows-arm64-portable) |

Unsigned here too: in the SmartScreen dialog click *More info* → *Run anyway*. The portable zip never updates itself, so grab a new one when a release lands.

### Linux

|  | x86_64 | ARM64 |
|---|---|---|
| **AppImage** *(recommended, self-updating)* — one file, runs on any distro | [`x86_64-appimage`](https://popovpsk.github.io/pawse/dl/linux-x86_64-appimage) | [`arm64-appimage`](https://popovpsk.github.io/pawse/dl/linux-arm64-appimage) |
| **Debian package** — Debian, Ubuntu, Mint | [`x86_64-deb`](https://popovpsk.github.io/pawse/dl/linux-x86_64-deb) | [`arm64-deb`](https://popovpsk.github.io/pawse/dl/linux-arm64-deb) |
| **pacman package** — Arch, via `pacman -U` | [`x86_64-pacman`](https://popovpsk.github.io/pawse/dl/linux-x86_64-pacman) | [`arm64-pacman`](https://popovpsk.github.io/pawse/dl/linux-arm64-pacman) |

`chmod +x` the AppImage and launch it — it checks for new releases and updates itself. The `.deb` and pacman files are plain one-off packages, not a repository, so grab a new one when a release lands.

**Flatpak** 

```sh
flatpak install --user https://popovpsk.github.io/pawse/pawse.flatpakref
flatpak run io.github.popovpsk.pawse
```

**[AM](https://github.com/ivan-hc/AM) catalog**

`am -i pawse`, or `appman -i pawse` without root.

### Android

A native app for the music on the phone and on your servers, Android 8.0 and up, about 30 MB (15 MB on 32-bit phones). It shares the desktop's decoder, library, server clients, equalizer, themes and spectrum, so formats, tags and gapless playback behave the same.

<img alt="Pawse on Android: albums, the player, synced lyrics, the equalizer" src=".docs/screenshots/android.jpg" width="840">

- Albums, artists, genres, tracks and playlists with the desktop's sorts and layouts; playlist files, covers, groups and merging; a tag editor for tracks and albums.
- Gapless playback, crossfade, volume normalization, a parametric equalizer, sleep timer, and a queue you can reorder.
- Synced and karaoke lyrics from tags and `.lrc` files, every spectrum style, all themes and all 20 languages.
- Plays in the background with notification, lock-screen and headset controls, and rests when paused.
- Plays from Jellyfin, Subsonic and Navidrome, DLNA servers and torrents, and brings in Spotify and YouTube Music libraries. A network cache keeps what you heard for offline listening; playback goes on through dead spots and from Wi-Fi to mobile data.
- Web lyrics, covers, artist photos and headphone profiles; scrobbling to Last.fm, Libre.fm, ListenBrainz and your own servers.
- Asks for access to audio files and nothing else. It goes online for the servers and services you connect and, unless you switch them off, for lyrics and artist photos. Passwords and tokens are sealed with the phone's keystore. Android does not count **APE and DSD files, cue sheets, folder covers and `.lrc` files** as audio; Settings → Library → *Read all files* adds them.
- Plays on AirPlay speakers, Chromecast and DLNA devices, and moves between them and the phone in mid-track. A web remote for the browser on your computer, off until you turn it on.
- Radio, mixes and genres by sound, analysed on the phone while it charges; chords, notes and MIDI files of a track, with every instrument if the phone has the memory; covers in 3D. The models for this are downloaded only after asking. 32-bit phones go without what needs a model.
- Bit-perfect output to a USB DAC on Android 14 and up, where the phone and the DAC offer it. Not yet tried with a real one.
- Updates itself from this repository's releases, after checking them and asking you.
- [What works and how it was tested](.docs/android-parity.md), feature by feature.

There are no releases yet. Take the APK from the latest [test build](https://github.com/CodePls302/pawse/actions/workflows/test-build.yml) (`pawse-android-arm64-v8a` for any current phone; needs a GitHub login) or [build it](.docs/building.md#android). Test builds update each other and keep your library and settings.

## Building from source

Platform prerequisites and step-by-step instructions: [Building](.docs/building.md).

## License

Licensed under the [MIT License](LICENSE).
