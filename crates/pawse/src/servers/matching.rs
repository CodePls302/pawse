use std::collections::HashSet;

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Wanted {
    pub title: String,
    pub artists: Vec<String>,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isrc: Option<String>,
}

impl Wanted {
    pub fn same_recording(&self, other: &Self) -> bool {
        self.title == other.title
            && self.artists == other.artists
            && self.album == other.album
            && self.duration_ms == other.duration_ms
    }
}

const ACCEPT: f32 = 4.0;
const VERSION_WORDS: [&str; 14] = [
    "live",
    "acoustic",
    "unplugged",
    "orchestral",
    "instrumental",
    "karaoke",
    "remix",
    "cover",
    "sped",
    "slowed",
    "nightcore",
    "demo",
    "8d",
    "reverb",
];
const NOISE_WORDS: [&str; 14] = [
    "feat",
    "ft",
    "featuring",
    "with",
    "remaster",
    "remastered",
    "version",
    "edit",
    "radio",
    "mono",
    "stereo",
    "official",
    "audio",
    "video",
];

pub fn query(wanted: &Wanted) -> String {
    let base = strip_brackets(&wanted.title);
    let base_words = words(&base);
    let full_words = words(&wanted.title);
    let mut parts = Vec::new();
    if let Some(artist) = wanted.artists.first() {
        parts.push(artist.as_str());
    }
    parts.push(base.as_str());
    for word in VERSION_WORDS {
        if full_words.contains(word) && !base_words.contains(word) {
            parts.push(word);
        }
    }
    parts.join(" ")
}

pub fn best<'a>(
    wanted: &Wanted,
    candidates: &'a [youtube_music::Track],
) -> Option<&'a youtube_music::Track> {
    candidates
        .iter()
        .enumerate()
        .map(|(rank, candidate)| (score(wanted, candidate, rank), candidate))
        .filter(|(score, _)| *score >= ACCEPT)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, candidate)| candidate)
}

pub fn score(wanted: &Wanted, candidate: &youtube_music::Track, rank: usize) -> f32 {
    let mut score = 0.0;
    let wanted_title = words(&wanted.title);
    let found_title = words(&candidate.title);
    let overlap = similarity(
        &core(&words(main_title(&wanted.title))),
        &core(&words(main_title(&candidate.title))),
    );
    score += if overlap >= 0.99 {
        3.5
    } else if overlap >= 0.7 {
        2.0
    } else if overlap >= 0.4 {
        0.5
    } else {
        -3.0
    };
    for word in VERSION_WORDS {
        if found_title.contains(word) != wanted_title.contains(word) {
            score -= 2.0;
        }
    }
    let wanted_artists: Vec<String> = wanted.artists.iter().map(|a| normalize(a)).collect();
    let found_artists: Vec<String> = candidate.artists.iter().map(|a| normalize(a)).collect();
    let artist_hits = wanted_artists
        .iter()
        .filter(|wanted| found_artists.iter().any(|found| same_artist(wanted, found)))
        .count();
    score += if artist_hits >= 2 {
        3.5
    } else if artist_hits == 1 {
        3.0
    } else if wanted_artists.is_empty() {
        0.0
    } else {
        -2.5
    };
    if let (Some(want), Some(found)) = (wanted.duration_ms, candidate.duration_ms) {
        let delta = want.abs_diff(found);
        score += match delta {
            0..=2_000 => 2.5,
            2_001..=5_000 => 1.5,
            5_001..=10_000 => 0.5,
            10_001..=20_000 => -1.0,
            _ => -4.0,
        };
    }
    if let (Some(want), Some(found)) = (&wanted.album, &candidate.album)
        && normalize(want) == normalize(found)
    {
        score += 1.0;
    }
    score - rank as f32 * 0.1
}

fn clean_artist(name: &str) -> &str {
    let name = name.strip_prefix("the ").unwrap_or(name);
    let name = name
        .strip_suffix(" topic")
        .or_else(|| name.strip_suffix(" vevo"))
        .or_else(|| name.strip_suffix(" official"))
        .unwrap_or(name);
    name.trim()
}

