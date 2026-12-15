use serde_json::Value;

use crate::{Account, Playlist, Track};

const ITEM: &str = "musicResponsiveListItemRenderer";
const CARD: &str = "musicTwoRowItemRenderer";
const ARTIST_PAGES: [&str; 2] = ["MUSIC_PAGE_TYPE_ARTIST", "MUSIC_PAGE_TYPE_USER_CHANNEL"];
const ALBUM_PAGE: &str = "MUSIC_PAGE_TYPE_ALBUM";
const PLAYLIST_PAGE: &str = "MUSIC_PAGE_TYPE_PLAYLIST";
const KIND_LABELS: [&str; 4] = ["Song", "Video", "Episode", "Single"];
const SEPARATOR: &str = " • ";
pub const SKIPPED_PLAYLISTS: [&str; 2] = ["LM", "SE"];

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Continuation {
    Command(String),
    Legacy(String),
}

pub struct Page<T> {
    pub items: Vec<T>,
    pub next: Option<Continuation>,
    pub found: bool,
}

impl<T> Page<T> {
    fn missing() -> Self {
        Self {
            items: Vec::new(),
            next: None,
            found: false,
        }
    }
}

const TRACK_LISTS: [&[&str]; 6] = [
    &["musicPlaylistShelfRenderer", "contents"],
    &["appendContinuationItemsAction", "continuationItems"],
    &[
        "continuationContents",
        "musicPlaylistShelfContinuation",
        "contents",
    ],
    &["continuationContents", "musicShelfContinuation", "contents"],
    &["musicShelfRenderer", "contents"],
    &["gridRenderer", "items"],
];

const CARD_LISTS: [&[&str]; 4] = [
    &["gridRenderer", "items"],
    &["appendContinuationItemsAction", "continuationItems"],
    &["continuationContents", "gridContinuation", "items"],
    &["musicShelfRenderer", "contents"],
];

pub fn tracks_page(response: &Value) -> Page<Track> {
    let Some((list, owner)) = first_list(response, &TRACK_LISTS) else {
        return Page::missing();
    };
    Page {
        items: list
            .iter()
            .filter_map(|entry| entry.get(ITEM))
            .filter_map(track)
            .collect(),
        next: continuation(list, owner),
        found: true,
    }
}

pub fn search_tracks(response: &Value) -> Vec<Track> {
    let mut found = Vec::new();
    collect(response, ITEM, &mut found);
    found.into_iter().filter_map(track).collect()
}

pub fn playlists_page(response: &Value) -> Page<Playlist> {
    let Some((list, owner)) = first_list(response, &CARD_LISTS) else {
        return Page::missing();
    };
    Page {
        items: list.iter().filter_map(playlist).collect(),
        next: continuation(list, owner),
        found: true,
    }
}

pub fn account(response: &Value) -> Option<Account> {
    let header = find(response, "activeAccountHeaderRenderer")?;
    let name = runs_text(header.get("accountName")?);
    if name.is_empty() {
        return None;
    }
    let handle = header
        .get("channelHandle")
        .map(runs_text)
        .filter(|handle| !handle.is_empty());
    let byline = header
        .get("email")
        .map(runs_text)
        .filter(|email| !email.is_empty());
    Some(Account {
        name,
        handle,
        byline,
        auth_user: 0,
        page_id: None,
    })
}

pub fn browser_switcher(bytes: &[u8]) -> Vec<Account> {
    let json = bytes.strip_prefix(b")]}'").unwrap_or(bytes);
    serde_json::from_slice(json)
        .map(|response| accounts_list(&response, 0))
        .unwrap_or_default()
}

/// Parse every selectable account and Brand Account returned by `account/accounts_list`.
pub fn accounts_list(response: &Value, default_auth_user: u32) -> Vec<Account> {
    let mut found = Vec::new();
    collect_accounts(response, None, default_auth_user, &mut found);
    found
}

