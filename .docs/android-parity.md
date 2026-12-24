# Android parity

What the desktop app can do, and where the Android app stands. One row per feature, taken
from the desktop's screens, menus, settings (`UserSettings`) and README. A row is **done**
only once it was seen working in a release build on an emulator or a phone; how far the
testing went is in the pull request that set it.

| Status | Meaning |
|---|---|
| done | Works |
| stage 1 | Everything that works on the phone without a network |
| stage 2 | Needs the network: servers, streaming, web lyrics and pictures, scrobbling |
| stage 3 | Casting, web remote, on-device models, MIDI, 3D covers, USB output, updater |
| n/a | Not possible or not meaningful on Android, with the reason |

`python3 scripts/android-parity.py` prints the counts and checks the format.

## Library

| Feature | Status | On Android |
|---|---|---|
| Local music, rescans when files change | done | MediaStore says what exists, the desktop's indexer reads the tags |
| FLAC, ALAC, AAC, MP3, WAV, AIFF, Vorbis, Opus | done | Desktop decoder |
| APE, DSD (DSF, DFF), cue sheets | done | Need *Read all files*: Android does not count them as audio |
| MKV, CAF, ADPCM, MP1, MP2 | stage 1 | |
| Removable storage that comes and goes | done | Hidden while the card is out, likes and playlists stay |
| Choosing which folders belong to the library | stage 1 | |
| Albums as a cover grid | done | |
| Albums as a list | stage 1 | |
| Album sorts (artist, title, year; both directions) and section headers | stage 1 | |
| Album row details (year, genre, artist: shown or hidden) | stage 1 | |
| Artists as a list | done | |
| Artists as a grid of covers | stage 1 | |
| Artist sorts (name, track count) and section headers | stage 1 | |
| Artist grouping by album artist or track artist | stage 1 | |
| Artist page with albums and tracks | done | |
| Genres tab, its sorts and genre pages | stage 1 | |
| All tracks, with every sort in both directions | stage 1 | Four sorts, one direction each so far |
| Liked tracks and their order | stage 1 | The list is there, reordering is not |
| Track columns: artist, album, year, unavailable tracks | stage 1 | |
| Search across artists, albums and tracks | done | |
| Fuzzy search ranking | stage 1 | |
| Track menu: play, queue, playlist, like, go to album and artist | done | |
| Track details (codec, rate, depth, size, path) | stage 1 | |
| Show the file in the file manager | n/a | Android has no way to open another app at a given file; Track details shows the path to copy |
| Tag editor for one track, with all tags | stage 1 | |
| Tag editor for a whole album | stage 1 | |
| Replace or remove embedded covers | stage 1 | |
| Folder covers | done | With *Read all files* |
| Spectral graph of a track | stage 1 | On the desktop it follows the pointer; here it belongs in Track details |
| Jellyfin, Subsonic and Navidrome servers | stage 2 | |
| DLNA media servers | stage 2 | |
| Torrents and magnet links | stage 2 | |
| Spotify library | stage 2 | |
| YouTube Music library | stage 2 | |
| Network cache, its size and saving albums into it | stage 2 | |
| Moving a server album into the local library | stage 2 | |
| Artist photos and biography | stage 2 | |
| Drag and drop of files onto the window | n/a | There is no window to drop on; files are opened and shared into the app instead (below) |
| Opening an audio or playlist file from another app | stage 1 | Android's counterpart of file associations and drops |

## Playlists

| Feature | Status | On Android |
|---|---|---|
| Create, rename, delete, add and remove tracks | done | |
| Reorder tracks | stage 1 | |
| Import `.m3u`, `.m3u8` and `.pls` | stage 1 | |
| Export `.m3u8` | stage 1 | The desktop has no export button; asked for on Android, where files are hard to reach otherwise |
| Folder playlists that follow files in the music folders | stage 1 | |
| Playlist header: cover mosaic, count, total time, top artists | stage 1 | |
| Custom playlist cover | stage 1 | |
| Pinned playlists | stage 1 | |
| Playlist groups that fold | stage 1 | |
| Merge two playlists with filters | stage 1 | |
| Theme and spectrum per playlist | stage 1 | |
| Live waveform beside the playing playlist | stage 1 | |
| Filter the playlist list | stage 1 | |
| Import and sync of server playlists | stage 2 | |

## Playback

| Feature | Status | On Android |
|---|---|---|
| Gapless playback, sample exact | done | |
| Click-free pause and resume | done | The mixer fades |
| Shuffle, repeat all, repeat one | done | |
| Stop after the current track | stage 1 | |
| Queue: view, jump, remove, move, clear | done | |
| Spotify-style queue ("Next in queue", "Next from") | stage 1 | |
| Queue deduplication | stage 1 | |
| Asking before a hand-made queue is replaced | stage 1 | |
| Save the queue as a playlist | stage 1 | |
| Queue and position restored at launch | done | |
| Crossfade with albums kept gapless | stage 1 | |
| Volume normalization from ReplayGain tags | done | |
| Volume normalization by measuring untagged tracks | stage 1 | |
| Sleep timer, end of track, fade-out | stage 1 | |
| Automatic sleep timer at night | stage 1 | |
| Volume control | done | The phone's volume keys and slider |
| Media keys, lock screen, headset, notification | done | Media session |
| Sound-based radio, queue mixes, autoplay | stage 3 | |
| Similar tracks, how familiar they are | stage 3 | |
| Genres detected from the sound | stage 3 | |
| AirPlay, Chromecast and DLNA renderers | stage 3 | |
| Bit-perfect, exclusive output | stage 3 | USB DACs, through Android 14's bit-perfect mixer or a USB driver of our own |
| Bit-perfect indicator and its explanation | stage 3 | |
| Output device picker | stage 3 | Android's own output switcher is in the media notification; choosing a USB DAC comes with bit-perfect output |

