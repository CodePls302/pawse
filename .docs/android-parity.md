# Android parity

What the desktop app can do, and where the Android app stands. One row per feature, taken
from the desktop's screens, menus, settings (`UserSettings`) and README. A row is **done**
only once it was seen working in a release build on an emulator or a phone; how far the
testing went is in the pull request that set it.

| Status | Meaning |
|---|---|
| done | Works |
| untested | Built, but not seen working: an emulator lacks the hardware for it |
| n/a | Not possible or not meaningful on Android, with the reason |

`python3 scripts/android-parity.py` prints the counts and checks the format.

![Pawse on Android online: servers, an album from one, playing it, its lyrics, scrobbling](screenshots/android-online.jpg)

![Pawse on Android, the rest: where to play, a 3D cover, recommendations, chords and notes, the web remote, updates](screenshots/android-extras.jpg)

## Library

| Feature | Status | On Android |
|---|---|---|
| Local music, rescans when files change | done | MediaStore says what exists, the desktop's indexer reads the tags |
| FLAC, ALAC, AAC, MP3, WAV, AIFF, Vorbis, Opus | done | Desktop decoder |
| APE, DSD (DSF, DFF), cue sheets | done | Need *Read all files*: Android does not count them as audio |
| MKV, CAF, ADPCM, MP1, MP2 | done | `.mka`, `.caf`, `.mp1` and `.mp2` with *Read all files*, under their file name: they have no tags the indexer reads. A mono MP1 does not decode, a Symphonia bug the desktop shares |
| Removable storage that comes and goes | done | Hidden while the card is out, likes and playlists stay |
| Choosing which folders belong to the library | done | All music on the phone, or only from chosen folders |
| Albums as a cover grid | done | |
| Albums as a list | done | |
| Album sorts (artist, title, year; both directions) and section headers | done | |
| Album row details (year, genre, artist: shown or hidden) | done | |
| Artists as a list | done | |
| Artists as a grid of covers | done | |
| Artist sorts (name, track count) and section headers | done | |
| Artist grouping by album artist or track artist | done | |
| Artist page with albums and tracks | done | |
| Genres tab, its sorts and genre pages | done | |
| All tracks, with every sort in both directions | done | |
| Liked tracks and their order | done | Reordered by dragging |
| Track columns: artist, album, year, unavailable tracks | done | In the row's second line. Tracks whose file is gone are dimmed or hidden |
| Search across artists, albums and tracks | done | |
| Fuzzy search ranking | done | |
| Track menu: play, queue, playlist, like, go to album and artist | done | |
| Track details (codec, rate, depth, size, path) | done | |
| Show the file in the file manager | n/a | Android has no way to open another app at a given file; Track details shows the path to copy |
| Tag editor for one track, with all tags | done | Android asks before each change unless *Read all files* is on |
| Tag editor for a whole album | done | |
| Replace or remove embedded covers | done | |
| Folder covers | done | With *Read all files* |
| Spectral graph of a track | done | On the desktop it follows the pointer; here it is in Track details |
| Jellyfin, Subsonic and Navidrome servers | done | Settings → Servers. The same song on several servers and on the phone is one track, and playback moves to another copy when a server drops out |
| DLNA media servers | done | Found on the network or added by address. Seen against a small server of our own, not against a NAS |
| Torrents and magnet links | done | Off until turned on, and not on metered networks unless allowed. Seen with our own tracker and seeder |
| Spotify library | done | Signs in through the browser, with your own client ID as on the desktop. Seen against a mock account; the sound comes from YouTube Music and was real |
| YouTube Music library | done | The cookie is pasted: Android keeps apps out of the browser. Seen against a mock account. What YouTube does not hand out directly does not play, as there is no yt-dlp here |
| Network cache, its size and saving albums into it | done | |
| Moving a server album into the local library | done | Without *Read all files* the cover goes into the music files instead of `cover.jpg`, and albums cut by a cue sheet need it |
| Artist photos and biography | done | Facts from MusicBrainz, photo from Deezer |
| Drag and drop of files onto the window | n/a | There is no window to drop on; files are opened and shared into the app instead (below) |
| Opening an audio or playlist file from another app | done | *Open with* and *Share*, Android's counterpart of file associations and drops |