// The web switcher mixes accountItem entries and unrelated links. Keep the
// section header scoped to its children, even in a nested menu response.
fn collect_accounts(node: &Value, email: Option<&str>, auth_user: u32, out: &mut Vec<Account>) {
    match node {
        Value::Object(map) => {
            for (key, value) in map {
                match key.as_str() {
                    "accountItemSectionRenderer" => {
                        let header = value
                            .pointer("/header/googleAccountHeaderRenderer/email")
                            .or_else(|| {
                                value.pointer("/header/accountItemSectionHeaderRenderer/title")
                            })
                            .map(runs_text)
                            .filter(|text| !text.is_empty());
                        collect_accounts(value, header.as_deref().or(email), auth_user, out);
                    }
                    "accountItem" | "accountItemRenderer" => {
                        if let Some(account) = account_item(value, email, auth_user) {
                            out.push(account);
                        }
                    }
                    _ => collect_accounts(value, email, auth_user, out),
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_accounts(item, email, auth_user, out);
            }
        }
        _ => {}
    }
}

fn account_item(item: &Value, email: Option<&str>, default_auth_user: u32) -> Option<Account> {
    if item.get("isDisabled").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let name = runs_text(item.get("accountName")?);
    if name.is_empty() {
        return None;
    }
    let handle = item
        .get("channelHandle")
        .map(runs_text)
        .filter(|handle| !handle.is_empty());
    let item_byline = item
        .get("accountByline")
        .map(runs_text)
        .filter(|text| !text.is_empty());
    let byline = email.map(str::to_string).or(item_byline);

    let mut auth_user = default_auth_user;
    let mut page_id: Option<String> = None;
    let mut datasync_page_id: Option<String> = None;

    if let Some(tokens) = item
        .get("serviceEndpoint")
        .and_then(|ep| ep.get("selectActiveIdentityEndpoint"))
        .and_then(|sel| sel.get("supportedTokens"))
        .and_then(Value::as_array)
    {
        for token in tokens {
            if let Some(url) = token
                .get("accountSigninToken")
                .and_then(|t| t.get("signinUrl"))
                .and_then(Value::as_str)
            {
                if let Some(idx) = query_param(url, "authuser").and_then(|v| v.parse::<u32>().ok())
                {
                    auth_user = idx;
                }
                if page_id.is_none()
                    && let Some(pid) = query_param(url, "pageid").filter(|s| !s.is_empty())
                {
                    page_id = Some(pid.to_string());
                }
            }
            if let Some(pid) = token
                .get("pageIdToken")
                .and_then(|t| t.get("pageId"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                page_id = Some(pid.to_string());
            }
            if datasync_page_id.is_none()
                && let Some(raw) = token
                    .get("datasyncIdToken")
                    .and_then(|t| t.as_str().or_else(|| t.get("datasyncIdToken")?.as_str()))
                && let Some((left, right)) = raw.split_once("||")
                && !left.is_empty()
                && !right.is_empty()
            {
                datasync_page_id = Some(left.to_string());
            }
        }
    }

    if page_id.is_none() {
        page_id = datasync_page_id;
    }

    Some(Account {
        name,
        handle,
        byline,
        auth_user,
        page_id,
    })
}

fn query_param<'a>(url: &'a str, key: &str) -> Option<&'a str> {
    let query = url.split_once('?')?.1.split('#').next()?;
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then_some(v)
    })
}

pub fn logged_in(response: &Value) -> Option<bool> {
    let services = response
        .get("responseContext")?
        .get("serviceTrackingParams")?
        .as_array()?;
    services
        .iter()
        .filter_map(|service| service.get("params")?.as_array())
        .flatten()
        .find(|param| param.get("key").and_then(Value::as_str) == Some("logged_in"))
        .and_then(|param| param.get("value")?.as_str())
        .map(|value| value == "1")
}

fn first_list<'a>(response: &'a Value, paths: &[&[&str]]) -> Option<(&'a [Value], &'a Value)> {
    for path in paths {
        let (head, rest) = path.split_first()?;
        let Some(start) = find(response, head) else {
            continue;
        };
        let mut owner = start;
        let mut node = start;
        for (ix, key) in rest.iter().enumerate() {
            let Some(next) = node.get(key) else {
                break;
            };
            if ix + 1 < rest.len() {
                owner = next;
            }
            node = next;
        }
        if let Some(list) = node.as_array()
            && list
                .iter()
                .any(|entry| entry.get(ITEM).is_some() || entry.get(CARD).is_some())
        {
            return Some((list, owner));
        }
    }
    None
}

