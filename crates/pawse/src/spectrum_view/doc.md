# spectrum_view

The spectrum in Cover view: one `SpectrumView` entity, held by `CoverModeView`, that reads the
active target's `SignalTap`, runs `spectrum::Analyzer` once per frame and paints one of the
styles into whatever box the cover view gives it. The same entity is the window's only
spectrum feed: the blurred backdrop behind the whole window and the mini spectrum in the
playlist header read its analyzer instead of running their own. Also its group of
settings and the Cover view quick menu.

Not here: the analysis itself (`spectrum/src/doc.md`), the tap and its latency
(`audio_output/src/doc.md`, "Signal tap"), where the box sits in the cover stack and how
big it is (`pawse/src/doc.md`, "Cover mode and backdrop"), the toggle under Full
screen (`main_view.rs`, `pawse/src/doc.md`, "Main view").

## Files

- `mod.rs` — `SpectrumView`: frame loop, tap hand-over, latency refresh, settings, hover,
  the consumers outside Cover view (`set_consumer`, `mark_painted`, `paint_into`) and
  `shared` (the feed of the newest main window, a weak global); `placement` (overlay on
  the cover, block in the stack or strip along the view's bottom, each with its gap and
  height range) and the layout constants the cover view uses.
- `look::spectrum_paint` — the styles drawn with paths, quads and lines of text; label
  formatting; `fold_bars` / `bar_range` / `monstercat_filter`, which the backdrop reuses.
  `look::wavetrain` — the 3D ones. `paint.rs` — the gpui window behind their `Canvas`.
- `backdrop.rs` (its shapes in `look::backdrop`) — `SpectrumBackdrop`, the soft spectrum behind the whole window:
  `shape` (Rise, Mirror, Radial per style), `glows` (bars to soft boxes), `Fade`
  (its show / hide envelope). Pure parts unit-tested.
- `mini.rs` — `MiniSpectrumOverlay` and `MiniSlot`, a crisp small copy for page headers
  that sits outside `LibraryView`'s `view_cache`; `mini_style` (the style it draws for the
  user's), `available`, `placeholder`, `clear_on_prepaint`. Pure parts unit-tested.
- `quick_menu.rs` — the Cover view quick menu: style, colour, height, smoothing,
  backdrop on / off, font.
- `settings.rs` — `settings_group`: Style, Tilt, Smoothing, Frame rate, Backdrop (switch,
  blur and intensity sliders, `BackdropSliders`); Appearance shows it right under Cover
  view.

## Frame loop

- `set_wanted(true)` starts a task that calls `tick` and sleeps what it returns: to the
  next `frame_grid` tick while anything moves (`FASTEST`, `FAST` or `SLOW` by the Frame
  rate setting, `SLOWEST` with reduce motion), 250 ms when the tap has nothing new and the
  analyzer has settled. Karaoke wakes on the same `SLOW` ticks, so at 30 fps their frames
  coincide instead of adding up, and at 60 or 120 every karaoke frame is a spectrum frame;
  position ticks and the lyrics autoscroll animation still draw frames of their own. The
  ballistics run on the measured `dt`, so the curve moves at the same speed at any rate.
- An unfocused window takes `FAST` instead of `FASTEST`, matching the rest of the window:
  gpui's unfocused cap (`main.rs`) throttles only `on_next_frame` requests, never a timer's
  notify. Render records `is_window_active`; an activation change refreshes the window,
  so the record follows even a settled spectrum.
- The ticks are timers, not the display link: a frame is drawn on the first refresh after
  its notify, so 120 fps shows only on a 120 Hz screen and on a 60 Hz one costs double for
  nothing.
- The settled state drops the timer task and deactivates the tap completely once playback
  is paused/stopped (`sleeping`), waking immediately via `engine_event_bus` (`Playing`,
  `Loaded`, `CrossfadeStarted`) or `CastState`: zero timer wakeups while paused. While
  playing with no samples yet (buffering), it polls at 250 ms without notifying. "Settled"
  skips peaks and zone levels when no active consumer draws them (and uses the backdrop's
  own visible floor when only the backdrop is active). `set_wanted(false)` with no
  consumers drops the task, deactivates the tap and resets the curve.
- Native `observe_window_visibility` stops the loop and deactivates the tap the instant
  the window is hidden, minimized, occluded or on a sleeping display, resuming on
  `WindowVisibility::Visible`. `observe_window_activation` keeps `window_active` accurate
  even outside Cover view. As a fallback on platforms without occlusion notifications,
  consumers stamp `note_paint_requested` / `mark_painted` so an unpainted request older
  than `HIDDEN_AFTER` drops to 250 ms polling.
- Every notify redraws the window from the root down to this view: the main view, the
  cover view and the spectrum render each frame, while the cached header, footer, lyrics
  and queue panels are replayed (`pawse/src/doc.md`, "Cached blocks").