fn same_artist(wanted: &str, found: &str) -> bool {
    let wanted = clean_artist(wanted);
    let found = clean_artist(found);
    if wanted.is_empty() || found.is_empty() {
        return false;
    }
    wanted == found || found.contains(wanted) || wanted.contains(found)
}

fn main_title(text: &str) -> &str {
    match text.split_once(" - ") {
        Some((head, _)) if !head.trim().is_empty() => head,
        _ => text,
    }
}

fn similarity(a: &HashSet<String>, b: &HashSet<String>) -> f32 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let shared = a.intersection(b).count() as f32;
    shared / a.union(b).count().max(1) as f32
}

fn core(words: &HashSet<String>) -> HashSet<String> {
    words
        .iter()
        .filter(|word| !NOISE_WORDS.contains(&word.as_str()))
        .cloned()
        .collect()
}

fn words(text: &str) -> HashSet<String> {
    normalize(&strip_featuring(text))
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

fn strip_featuring(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    for marker in ["(feat", "[feat", "(ft.", "(with ", " feat.", " ft. "] {
        if let Some(at) = lower.find(marker) {
            let end = match &marker[..1] {
                "(" => lower[at..].find(')').map(|end| at + end + 1),
                "[" => lower[at..].find(']').map(|end| at + end + 1),
                _ => lower[at..].find(['(', '[', '-']).map(|end| at + end),
            }
            .unwrap_or(lower.len());
            return format!("{}{}", &text[..at], &text[end..]);
        }
    }
    text.to_string()
}

fn strip_brackets(text: &str) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    for ch in text.chars() {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    let out = out
        .split(" - ")
        .next()
        .unwrap_or_default()
        .trim()
        .to_string();
    if out.is_empty() {
        text.trim().to_string()
    } else {
        out
    }
}

fn fold_latin(ch: char) -> Option<&'static str> {
    Some(match ch {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'æ' => "ae",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ď' | 'đ' | 'ð' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'œ' => "oe",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' => "s",
        'ß' => "ss",
        'ţ' | 'ť' | 'ŧ' => "t",
        'þ' => "th",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ŵ' => "w",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        '\u{0307}' => "",
        _ => return None,
    })
}

