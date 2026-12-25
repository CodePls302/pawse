# ui_resources

The desktop's UI data: embedded icon SVGs and handing the bundled themes to
`gpui-component`. The translation tables and the theme files themselves are in the `i18n` and
`look` crates, which know nothing of gpui, because the Android app uses them too; `i18n` is
re-exported here.

Not here: resolving the saved language and announcing a change (`pawse::localization`,
`pawse/src/doc.md`), applying a theme to the window (`settings_store.rs`), drawing the icons
(`ui_components/src/doc.md`).

## Files

- `assets.rs` — `Assets`, the gpui `AssetSource` over `assets/icons/**` (rust-embed); a
  missing path is an error, not `Ok(None)`. Passed to `Application::with_assets`.
- `themes.rs` — `register_bundled_themes(cx, on_loaded)`: writes the bundled theme JSON to
  `data_dir()/pawse/themes/` and registers that folder with `ThemeRegistry`.
- `build.rs` — `rerun-if-changed` for everything under `assets/`.
- `assets/` — only `icons/` is embedded. `app-icon/` and `pawse.svg` (the master it is
  generated from, `scripts/gen-icons.sh`) are read by path from `crates/pawse/Cargo.toml`
  (cargo-packager), `crates/pawse/build.rs` (winresource) and the Flatpak files.

## Assets and themes

- `build.rs` is load-bearing: rust-embed does not watch the folder, so without it a new icon
  compiled into nothing and rendered blank. Check an embed with
  `grep -a "icons/<name>.svg" target/<profile>/pawse`.
- A new theme needs its JSON in `look/themes/` and a row in `look::themes::BUNDLED`.
- The bundled files are rewritten on every launch; edits to them in the data dir do not
  survive. `ThemeRegistry::watch_dir` loads the folder in a spawned task, then calls
  `on_loaded` once. `pawse` re-applies the saved theme there, because the registry is empty
  until that task has run.