fn continuation(list: &[Value], owner: &Value) -> Option<Continuation> {
    let command = list
        .iter()
        .rev()
        .filter_map(|entry| entry.get("continuationItemRenderer"))
        .find_map(|renderer| find(renderer, "continuationCommand"))
        .and_then(|command| command.get("token")?.as_str())
        .map(|token| Continuation::Command(token.to_string()));
    command.or_else(|| {
        owner
            .get("continuations")?
            .as_array()?
            .iter()
            .find_map(|entry| {
                entry
                    .get("nextContinuationData")?
                    .get("continuation")?
                    .as_str()
            })
            .map(|token| Continuation::Legacy(token.to_string()))
    })
}

fn track(item: &Value) -> Option<Track> {
    let columns: Vec<&Value> = item
        .get("flexColumns")
        .and_then(Value::as_array)
        .map(|columns| {
            columns
                .iter()
                .filter_map(|column| column.get("musicResponsiveListItemFlexColumnRenderer"))
                .filter_map(|column| column.get("text"))
                .collect()
        })
        .unwrap_or_default();
    let title_column = columns.first()?;
    let video_id = item
        .get("playlistItemData")
        .and_then(|data| data.get("videoId"))
        .and_then(Value::as_str)
        .or_else(|| watch_id(title_column))
        .or_else(|| {
            item.get("overlay")
                .and_then(|overlay| find(overlay, "watchEndpoint"))
                .and_then(|watch| watch.get("videoId")?.as_str())
        })
        .filter(|id| is_video_id(id))?
        .to_string();
    let title = runs_text(title_column);
    if title.is_empty() {
        return None;
    }
    let mut track = Track {
        video_id,
        title,
        ..Default::default()
    };
    let mut plain_groups = Vec::new();
    for column in columns.iter().skip(1) {
        read_details(column, &mut track, &mut plain_groups);
    }
    if track.artists.is_empty() {
        track.artists = plain_groups
            .into_iter()
            .find(|group: &String| {
                !group.is_empty()
                    && !KIND_LABELS.contains(&group.as_str())
                    && !is_metric_text(group)
            })
            .map(|group| split_names(&group))
            .unwrap_or_default();
    }
    if track.duration_ms.is_none() {
        track.duration_ms = item
            .get("fixedColumns")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|column| column.get("musicResponsiveListItemFixedColumnRenderer"))
            .filter_map(|column| column.get("text"))
            .find_map(|text| parse_duration(&runs_text(text)));
    }
    track.thumbnail = item.get("thumbnail").and_then(largest_thumbnail);
    Some(track)
}

fn read_details(column: &Value, track: &mut Track, plain_groups: &mut Vec<String>) {
    let Some(runs) = column.get("runs").and_then(Value::as_array) else {
        return;
    };
    let mut group = String::new();
    let mut group_linked = false;
    let mut flush = |group: &mut String, linked: &mut bool| {
        let text = group.trim().to_string();
        if !*linked && !text.is_empty() && parse_duration(&text).is_none() {
            plain_groups.push(text);
        }
        group.clear();
        *linked = false;
    };
    for run in runs {
        let text = run.get("text").and_then(Value::as_str).unwrap_or_default();
        if text == SEPARATOR || text.trim() == "•" {
            flush(&mut group, &mut group_linked);
            continue;
        }
        let page = page_type(run);
        match page {
            Some(page) if ARTIST_PAGES.contains(&page) => {
                group_linked = true;
                if !text.trim().is_empty() {
                    track.artists.push(text.trim().to_string());
                }
            }
            Some(ALBUM_PAGE) => {
                group_linked = true;
                if !text.trim().is_empty() {
                    track.album = Some(text.trim().to_string());
                    track.album_id = run
                        .get("navigationEndpoint")
                        .and_then(|endpoint| endpoint.get("browseEndpoint"))
                        .and_then(|browse| browse.get("browseId")?.as_str())
                        .map(str::to_string);
                }
            }
            _ => {
                if let Some(ms) = parse_duration(text.trim()) {
                    track.duration_ms.get_or_insert(ms);
                    group_linked = true;
                } else {
                    group.push_str(text);
                }
            }
        }
    }
    flush(&mut group, &mut group_linked);
}