## Equalizer

| Feature | Status | On Android |
|---|---|---|
| On and off, bands, live while playing | done | Ten fixed bands so far |
| Parametric bands: peak and shelves, frequency, gain, Q | stage 1 | |
| Response curve | stage 1 | |
| Automatic preamp | stage 1 | |
| Equalizer APO import and export | stage 1 | |
| Headphone profiles from AutoEq | stage 2 | |

## Lyrics

| Feature | Status | On Android |
|---|---|---|
| From tags and `.lrc` files, with a source switch | stage 1 | |
| Synced: follow, tap to seek | stage 1 | |
| Word-timed lines (Enhanced LRC) and karaoke fill | stage 1 | |
| Size, bold, italic, dim other lines, blur, wave | stage 1 | |
| From the web (BiniLyrics, LRCLIB, lrcmux), preference, saving as `.lrc` | stage 2 | |
| From a media server | stage 2 | |

## Look

| Feature | Status | On Android |
|---|---|---|
| Light and dark, following the system | done | |
| All bundled themes | stage 1 | |
| Adaptive theme from the cover | stage 1 | An approximation so far; the desktop generates it from the chosen theme |
| Font size | stage 1 | On top of the system's font size |
| App font | stage 1 | The desktop looks fonts up on the system; Android has no installable fonts, so free ones have to be bundled or picked as a file |
| 20 UI languages | stage 1 | |
| Cover view with artist, progress and controls | stage 1 | |
| Full-screen cover view without system bars | stage 1 | |
| Blurred cover behind the app, its strength | stage 1 | |
| Now-playing third line: format, album, year or nothing | stage 1 | |
| Hide repeat and shuffle, time labels, row durations, row buttons | stage 1 | |
| Hide the Genres, Liked, Playlists and Tools entries | stage 1 | |
| Spectrum in the player | done | One style so far |
| Spectrum styles: cover, silhouette, zones, analyzer, Monstercat, SoundCloud, Gutter, Braindance | stage 1 | |
| 3D wavetrain spectrum: ridges, ribbon, mesh | stage 1 | |
| Spectrum colour, height, tilt, smoothing, frame rate | stage 1 | |
| Spectrum quick menu while music plays | stage 1 | |
| Frequency readout in the measuring styles | stage 1 | By touch instead of the pointer |
| Spectrum backdrop, its blur and intensity | stage 1 | |
| Reduced motion | stage 1 | Follows Android's *Remove animations* |
| 3D cover art: jewel case, vinyl, floppy, cube, cassette | stage 3 | |

## Tools

| Feature | Status | On Android |
|---|---|---|
| AI prompt from the library and the listening history | stage 1 | |
| Playlist from the AI's answer | stage 1 | |
| Listening history | stage 1 | |
| Covers: save an album's cover next to its files | stage 1 | With *Read all files* |
| Covers: search the web for missing ones | stage 2 | |
| Chords and notes of a track, MIDI export | stage 3 | |
| Transcription of every instrument (YourMT3+) | stage 3 | |

## Services and system

| Feature | Status | On Android |
|---|---|---|
| Scrobbling to Last.fm, Libre.fm, ListenBrainz | stage 2 | |
| Scrobbling to a media server | stage 2 | |
| Local CSV scrobble log | stage 2 | Shares the scrobbler's queue and rules |
| Rewrite rules and presets | stage 2 | |
| Loved tracks: send and import | stage 2 | |
| Web remote | stage 3 | |
| Automatic updates | stage 3 | The APK is checked and handed to Android's installer |
| Keyboard shortcuts | stage 1 | For tablets, Chromebooks and TV boxes |
| Onboarding: theme, language, music | stage 1 | |
| Settings that survive an update | done | |
| Version, repository, feedback | stage 1 | The version is shown |
| Open at login, one instance | n/a | Android starts apps on demand and keeps one process |
| Tray icon, closing to the tray | n/a | There is no tray; the media notification does its job and is done |
| Mini player window, always on top | n/a | The mini player bar, the notification and the lock screen take its place; Android reserves floating windows for calls, video and maps |
| Window placement, title bar, window buttons | n/a | Android owns the window |
| Application menu | n/a | macOS only |
| Hog mode and device pickers in the title bar | n/a | See bit-perfect output |
| PipeWire check at startup | n/a | Linux audio setup |
| Discord status | n/a | It goes through the Discord desktop client's local socket; Discord for Android offers no such interface and its Social SDK needs an approved app and a sign-in |
| Reveal data folder, log file | n/a | App storage is private; logs go to logcat |