- The cover view calls `set_wanted` from its render with "cover view active, spectrum on,
  a track, a tap" (a no-op unless the value changes), and with `false` from
  `set_active(false)`: an inactive cover view is not rendered, so its render could never
  stop the loop. Dropping the view deactivates the tap too.
- Every tick asks `Player::signal_tap` again: casting to AirPlay swaps to that output's tap,
  a renderer has none. The old tap is deactivated (its writer stops copying) before the new
  one is activated.
- While audio flows through the local `Output`'s tap, `Output::refresh_tap_latency` runs
  every 3 s on the background executor (CoreAudio property reads), so a device switch is
  picked up; a paused or settled spectrum asks nothing.
- The point count follows the plot width measured in the last prepaint (one point per 3 px
  for the minimal styles, 2 px for zones and analyzer). The silhouette's strip spans the
  whole view, so it spreads at most `SILHOUETTE_POINTS` over it: at 1/3-octave smoothing
  more points add work every frame, not detail.
- Zone readouts are re-formatted at most every 125 ms, and only for the analyzer style.

## Consumers outside Cover view

- The loop runs while Cover view wants the spectrum (`set_wanted`) or any consumer is
  registered (`set_consumer(id, Some(width))`); the last one leaving stops it, deactivates
  the tap and resets the analyzer, as before. There is never a second analyzer or tap
  reader: the backdrop and the mini spectrum observe the entity and redraw on its
  notifies.
- With Cover view not wanting it, the loop ticks on `frame_grid::SLOW` (30 fps) while
  focused and steps down to `frame_grid::SLOWEST` (15 fps) when unfocused or under reduce
  motion; the point count follows the widest mini spectrum (`mini_style`'s step), or
  `BACKDROP_POINTS` (64) when only the backdrop is active. `Analyzer::update_with` skips
  zone integrals and peak tracking whenever no active consumer uses them.
- Consumers stamp `note_paint_requested` / `mark_painted`, and paused or hidden windows
  stop the timer loop and deactivate the tap completely (zero wakeups).
- `shared` is a weak global set by every new `SpectrumView`: the playlist hero checks
  `available` through it, and a closed window takes its feed along.

## Backdrop (`backdrop.rs`)

- `MainView` shows it while `spectrum_backdrop` is on (default on, togglable in Settings →
  Appearance → Spectrum and in Cover view's quick menu), motion is not reduced, and not in
  Cover view with the spectrum toggled on (the real spectrum is drawn there). It is shown
  on every screen, Settings and Tools included, above the cover backdrop and under
  everything else. While shown `MainView` eases its local chrome and content veil
  (`cover_backdrop::veil_for`) in lockstep with `SpectrumBackdrop::presence`, without
  touching `cover_backdrop::set_active` — so floating popups and dropdowns stay crisp and
  opaque unless the blurred cover-art backdrop itself is active.
- Blur is not a render pass: each bar is one gpui drop shadow (`paint_drop_shadows`),
  which the GPU draws as an analytic Gaussian of a rounded box (sigma = the blur
  setting). `bar_count` adapts to both width and blur sigma (`SLOT_PX.max(blur * 1.45)`,
  8 to 28 bars; 8 to 14 pairs for Radial) so high blurs do not stack redundant shadow quads
  over the same pixels. Bars and glows reuse owned buffers in place (zero per-frame heap
  allocations), and silent or sub-threshold frames (`bars_visibly_changed`) skip
  `cx.notify()` so quiet passages trigger no window redraws. Rising bars extend one blur
  below the window so their feet stay solid.
- Intensity scales the alpha (`opacity / 100 × (0.4 + 0.6 × level)`); the veil over
  content dims it further, so text stays readable at the default 50 % (blur 36) in light,
  dark and the Cyberpunk themes.
- Shape per style: SoundCloud is mirrored around a line under the middle, Dubstep Gutter
  glows on a ring around the centre, every other style rises from the bottom. Colour:
  the spectrum colour setting (Rainbow by position; SoundCloud's own orange under Theme;
  Braindance puts the highs in the HUD signal colour).
- Show / hide fades over 280 ms (`Fade`, a pure function of time, `request_animation_frame`
  while it moves; instant with reduce motion). Hiding gives the feed back at once; the
  fade-out paints the last bars read.

## Mini spectrum (`mini.rs`)

- Drawn by `paint::draw` through `SpectrumView::paint_into` in `mini_style`: styles with
  label rows, a scale or a cover to sit on become Silhouette, Dubstep Gutter (a disc that
  wants a square) becomes Monstercat, the rest are kept. Crisp, at the user's colour and
  height: it sits over the blurred backdrop without competing with it.
- To keep `LibraryView`'s `view_cache::full` intact at 30 fps, the playlist hero mounts a
  zero-notify `mini::placeholder` canvas that records its screen bounds and scroll
  `ContentMask` into a shared `MiniSlot`, while `LibraryView` mounts `clear_on_prepaint`
  at its root. `MiniSpectrumOverlay` sits as a sibling outside `LibraryView` in `MainView`,
  observes the feed and paints into `MiniSlot` under the captured mask without ever
  invalidating `LibraryView`'s cached track list. When the hero scrolls off screen or
  another tab/screen opens, the slot clears immediately and the feed consumer is released
  in the same frame.
- Below `MIN_WIDTH` it paints nothing and releases its consumer.

## Painting

- The canvas paints inside `entity.update`, so it reads the analyzer in place and paints
  text with the same `cx`; nothing is cloned per frame except the shaped labels and paths.
- Curves do not go through `PathBuilder`: lyon's fill and stroke tessellation was a third
  of the main thread's work per frame. `trace` flattens the curve itself (quadratics
  through the point midpoints, `FLATNESS`), the fill is a strip of trapezoids from the curve
  down to `Plot::floor` (the axis is monotonic, so they never overlap) and the stroke is a
  mitered ribbon (`MITER_MIN` limits the miter at sharp peaks), both pushed to `gpui::Path`
  as solid triangles.
- Accent is the theme's primary (the cover skin's accent when the dynamic theme is on);
  grid and labels use foreground and muted foreground. On the cover style the cover view
  measures the mean luma of the same bottom `COVER_FRACTION` of the thumbnail the curve
  lies on (`bottom_edge_luma`), once per thumbnail; above `COVER_LIGHT_LUMA` the ink is
  dark, else light. The curve is the accent itself; only when it would not read on that
  side is its OKLCh lightness moved, to at most `COVER_INK_DARK_MAX_L` or at least
  `COVER_INK_LIGHT_MIN_L`, and always `COVER_INK_GAP` away from the bottom's own
  lightness, so a mid-tone cover near the split still gets a near-white or near-black
  curve. Hue is kept, chroma as far as sRGB allows (`cover_ink`, `cover_skin::color`). The
  hover dividers and zone names stay black or white.
