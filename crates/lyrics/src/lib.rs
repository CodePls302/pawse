mod parser;
#[cfg(feature = "web")]
mod web;
mod words;
mod writer;

pub use parser::{LyricLine, Lyrics, parse_lrc};
#[cfg(feature = "web")]
pub use web::{LyricsQuery, WebLyrics, fetch};
pub use words::{Backing, Word, locate_words};
pub use writer::to_lrc;
