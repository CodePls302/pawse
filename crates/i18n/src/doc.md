# i18n

The hardcoded translation tables and the active language, for both apps. Which language that
is gets decided elsewhere: `pawse::localization` on the desktop, `pawse_android`'s settings on
the phone.

## Files

- `lib.rs` — `Strings` (the schema), `lang!`, `languages!`, `Lang`, the accessor methods, the
  active-language atomic, `text`. `<code>.rs` — one `pub static <CODE>: Strings` each.
- The other files are feature tables: a struct, a `static` per language (all 20 in one file)
  and a `*_strings()` picker.
- `named.rs` — `named!`, which declares a table and its `get`, the lookup by field name.

## Translations

- `tr().key.clone()` is allocation-free (`SharedString::new_static`) and fine in `render`.
  Text with runtime values is a `*_t` field with positional `{}`, read through a method
  (`disc`, `n_tracks`, `size`, `failed_*`, the feature tables' own); those allocate, so cache
  them off the render path. `fill` pairs arguments with `{}` in order and silently drops any
  mismatch: a translation cannot reorder arguments and must keep the English count of `{}`.
  Only `cast`, `playlist_import`, `bit_perfect` and `equalizer` test this.
- The compiler enforces completeness: `lang!` is a full struct literal, `Lang::strings` and
  each `*_strings()` are exhaustive matches. `lang!` takes `plural:` and `reveal_folder:`
  first, then keys in any order.
- Adding a string: a field in `Strings` and a line in every `<code>.rs`. Adding a language:
  `<code>.rs`, a `languages!` row, a static and `for_lang` arm in each feature
  table, and the `twenty_languages` test.
- `plural:` is a CLDR family per language (`OneOther`, `EastSlavic`, `Polish`, `Czech`) used
  only by `n_tracks` (`n_tracks_one/few/other`); no other count is pluralized.
- Per-language non-text fields: `plural`, `decimal_separator` (only `size`) and
  `reveal_folder` as `(mac, win, other)`, picked by `cfg` in `lang!`. The other per-OS text,
  `CastStrings::unreached_hint`, is picked by `cfg!` in its method.
- The persisted form of a language is `code()`; `index()` is only the atomic's encoding and
  follows the `languages!` order. `display_name` is an endonym, not localized.
  `from_locale` reads only the language prefix and falls back to English, so `zh` is the
  Simplified table and `pt` is Brazilian Portuguese.
- `view_menu.rs`' `a_to_z` / `z_to_a` follow the language's own alphabet where it has one
  (`А–Я`, `A–Ö`). `artist_card_strings_for(lang)` takes the language explicitly; the other
  pickers read `active()`.
- `text("play")` and `text("tools.timer_start")` find a string by name for the Android app,
  whose Java half cannot reach a field. A test in `pawse_android` looks up every name the Java
  sources use, so a renamed field fails there and not on somebody's phone. `text` links in
  each table it lists; a table only the desktop needs stays out.

## Decisions

Owner's calls; ask before changing.

- Hardcoded compile-time tables, no runtime resource files — the compiler checks
  completeness for every language.
- Long, feature-specific texts get their own table in their own file, not new fields in
  `Strings` — keeps the per-language files small.
