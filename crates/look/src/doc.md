# look

How Pawse looks, without a UI toolkit: colours, the bundled themes, the adaptive theme and
everything the spectrum paints.

## Files

- `color.rs` — `Hsla` and `Rgba` (same meaning as gpui's), Oklch.
- `themes.rs`, `themes/*.json`, `build.rs` — the bundled theme files. The desktop gets them
  whole (`BUNDLED`). For the phone the build script boils each theme down to the 18 colours it
  draws with, and `theme` fills the gaps the way `gpui-component` does.
- `palette.rs` — what a cover's colours are. `scheme.rs` — moving a theme to them.
  `Theme::adapted` applies both to the phone's colours, `pawse::cover_skin` to gpui's.
- `canvas.rs` — the `Canvas` the painters draw on: triangles, quads, clipping, a line of text.
  The desktop puts it over a gpui window, the phone collects one vertex buffer.
- `spectrum_layout.rs` — where a style sits around the cover and how fast it falls.
- `spectrum_paint.rs` — the spectrum styles. `wavetrain.rs` — the 3D ones, with their history.
  `backdrop.rs` — the glow behind the app. `playlist_waveform.rs` — the wave beside the playing
  playlist.

A painter gets levels and geometry and keeps no clock: when to draw is the apps' business.
