//! List rows as the app's views want them.
//!
//! A list lives on this side; the view asks for a row when it scrolls into sight. The app
//! never holds more than a screenful of strings, whatever the size of the library.

/// Joins the fields of an encoded row. Never occurs in a tag: it is stripped on the way in.
pub const SEPARATOR: char = '\u{1f}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Track,
    Album,
    Artist,
    Playlist,
    Liked,
    Header,
}

impl Kind {
    fn code(self) -> char {
        match self {
            Kind::Track => 't',
            Kind::Album => 'a',
            Kind::Artist => 'r',
            Kind::Playlist => 'p',
            Kind::Liked => 'l',
            Kind::Header => 'h',
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub kind: Kind,
    pub id: i64,
    pub title: String,
    pub detail: String,
    /// 0 without a cover.
    pub cover: i64,
    /// Shown in place of the cover, e.g. a track number.
    pub lead: String,
    pub trail: String,
}

impl Row {
    pub fn new(kind: Kind, id: i64, title: impl Into<String>) -> Self {
        Self {
            kind,
            id,
            title: title.into(),
            detail: String::new(),
            cover: 0,
            lead: String::new(),
            trail: String::new(),
        }
    }

    pub fn header(title: &str) -> Self {
        Self::new(Kind::Header, 0, title)
    }

    pub fn encode(&self) -> String {
        let mut out = String::with_capacity(48 + self.title.len() + self.detail.len());
        out.push(self.kind.code());
        for field in [
            &self.id.to_string(),
            &self.cover.to_string(),
            &self.title,
            &self.detail,
            &self.lead,
            &self.trail,
        ] {
            out.push(SEPARATOR);
            out.extend(field.chars().filter(|&c| c != SEPARATOR));
        }
        out
    }
}

pub fn duration(ms: i64) -> String {
    let seconds = ms.max(0) / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

pub fn count(n: i64, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case(0, "0:00")]
    #[case(61_999, "1:01")]
    #[case(3_600_000, "1:00:00")]
    fn durations(#[case] ms: i64, #[case] shown: &str) {
        assert_eq!(duration(ms), shown);
    }

    #[test]
    fn a_tag_cannot_break_the_encoding() {
        let mut row = Row::new(Kind::Track, 7, "a\u{1f}b");
        row.trail = "0:01".into();
        assert_eq!(
            row.encode().split(SEPARATOR).collect::<Vec<_>>(),
            ["t", "7", "0", "ab", "", "", "0:01"]
        );
    }
}
