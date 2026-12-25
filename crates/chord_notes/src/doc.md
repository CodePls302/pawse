# chord_notes

Chords, notes, key and tempo of an audio file, and what of them goes into a MIDI file: everything of the Chords & MIDI tool but its page. The desktop (`pawse/src/tools/chord_midi`) and the Android app share it, so nothing here knows a user interface.

Not here: the chord and note detection itself and the `.mid` encoder (`spectrum::harmony`, `spectrum::midi`); the YourMT3+ model and its download (`transcription`).

## Files

- `decode.rs` — decodes a file (with the offsets of a CUE sheet) and runs the analysis in one of two modes; progress with its stage, cancelling at every stage. At most 15 minutes of a file.
- `export.rs` — `ExportChoice`, the switches of the export, turned into `MidiExportOptions`; the proposed file name.
- `roll.rs` — what both piano rolls have in common: colours of the instruments, range of pitches, time formats.

## Decisions

- The caller names the model's directory and may limit the workers (`Neural`): each needs about 0.5 GB, which a phone may not have.
- The feature `multi_instrument` (default) brings YourMT3+ and `tract` in. The 32-bit Android build goes without: `AnalysisMode::MultiInstrumentAi` then fails with a message, and the app doesn't offer it.
- `spectrum` is taken without its vector kernels, so that the 32-bit Android build stays small. The desktop turns them on itself, and `transcription` does.