pub fn normalize(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    for ch in text.to_lowercase().chars() {
        if ch == '&' {
            folded.push_str(" and ");
        } else if let Some(ascii) = fold_latin(ch) {
            folded.push_str(ascii);
        } else if ch.is_alphanumeric() {
            folded.push(ch);
        } else {
            folded.push(' ');
        }
    }
    folded.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wanted(title: &str, artists: &[&str], duration_ms: u64) -> Wanted {
        Wanted {
            title: title.into(),
            artists: artists.iter().map(|a| a.to_string()).collect(),
            album: None,
            duration_ms: Some(duration_ms),
            isrc: None,
        }
    }

    fn found(title: &str, artists: &[&str], duration_ms: u64) -> youtube_music::Track {
        youtube_music::Track {
            video_id: format!("{:0>11}", title.len()),
            title: title.into(),
            artists: artists.iter().map(|a| a.to_string()).collect(),
            duration_ms: Some(duration_ms),
            ..Default::default()
        }
    }

    #[test]
    fn the_query_drops_brackets_and_dashed_suffixes_but_keeps_version_tags() {
        assert_eq!(
            query(&wanted(
                "Get Lucky (feat. Pharrell Williams) - Radio Edit",
                &["Daft Punk"],
                0
            )),
            "Daft Punk Get Lucky"
        );
        assert_eq!(query(&wanted("(Intro)", &[], 0)), "(Intro)");
        assert_eq!(
            query(&wanted("Take On Me (Acoustic)", &["a-ha"], 0)),
            "a-ha Take On Me acoustic"
        );
        assert_eq!(
            query(&wanted(
                "Hurt - Live at Madison Square Garden",
                &["Johnny Cash"],
                0
            )),
            "Johnny Cash Hurt live"
        );
        assert_eq!(
            query(&wanted("One More Time (Club Remix)", &["Daft Punk"], 0)),
            "Daft Punk One More Time remix"
        );
    }

    #[test]
    fn the_same_recording_beats_covers_live_takes_and_long_versions() {
        let target = wanted(
            "Get Lucky (feat. Pharrell Williams & Nile Rodgers)",
            &["Daft Punk", "Pharrell Williams", "Nile Rodgers"],
            369_626,
        );
        let candidates = vec![
            found("Get Lucky (Metal Cover)", &["Leo"], 209_000),
            found("Get Lucky (Live)", &["Daft Punk"], 370_000),
            found(
                "Get Lucky (Radio Edit - feat. Pharrell Williams and Nile Rodgers)",
                &["Daft Punk"],
                249_000,
            ),
            found(
                "Get Lucky (feat. Pharrell Williams and Nile Rodgers)",
                &["Daft Punk", "Pharrell Williams"],
                370_000,
            ),
        ];
        assert_eq!(
            best(&target, &candidates).unwrap().title,
            candidates[3].title
        );
    }

    #[test]
    fn featuring_is_stripped_from_titles_that_change_length_when_lowercased() {
        assert_eq!(strip_featuring("İstanbul (feat. X)").trim(), "İstanbul");
        assert_eq!(strip_featuring("ΣΑΣ feat. Ω - Live").trim(), "ΣΑΣ- Live");
    }

    #[test]
    fn accents_and_topic_artist_suffixes_match_cleanly() {
        assert_eq!(normalize("Beyoncé & JAY-Z"), "beyonce and jay z");
        assert_eq!(normalize("Dákiti"), "dakiti");
        assert_eq!(normalize("Björk"), "bjork");
        assert_eq!(normalize("İstanbul"), "istanbul");

        let target = wanted("Dákiti", &["Bad Bunny", "Jhayco"], 205_090);
        let candidates = vec![found("Dakiti", &["Bad Bunny - Topic"], 205_000)];
        assert!(best(&target, &candidates).is_some());

        let beatles = wanted("Let It Be", &["The Beatles"], 243_000);
        let topic = vec![found("Let It Be", &["Beatles - Topic"], 243_000)];
        assert!(best(&beatles, &topic).is_some());
    }

    #[test]
    fn nothing_is_chosen_when_no_candidate_is_close() {
        let target = wanted("Around the World", &["Daft Punk"], 429_000);
        let candidates = vec![
            found("Around the World (La La La La La)", &["ATC"], 214_000),
            found("Harder Better Faster Stronger", &["Daft Punk"], 224_000),
        ];
        assert_eq!(best(&target, &candidates), None);
    }

    #[test]
    #[ignore = "searches YouTube Music over the network"]
    fn real_spotify_titles_find_their_recordings() {
        let client = youtube_music::Client::anonymous();
        let cases = [
            (
                "Bohemian Rhapsody - Remastered 2011",
                &["Queen"][..],
                354_320u64,
            ),
            (
                "Get Lucky (feat. Pharrell Williams and Nile Rodgers)",
                &["Daft Punk", "Pharrell Williams", "Nile Rodgers"][..],
                369_626,
            ),
            ("Blinding Lights", &["The Weeknd"][..], 200_040),
            ("Mr. Brightside", &["The Killers"][..], 222_973),
            ("Hotel California - 2013 Remaster", &["Eagles"][..], 391_376),
            (
                "Lose Yourself - From \"8 Mile\" Soundtrack",
                &["Eminem"][..],
                326_466,
            ),
            ("Dákiti", &["Bad Bunny", "Jhayco"][..], 205_090),
            ("Smells Like Teen Spirit", &["Nirvana"][..], 301_920),
            ("Take On Me - 2017 Acoustic", &["a-ha"][..], 185_000),
        ];
        let mut found = 0;
        for (title, artists, duration) in cases {
            let target = wanted(title, artists, duration);
            let songs = client.search_songs(&query(&target)).unwrap();
            let pick = best(&target, &songs);
            println!(
                "{title} -> {:?}",
                pick.map(|t| (&t.title, &t.artists, t.duration_ms))
            );
            found += usize::from(pick.is_some());
        }
        assert_eq!(found, 9, "only {found} of 9 matched");
    }

    #[test]
    fn remaster_and_featuring_noise_do_not_hide_a_match() {
        let target = wanted("Bohemian Rhapsody - Remastered 2011", &["Queen"], 354_000);
        let candidates = vec![found("Bohemian Rhapsody", &["Queen"], 355_000)];
        assert!(best(&target, &candidates).is_some());
    }
}