## Playlists

| Feature | Status | On Android |
|---|---|---|
| Create, rename, delete, add and remove tracks | done | |
| Reorder tracks | done | |
| Import `.m3u`, `.m3u8` and `.pls` | done | |
| Export `.m3u8` | done | The desktop has no export button; on Android, files are hard to reach otherwise |
| Folder playlists that follow files in the music folders | done | Off until turned on under Settings → Library. *Read all files* finds those that Android itself does not list |
| Playlist header: cover mosaic, count, total time, top artists | done | |
| Custom playlist cover | done | |
| Pinned playlists | done | |
| Playlist groups that fold | done | |
| Merge two playlists with filters | done | |
| Theme and spectrum per playlist | done | |
| Live waveform beside the playing playlist | done | |
| Filter the playlist list | done | |
| Import and sync of server playlists | done | |

## Playback

| Feature | Status | On Android |
|---|---|---|
| Gapless playback, sample exact | done | |
| Click-free pause and resume | done | The mixer fades |
| Shuffle, repeat all, repeat one | done | |
| Stop after the current track | done | |
| Queue: view, jump, remove, move, clear | done | |
| Spotify-style queue ("Next in queue", "Next from") | done | |
| Queue deduplication | done | |
| Asking before a hand-made queue is replaced | done | |
| Save the queue as a playlist | done | |
| Queue and position restored at launch | done | |
| Crossfade with albums kept gapless | done | |
| Volume normalization from ReplayGain tags | done | |
| Volume normalization by measuring untagged tracks | done | Measured on first play, then remembered |
| Sleep timer, end of track, fade-out | done | |
| Automatic sleep timer at night | done | |
| Volume control | done | The phone's volume keys and slider |
| Media keys, lock screen, headset, notification | done | Media session |
| Sound-based radio, queue mixes, autoplay | done | Off until turned on under Settings → Recommendations, which fetches a 33 MB model after asking. The library is analysed on the phone while it charges, or when started by hand. 64-bit phones with Vulkan only |
| Similar tracks, how familiar they are | done | As above |
| Genres detected from the sound | done | As above |
| AirPlay, Chromecast and DLNA renderers | done | Under the output button of the player; the music can move between devices and the phone while it plays, also with the screen off. AirPlay 1 seen with a real software receiver (shairport-sync), AirPlay 2, Chromecast and DLNA with small ones of our own, none with a bought device |
| Bit-perfect, exclusive output | untested | For USB DACs, through Android 14's bit-perfect mixer attributes; off until turned on under Settings → Playback. Needs a phone and a DAC that offer them. Integer output was seen on the emulator's speaker, the way past the mixer was not |
| Bit-perfect indicator and its explanation | done | Shown while bit-perfect output is on. Seen saying why it is not available; the good case needs a DAC |
| Output device picker | untested | In the same sheet as the network devices, once the phone has more than one output, which the emulator does not. Android's own switcher is in the media notification |

## Equalizer

| Feature | Status | On Android |
|---|---|---|
| On and off, bands, live while playing | done | |
| Parametric bands: peak and shelves, frequency, gain, Q | done | |
| Response curve | done | |
| Automatic preamp | done | |
| Equalizer APO import and export | done | |
| Headphone profiles from AutoEq | done | |

## Lyrics

| Feature | Status | On Android |
|---|---|---|
| From tags and `.lrc` files, with a source switch | done | `.lrc` files need *Read all files* |
| Synced: follow, tap to seek | done | |
| Word-timed lines (Enhanced LRC) and karaoke fill | done | |
| Size, bold, italic, dim other lines, blur, wave | done | The blur needs Android 9 |
| From the web (BiniLyrics, LRCLIB, lrcmux), preference, saving as `.lrc` | done | |
| From a media server | done | Seen with Navidrome |

## Look

