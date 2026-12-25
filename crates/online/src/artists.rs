//! Artist photos and facts, looked up one artist at a time.

use artist_info::{ArtistFacts, Error, Kind, Lookup, Membership, Query};
use i18n::ArtistCardStrings;
use music_library::{ArtistInfoRow, LibraryRepository};

const GENRES_SHOWN: usize = 3;

pub enum Step {
    Lookup(i64, String),
    Photo(i64, String, ArtistInfoRow),
}

pub enum Indexed {
    Saved(String),
    Skipped,
    Offline,
    Scanning,
}

pub fn pending(repo: &dyn LibraryRepository) -> Vec<Step> {
    let lookups = repo
        .artists_without_info()
        .unwrap_or_default()
        .into_iter()
        .map(|(artist_id, name)| Step::Lookup(artist_id, name));
    let photos = repo
        .artists_pending_photo()
        .unwrap_or_default()
        .into_iter()
        .map(|(artist_id, name, row)| Step::Photo(artist_id, name, row));
    lookups.chain(photos).collect()
}

/// Blocking. `scanning` is asked before anything is stored, since a scan renumbers artists.
pub fn run(
    lookup: &Lookup,
    repo: &dyn LibraryRepository,
    scanning: &dyn Fn() -> bool,
    step: Step,
) -> Indexed {
    match step {
        Step::Lookup(artist_id, name) => index_one(lookup, repo, scanning, artist_id, name),
        Step::Photo(artist_id, name, row) => {
            retry_photo(lookup, repo, scanning, artist_id, name, row)
        }
    }
}

fn index_one(
    lookup: &Lookup,
    repo: &dyn LibraryRepository,
    scanning: &dyn Fn() -> bool,
    artist_id: i64,
    name: String,
) -> Indexed {
    let titles = repo.artist_titles(artist_id).unwrap_or_default();
    if scanning() {
        return Indexed::Scanning;
    }
    if titles.albums.is_empty() && titles.tracks.is_empty() {
        return Indexed::Skipped;
    }
    let query = Query {
        name: &name,
        albums: &titles.albums,
        tracks: &titles.tracks,
    };
    let row = match lookup.find(&query) {
        Ok(Some(found)) => ArtistInfoRow {
            facts: serde_json::to_string(&found.facts).ok(),
            photo: found.photo,
            photo_pending: found.photo_pending,
            fetched_at: titles.read_at,
        },
        Ok(None) => ArtistInfoRow {
            fetched_at: titles.read_at,
            ..ArtistInfoRow::default()
        },
        Err(Error::Transport(e)) => {
            log::warn!("artist info: offline, stopping at {name}: {e}");
            return Indexed::Offline;
        }
        Err(e) => {
            log::warn!("artist info: lookup failed for {name}: {e}");
            return Indexed::Skipped;
        }
    };
    save(repo, &name, &row);
    Indexed::Saved(name)
}

fn retry_photo(
    lookup: &Lookup,
    repo: &dyn LibraryRepository,
    scanning: &dyn Fn() -> bool,
    artist_id: i64,
    name: String,
    mut row: ArtistInfoRow,
) -> Indexed {
    let facts = row
        .facts
        .as_deref()
        .and_then(|json| serde_json::from_str::<ArtistFacts>(json).ok());
    if let Some(mut facts) = facts {
        let titles = repo.artist_titles(artist_id).unwrap_or_default();
        if scanning() {
            return Indexed::Scanning;
        }
        if titles.albums.is_empty() && titles.tracks.is_empty() {
            return Indexed::Skipped;
        }
        let query = Query {
            name: &name,
            albums: &titles.albums,
            tracks: &titles.tracks,
        };
        match lookup.photo(&query, &mut facts) {
            Ok(photo) => {
                row.photo = photo;
                row.facts = serde_json::to_string(&facts).ok();
            }
            Err(Error::Status(code)) if is_permanent(code) => {
                log::info!("artist info: giving up on the photo of {name}: HTTP {code}");
            }
            Err(Error::Transport(e)) => {
                log::warn!("artist info: offline, photo retry stopped at {name}: {e}");
                return Indexed::Offline;
            }
            Err(e) => {
                log::warn!("artist info: photo retry failed for {name}: {e}");
                return Indexed::Skipped;
            }
        }
    }
    row.photo_pending = false;
    save(repo, &name, &row);
    Indexed::Saved(name)
}

fn is_permanent(status: u16) -> bool {
    (400..500).contains(&status) && status != 429
}

fn save(repo: &dyn LibraryRepository, name: &str, row: &ArtistInfoRow) {
    if let Err(e) = repo.save_artist_info(name, row) {
        log::error!("artist info: failed to store {name}: {e}");
    }
}

