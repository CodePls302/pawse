//! A prompt about the listener's own taste for any AI chat, and the playlist in its answer.

pub mod answer;
pub mod builder;
pub mod options;
pub mod taste;
pub mod template;

pub use builder::build_prompt;
pub use options::{
    DEFAULT_COUNT, Detail, Mode, Period, PromptOptions, RELEASE_PERIODS, language_name,
};