| Feature | Status | On Android |
|---|---|---|
| Light and dark, following the system | done | |
| All bundled themes | done | Secondary text is made easier to read where a theme has it too faint for a phone |
| Adaptive theme from the cover | done | The desktop's own colour maths |
| Font size | done | On top of the system's font size |
| App font | done | Nine free fonts, bundled, or a font file of one's own. The desktop looks fonts up on the system, which Android does not offer |
| 20 UI languages | done | Seen in English, German, Russian and Japanese; a test covers the rest |
| Cover view with artist, progress and controls | done | |
| Full-screen cover view without system bars | done | |
| Blurred cover behind the app, its strength | done | |
| Now-playing third line: format, album, year or nothing | done | |
| Hide repeat and shuffle, time labels, row durations, row buttons | done | Rows have one menu button, so there is nothing more to hide |
| Hide the Genres, Liked, Playlists and Tools entries | done | |
| Spectrum in the player | done | |
| Spectrum styles: cover, silhouette, zones, analyzer, Monstercat, SoundCloud, Gutter, Braindance | done | |
| 3D wavetrain spectrum: ridges, ribbon, mesh | done | |
| Spectrum colour, height, tilt, smoothing, frame rate | done | |
| Spectrum quick menu while music plays | done | |
| Frequency readout in the measuring styles | done | By touch instead of the pointer |
| Spectrum backdrop, its blur and intensity | done | |
| Reduced motion | done | Follows Android's *Remove animations* |
| 3D cover art: jewel case, vinyl, floppy, cube, cassette | done | Off until turned on under Settings → Now playing. Turns with the finger, moves with the beat, and draws only while it is visible and moves |

## Tools

| Feature | Status | On Android |
|---|---|---|
| AI prompt from the library and the listening history | done | |
| Playlist from the AI's answer | done | |
| Listening history | done | |
| Covers: save an album's cover next to its files | done | With *Read all files* |
| Covers: search the web for missing ones | done | Saving needs *Read all files* |
| Chords and notes of a track, MIDI export | done | Tools → Chords & MIDI, or the menu of a track |
| Transcription of every instrument (YourMT3+) | done | Fetches a 181 MB model after asking. Needs a 64-bit phone with 800 MB of free memory, and says so where that is missing |

## Services and system

| Feature | Status | On Android |
|---|---|---|
| Scrobbling to Last.fm, Libre.fm, ListenBrainz | done | Seen against mock services, sign-in included. Last.fm needs a build with an API key, as on the desktop |
| Scrobbling to a media server | done | Seen with Navidrome (plays, likes) and Jellyfin (likes, all it takes) |
| Local CSV scrobble log | done | Kept in the app, exported through the save dialog |
| Rewrite rules and presets | done | |
| Loved tracks: send and import | done | Real with Navidrome and Jellyfin, against mocks for Last.fm and the others |
| Web remote | done | Off until turned on. Only reachable from Wi-Fi or a cable, not from the mobile network, and without a password, as on the desktop. Seen with an HTTP client, not in a browser |
| Automatic updates | done | Looks at the releases of this repository when the app is opened. Fetches one when asked to, checks digest, package, signature and version, and hands it to Android's installer. Seen against a mock of GitHub, as there is no release yet |
| Keyboard shortcuts | done | For tablets, Chromebooks and TV boxes. Listed under Settings → Help |
| Onboarding: theme, language, music | done | One page |
| Settings that survive an update | done | |
| Version, repository, feedback | done | |
| Open at login, one instance | n/a | Android starts apps on demand and keeps one process |
| Tray icon, closing to the tray | n/a | There is no tray; the media notification does its job and is done |
| Mini player window, always on top | n/a | The mini player bar, the notification and the lock screen take its place; Android reserves floating windows for calls, video and maps |
| Window placement, title bar, window buttons | n/a | Android owns the window |
| Application menu | n/a | macOS only |
| Hog mode and device pickers in the title bar | n/a | See bit-perfect output |
| PipeWire check at startup | n/a | Linux audio setup |
| Discord status | n/a | It goes through the Discord desktop client's local socket; Discord for Android offers no such interface and its Social SDK needs an approved app and a sign-in |
| Reveal data folder, log file | n/a | App storage is private; logs go to logcat |