fn playlist(entry: &Value) -> Option<Playlist> {
    if let Some(card) = entry.get(CARD) {
        let browse = card.get("navigationEndpoint")?.get("browseEndpoint")?;
        let id = playlist_id(browse)?;
        let title = runs_text(card.get("title")?);
        return (!title.is_empty()).then_some(Playlist { id, title });
    }
    let item = entry.get(ITEM)?;
    let browse = item.get("navigationEndpoint")?.get("browseEndpoint")?;
    let id = playlist_id(browse)?;
    let title = item
        .get("flexColumns")?
        .as_array()?
        .first()?
        .get("musicResponsiveListItemFlexColumnRenderer")?
        .get("text")
        .map(runs_text)?;
    (!title.is_empty()).then_some(Playlist { id, title })
}

fn playlist_id(browse: &Value) -> Option<String> {
    let browse_id = browse.get("browseId")?.as_str()?;
    let page = browse
        .get("browseEndpointContextSupportedConfigs")
        .and_then(|configs| configs.get("browseEndpointContextMusicConfig"))
        .and_then(|config| config.get("pageType")?.as_str());
    if page.is_some_and(|page| page != PLAYLIST_PAGE) {
        return None;
    }
    let id = browse_id.strip_prefix("VL")?;
    (!id.is_empty() && !SKIPPED_PLAYLISTS.contains(&id)).then(|| id.to_string())
}

fn page_type(run: &Value) -> Option<&str> {
    run.get("navigationEndpoint")?
        .get("browseEndpoint")?
        .get("browseEndpointContextSupportedConfigs")?
        .get("browseEndpointContextMusicConfig")?
        .get("pageType")?
        .as_str()
}

fn watch_id(text: &Value) -> Option<&str> {
    text.get("runs")?
        .as_array()?
        .iter()
        .find_map(|run| {
            run.get("navigationEndpoint")?
                .get("watchEndpoint")?
                .get("videoId")
        })
        .and_then(Value::as_str)
}

fn largest_thumbnail(thumbnail: &Value) -> Option<String> {
    let list = find(thumbnail, "thumbnails")?.as_array()?;
    list.iter()
        .max_by_key(|entry| entry.get("width").and_then(Value::as_u64).unwrap_or(0))
        .and_then(|entry| entry.get("url")?.as_str())
        .map(str::to_string)
}

pub fn runs_text(text: &Value) -> String {
    if let Some(simple) = text.get("simpleText").and_then(Value::as_str) {
        return simple.trim().to_string();
    }
    text.get("runs")
        .and_then(Value::as_array)
        .map(|runs| {
            runs.iter()
                .filter_map(|run| run.get("text")?.as_str())
                .collect::<String>()
        })
        .unwrap_or_default()
        .trim()
        .to_string()
}

pub fn parse_duration(text: &str) -> Option<u64> {
    let parts: Vec<&str> = text.split(':').collect();
    if !(2..=3).contains(&parts.len())
        || parts
            .iter()
            .any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()))
        || parts[1..].iter().any(|part| part.len() != 2)
    {
        return None;
    }
    let mut seconds = 0u64;
    for part in parts {
        seconds = seconds * 60 + part.parse::<u64>().ok()?;
    }
    Some(seconds * 1000)
}

pub fn is_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn is_metric_text(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    let Some(number) = lower
        .strip_suffix(" plays")
        .or_else(|| lower.strip_suffix(" play"))
        .or_else(|| lower.strip_suffix(" views"))
        .or_else(|| lower.strip_suffix(" view"))
        .or_else(|| lower.strip_suffix(" subscribers"))
    else {
        return false;
    };
    let number = number.trim();
    !number.is_empty()
        && number.bytes().next().is_some_and(|b| b.is_ascii_digit())
        && number
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b',' | b'k' | b'm' | b'b'))
}

fn split_names(text: &str) -> Vec<String> {
    text.split([',', '&'])
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

fn find<'a>(node: &'a Value, key: &str) -> Option<&'a Value> {
    match node {
        Value::Object(map) => map
            .get(key)
            .or_else(|| map.values().find_map(|value| find(value, key))),
        Value::Array(list) => list.iter().find_map(|value| find(value, key)),
        _ => None,
    }
}

fn collect<'a>(node: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match node {
        Value::Object(map) => {
            for (name, value) in map {
                if name == key {
                    out.push(value);
                } else {
                    collect(value, key, out);
                }
            }
        }
        Value::Array(list) => list.iter().for_each(|value| collect(value, key, out)),
        _ => {}
    }
}