- Cover style spans the whole cover width. Near the bottom corners every point is held
  above the corner arc (`Plot::floor`, `COVER_RADIUS` less half the stroke) and the fill's
  bottom edge follows the same arcs: gpui clips to rectangles only, and the curve stays
  inside the rounded image because every point it bends through is inside it. The
  stroke skips the curve where it rests on an arc (`Plot::on_arc`: below the corner's
  centre and within one stroke width of its circle, measured radially because the arc
  turns vertical at the edge, where the flattening's sag is large in y): quiet ends would
  otherwise trace the rounded corners as two hooks. The straight floor between them keeps
  its line.
- Silhouette fills its strip and draws its hover labels inside the plot along the bottom,
  at the cover style's offsets in foreground ink: the footer or the window edge is right
  under it. Its baseline is the strip's bottom pixel row, so the edge does not clip it.
- The box height is the cover view's choice (`Block::fit`), so plot heights are what is
  left after each style's fixed label rows (`ZONES_PLOT`, `ANALYZER_PLOT`); the dB range
  always spans the plot.
- Labels never overlap on a narrow plot: a zone name or level is drawn only when it fits
  its zone with `LABEL_PAD` on each side ("LOW MID" spans one octave), a frequency tick
  only clear of the end labels, and the analyzer's legend only clear of the hover
  readout.
- Hover shows zone names and dividers (cover, silhouette) or the readout — frequency, note,
  level, zone (zones, analyzer). The analyzer's readout takes the right end of the legend row.
  The readout text is formatted on a new point or every 125 ms, like the zone levels, and
  only the hairline and dot follow the live curve: digits changing at frame rate cannot be
  read, and paint allocates no strings. Hover is set only by mouse moves and ends on
  `on_hover(false)` or when the pointer leaves the window (`MouseExitEvent`): gpui keeps
  the last position inside after the pointer leaves, so its next paint would report the
  strip on the window's bottom edge hovered again. Windows sends no such event, so render
  also drops the hover while `!is_window_hovered()` (not on macOS, where that flag means
  the window is active).
- A readout level below the bottom of the style's dB scale shows "—": the curve is pinned to
  the floor there, and leakage numbers like −170 dB only look like signal.
- dB values use the theme's mono font; zone names, Hz, dB and the legend are not translated.

## Decisions

Owner's calls; ask before changing.

- All four styles stay: On the cover, Silhouette (default), Zones, Analyzer.
- The backdrop is on by default (owner's request, 2026-12-14).
- Silhouette spans the whole view along its bottom (window edge to the side panel), right
  above the footer, with its labels inside the plot. In Full screen it runs on under the
  lyrics panel, never under the queue.
- The toggle lives in Cover view under Full screen (stacked, not side by side: beside it,
  it landed on the cover); every other setting is a group in Appearance, right under
  Cover view, and its description does not say where the toggle is.
- The toggle icon is static: animating it would redraw the whole window.
- Frame rate defaults to 60 fps, marked as recommended in the description; 120 is an
  opt-in for 120 Hz screens, and the description says what it costs.
- Cover style curve is the accent as is, relit only when unreadable (2026-10-18, chosen on
  real covers over black/white, an accent-tinted near-white and the cover's own hue).