/// What a page says about an artist: when and where, what kind of music, with whom.
pub fn card_lines(facts: &ArtistFacts, strings: &ArtistCardStrings) -> Vec<String> {
    [
        origin_line(facts, strings),
        genres_line(facts),
        members_line(facts, strings),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn origin_line(facts: &ArtistFacts, strings: &ArtistCardStrings) -> Option<String> {
    let mut place: Vec<&str> = Vec::new();
    for name in [&facts.begin_area, &facts.area].into_iter().flatten() {
        if !place.contains(&name.as_str()) {
            place.push(name);
        }
    }
    let parts: Vec<String> = [years(facts, strings), Some(place.join(", "))]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn years(facts: &ArtistFacts, strings: &ArtistCardStrings) -> Option<String> {
    match (facts.begin_year, facts.end_year) {
        (Some(begin), Some(end)) => Some(format!("{begin}–{end}")),
        (Some(begin), None) if facts.ended => Some(begin.to_string()),
        (Some(begin), None) => Some(match facts.kind {
            Kind::Person => strings.born(begin),
            Kind::Group | Kind::Other => strings.since(begin),
        }),
        (None, Some(end)) => Some(format!("–{end}")),
        (None, None) => None,
    }
}

fn genres_line(facts: &ArtistFacts) -> Option<String> {
    let genres: Vec<&str> = facts
        .genres
        .iter()
        .take(GENRES_SHOWN)
        .map(String::as_str)
        .collect();
    (!genres.is_empty()).then(|| genres.join(", "))
}

fn members_line(facts: &ArtistFacts, strings: &ArtistCardStrings) -> Option<String> {
    if !facts.members.is_empty() {
        let current: Vec<&Membership> = facts.members.iter().filter(|m| m.current).collect();
        let shown = if current.is_empty() {
            facts.members.iter().collect()
        } else {
            current
        };
        return Some(strings.members(&names(&shown)));
    }
    if !facts.member_of.is_empty() {
        let mut bands: Vec<&Membership> = facts.member_of.iter().collect();
        bands.sort_by_key(|m| !m.current);
        return Some(strings.member_of(&names(&bands)));
    }
    None
}

fn names(list: &[&Membership]) -> String {
    list.iter()
        .map(|m| m.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use i18n::{Lang, artist_card_strings_for};
    use rstest::rstest;

    #[test]
    fn client_errors_except_throttling_are_permanent() {
        assert!(is_permanent(404));
        assert!(is_permanent(410));
        assert!(!is_permanent(429));
        assert!(!is_permanent(503));
    }

    fn strings() -> &'static ArtistCardStrings {
        artist_card_strings_for(Lang::En)
    }

    fn member(name: &str, current: bool) -> Membership {
        Membership {
            name: name.into(),
            current,
        }
    }

    fn facts(kind: Kind, begin: Option<i32>, end: Option<i32>, ended: bool) -> ArtistFacts {
        ArtistFacts {
            kind,
            begin_year: begin,
            end_year: end,
            ended,
            ..ArtistFacts::default()
        }
    }

    #[rstest]
    #[case::active_group(facts(Kind::Group, Some(1994), None, false), Some("since 1994"))]
    #[case::living_person(facts(Kind::Person, Some(1972), None, false), Some("born 1972"))]
    #[case::split_group(facts(Kind::Group, Some(1964), Some(2014), true), Some("1964–2014"))]
    #[case::ended_without_end(facts(Kind::Group, Some(1993), None, true), Some("1993"))]
    #[case::only_end(facts(Kind::Other, None, Some(2001), true), Some("–2001"))]
    #[case::unknown(facts(Kind::Group, None, None, false), None)]
    fn years_line(#[case] facts: ArtistFacts, #[case] expected: Option<&str>) {
        assert_eq!(years(&facts, strings()).as_deref(), expected);
    }

    #[test]
    fn origin_joins_years_and_places_once() {
        let mut rammstein = facts(Kind::Group, Some(1994), None, false);
        rammstein.begin_area = Some("Berlin".into());
        rammstein.area = Some("Germany".into());
        assert_eq!(
            origin_line(&rammstein, strings()).as_deref(),
            Some("since 1994 · Berlin, Germany")
        );
        let mut same = facts(Kind::Group, None, None, false);
        same.begin_area = Some("Iceland".into());
        same.area = Some("Iceland".into());
        assert_eq!(origin_line(&same, strings()).as_deref(), Some("Iceland"));
        assert_eq!(
            origin_line(&facts(Kind::Group, None, None, false), strings()),
            None
        );
    }

    #[test]
    fn members_prefer_the_current_lineup() {
        let mut band = facts(Kind::Group, None, None, false);
        band.members = vec![member("Gone", false), member("Here", true)];
        assert_eq!(
            members_line(&band, strings()).as_deref(),
            Some("Members: Here")
        );
        band.members = vec![member("A", false), member("B", false)];
        assert_eq!(
            members_line(&band, strings()).as_deref(),
            Some("Members: A, B")
        );
    }

    #[test]
    fn a_person_lists_current_bands_first() {
        let mut person = facts(Kind::Person, None, None, false);
        person.member_of = vec![member("D12", false), member("Bad Meets Evil", true)];
        assert_eq!(
            members_line(&person, strings()).as_deref(),
            Some("Member of: Bad Meets Evil, D12")
        );
    }

    #[test]
    fn genres_show_the_top_three() {
        let mut band = facts(Kind::Group, None, None, false);
        band.genres = vec!["a".into(), "b".into(), "c".into(), "d".into()];
        assert_eq!(genres_line(&band).as_deref(), Some("a, b, c"));
    }
}
