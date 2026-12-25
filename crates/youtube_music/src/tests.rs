use serde_json::{Value, json};

use super::*;

fn fixture(name: &str) -> Value {
    let text = match name {
        "search_songs" => include_str!("fixtures/search_songs.json"),
        "playlist" => include_str!("fixtures/playlist.json"),
        "playlist_continuation" => include_str!("fixtures/playlist_continuation.json"),
        _ => unreachable!(),
    };
    serde_json::from_str(text).unwrap()
}

fn artist_run(name: &str) -> Value {
    json!({
        "text": name,
        "navigationEndpoint": {"browseEndpoint": {
            "browseId": "UC1",
            "browseEndpointContextSupportedConfigs": {"browseEndpointContextMusicConfig": {"pageType": "MUSIC_PAGE_TYPE_ARTIST"}}
        }}
    })
}

fn album_run(name: &str, id: &str) -> Value {
    json!({
        "text": name,
        "navigationEndpoint": {"browseEndpoint": {
            "browseId": id,
            "browseEndpointContextSupportedConfigs": {"browseEndpointContextMusicConfig": {"pageType": "MUSIC_PAGE_TYPE_ALBUM"}}
        }}
    })
}

fn column(runs: Vec<Value>) -> Value {
    json!({"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": runs}}})
}

#[test]
fn search_results_carry_artists_album_and_duration() {
    let tracks = parse::search_tracks(&fixture("search_songs"));
    assert!(tracks.len() >= 3);
    let first = &tracks[0];
    assert_eq!(first.video_id, "4D7u5KF7SP8");
    assert_eq!(
        first.title,
        "Get Lucky (feat. Pharrell Williams and Nile Rodgers)"
    );
    assert_eq!(
        first.artists,
        vec!["Daft Punk", "Pharrell Williams", "Nile Rodgers"]
    );
    assert_eq!(first.album.as_deref(), Some("Random Access Memories"));
    assert_eq!(first.album_id.as_deref(), Some("MPREb_K8qWMWVqXGi"));
    assert_eq!(first.duration_ms, Some(370_000));
    assert!(
        first
            .thumbnail
            .as_deref()
            .unwrap()
            .contains("googleusercontent")
    );
}

#[test]
fn a_playlist_page_lists_its_tracks_and_the_next_token() {
    let page = parse::tracks_page(&fixture("playlist"));
    assert_eq!(page.items.len(), 3);
    let first = &page.items[0];
    assert_eq!(first.video_id, "fOT0BUpITw8");
    assert_eq!(first.title, "BELLAKEO");
    assert_eq!(first.artists, vec!["Peso Pluma", "Anitta"]);
    assert_eq!(first.album, None);
    assert_eq!(first.duration_ms, Some(235_000));
    assert!(matches!(page.next, Some(parse::Continuation::Command(_))));
}

#[test]
fn a_continuation_page_parses_like_the_first() {
    let page = parse::tracks_page(&fixture("playlist_continuation"));
    assert_eq!(page.items.len(), 3);
    assert!(
        page.items
            .iter()
            .all(|track| parse::is_video_id(&track.video_id))
    );
    assert!(page.items.iter().all(|track| track.duration_ms.is_some()));
}

#[test]
fn unlinked_artists_come_from_the_first_plain_group() {
    let item = json!({"musicResponsiveListItemRenderer": {
        "playlistItemData": {"videoId": "VJ5aMSqNkJc"},
        "flexColumns": [
            column(vec![json!({"text": "Get Lucky"})]),
            column(vec![
                json!({"text": "Song"}), json!({"text": " • "}),
                json!({"text": "Briar Finch & Someone"}), json!({"text": " • "}),
                album_run("Pulse Circuit", "MPREb_1"), json!({"text": " • "}),
                json!({"text": "2:33"}),
            ]),
        ]
    }});
    let tracks = parse::search_tracks(&json!({ "contents": [item] }));
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].artists, vec!["Briar Finch", "Someone"]);
    assert_eq!(tracks[0].album.as_deref(), Some("Pulse Circuit"));
    assert_eq!(tracks[0].duration_ms, Some(153_000));
}

#[test]
fn library_song_rows_read_artist_album_and_fixed_duration() {
    let response = json!({"contents": {"singleColumnBrowseResultsRenderer": {"tabs": [{"tabRenderer": {"content": {"sectionListRenderer": {"contents": [{"musicShelfRenderer": {"contents": [
        {"musicResponsiveListItemRenderer": {
            "flexColumns": [column(vec![json!({"text": "Shuffle all"})])]
        }},
        {"musicResponsiveListItemRenderer": {
            "flexColumns": [
                column(vec![json!({"text": "One More Time", "navigationEndpoint": {"watchEndpoint": {"videoId": "FGBhQbmPwH8"}}})]),
                column(vec![artist_run("Daft Punk")]),
                column(vec![album_run("Discovery", "MPREb_2")]),
            ],
            "fixedColumns": [{"musicResponsiveListItemFixedColumnRenderer": {"text": {"runs": [{"text": "5:21"}]}}}]
        }},
        {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "NEXT"}}}}
    ]}}]}}}}]}}});
    let page = parse::tracks_page(&response);
    assert_eq!(
        page.items,
        vec![Track {
            video_id: "FGBhQbmPwH8".into(),
            title: "One More Time".into(),
            artists: vec!["Daft Punk".into()],
            album: Some("Discovery".into()),
            album_id: Some("MPREb_2".into()),
            duration_ms: Some(321_000),
            thumbnail: None,
        }]
    );
    assert_eq!(page.next, Some(parse::Continuation::Command("NEXT".into())));
}

#[test]
fn legacy_continuations_come_from_the_shelf() {
    let response = json!({"musicShelfRenderer": {
        "contents": [{"musicResponsiveListItemRenderer": {
            "playlistItemData": {"videoId": "FGBhQbmPwH8"},
            "flexColumns": [column(vec![json!({"text": "A"})])]
        }}],
        "continuations": [{"nextContinuationData": {"continuation": "OLD"}}]
    }});
    assert_eq!(
        parse::tracks_page(&response).next,
        Some(parse::Continuation::Legacy("OLD".into()))
    );
}

#[test]
fn library_playlists_skip_liked_music_and_the_new_playlist_card() {
    let card = |title: &str, browse: &str| {
        json!({"musicTwoRowItemRenderer": {
            "title": {"runs": [{"text": title}]},
            "navigationEndpoint": {"browseEndpoint": {
                "browseId": browse,
                "browseEndpointContextSupportedConfigs": {"browseEndpointContextMusicConfig": {"pageType": "MUSIC_PAGE_TYPE_PLAYLIST"}}
            }}
        }})
    };
    let response = json!({"gridRenderer": {"items": [
        {"musicTwoRowItemRenderer": {"title": {"runs": [{"text": "New playlist"}]}, "navigationEndpoint": {"createPlaylistEndpoint": {}}}},
        card("Liked Music", "VLLM"),
        card("Road trip", "VLPLabc_123"),
        card("Episodes for later", "VLSE"),
    ]}});
    let page = parse::playlists_page(&response);
    assert_eq!(
        page.items,
        vec![Playlist {
            id: "PLabc_123".into(),
            title: "Road trip".into()
        }]
    );
}

#[test]
fn the_account_menu_names_the_signed_in_user() {
    let response = json!({"actions": [{"openPopupAction": {"popup": {"multiPageMenuRenderer": {"header": {"activeAccountHeaderRenderer": {
        "accountName": {"runs": [{"text": "Keira"}]},
        "channelHandle": {"runs": [{"text": "@keira"}]}
    }}}}}}]});
    assert_eq!(
        parse::account(&response),
        Some(Account {
            name: "Keira".into(),
            handle: Some("@keira".into()),
            ..Account::default()
        })
    );
    assert_eq!(parse::account(&json!({"actions": []})), None);
}

#[test]
fn logged_in_is_read_from_the_tracking_params() {
    let response = |value: &str| {
        json!({"responseContext": {"serviceTrackingParams": [
            {"service": "GFEEDBACK", "params": [{"key": "logged_in", "value": value}]}
        ]}})
    };
    assert_eq!(parse::logged_in(&response("1")), Some(true));
    assert_eq!(parse::logged_in(&response("0")), Some(false));
    assert_eq!(parse::logged_in(&json!({})), None);
}

#[test]
fn durations_parse_only_clock_text() {
    assert_eq!(parse::parse_duration("3:55"), Some(235_000));
    assert_eq!(parse::parse_duration("1:02:03"), Some(3_723_000));
    for text in ["", "3", "3:5", "1.9B plays", "a:bc", "3:555"] {
        assert_eq!(parse::parse_duration(text), None, "{text}");
    }
}

#[test]
fn cookie_headers_and_files_keep_only_youtube_cookies() {
    let pasted = Jar::parse("Cookie: SAPISID=abc; HSID=h; bad cookie=x; LOGIN_INFO=AF:Q=");
    assert_eq!(pasted.get("SAPISID"), Some("abc"));
    assert_eq!(pasted.get("LOGIN_INFO"), Some("AF:Q="));
    assert!(pasted.signed_in());
    assert_eq!(pasted.header(), "SAPISID=abc; HSID=h; LOGIN_INFO=AF:Q=");

    let file = "# Netscape HTTP Cookie File\n\
        .youtube.com\tTRUE\t/\tTRUE\t0\tSAPISID\tabc\n\
        #HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t0\tSID\ts1\n\
        .google.com\tTRUE\t/\tTRUE\t0\tSID\tgoogle\n\
        music.youtube.com\tFALSE\t/\tTRUE\t0\tPREF\tf6=8\n";
    let jar = Jar::parse(file);
    assert_eq!(jar.header(), "SAPISID=abc; SID=s1; PREF=f6=8");
    assert!(Jar::from_netscape(&jar.netscape()) == jar);
    assert!(!Jar::parse("PREF=1").signed_in());
}

#[test]
fn the_authorization_header_hashes_the_sapisid() {
    let jar = Jar::parse("SAPISID=abc/def; __Secure-3PAPISID=xyz");
    let header = jar
        .authorization("https://music.youtube.com", 1_700_000_000)
        .unwrap();
    let expected = {
        use sha1::{Digest, Sha1};
        let digest = Sha1::digest(b"1700000000 abc/def https://music.youtube.com");
        digest
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    assert!(header.starts_with(&format!("SAPISIDHASH 1700000000_{expected}")));
    assert!(header.contains(" SAPISID3PHASH 1700000000_"));
    assert_eq!(Jar::parse("PREF=1").authorization("o", 1), None);
}

#[test]
fn client_versions_follow_the_date() {
    assert_eq!(client_version(0), "1.19700101.01.00");
    assert_eq!(client_version(1_797_206_400), "1.20261214.01.00");
    assert_eq!(client_version(951_782_400), "1.20000229.01.00");
}

#[test]
fn cover_urls_are_resized_and_limited_to_known_hosts() {
    assert_eq!(
        cover_url("https://lh3.googleusercontent.com/abc=w60-h60-l90-rj", 600).as_deref(),
        Some("https://lh3.googleusercontent.com/abc=w600-h600-l90-rj")
    );
    assert_eq!(
        cover_url("https://yt3.googleusercontent.com/abc", 5000).as_deref(),
        Some("https://yt3.googleusercontent.com/abc=w1200-h1200-l90-rj")
    );
    assert_eq!(
        cover_url("https://i.ytimg.com/vi/x/hqdefault.jpg?sqp=a=b", 600).as_deref(),
        Some("https://i.ytimg.com/vi/x/hqdefault.jpg?sqp=a=b")
    );
    assert_eq!(cover_url("https://evil.example/x.jpg", 600), None);
    assert_eq!(cover_url("http://i.ytimg.com/x.jpg", 600), None);
}

#[test]
fn checksums_are_found_by_file_name() {
    let sums = "abc  yt-dlp\n\
        0123456789abcdef0123456789abcdef0123456789ABCDEF0123456789abcdef  yt-dlp_macos.zip\n";
    assert_eq!(
        ytdlp::expected_sum(sums, "yt-dlp_macos.zip").as_deref(),
        Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
    );
    assert_eq!(ytdlp::expected_sum(sums, "yt-dlp"), None);
    assert!(ytdlp::is_version("2026.12.12"));
    assert!(ytdlp::is_version("2026.12.12.1"));
    assert!(!ytdlp::is_version("../x"));
    assert!(!ytdlp::is_version("2026.12"));
}

#[test]
fn a_resolved_stream_keeps_its_url_size_headers_and_expiry() {
    let value = json!({
        "url": "https://rr3---sn.googlevideo.com/videoplayback?expire=1797289666&id=o-A",
        "ext": "m4a",
        "filesize": 3_449_447,
        "abr": 129.502,
        "available_at": 1_797_269_083u64,
        "http_headers": {"User-Agent": "UA", "Cookie": "secret"}
    });
    let stream = fallback::stream_from(&value).unwrap();
    assert_eq!(stream.extension, "m4a");
    assert_eq!(stream.size, Some(3_449_447));
    assert_eq!(stream.bitrate_kbps, Some(130));
    assert_eq!(stream.headers, vec![("User-Agent".into(), "UA".into())]);
    assert_eq!(stream.expires_at, 1_797_289_666);
    assert_eq!(stream.available_at, Some(1_797_269_083));
    assert_eq!(fallback::stream_from(&json!({"url": "http://x"})), None);
    assert_eq!(
        fallback::stream_from(&json!({"url": "https://x/a", "ext": "webm"})),
        None
    );
    assert!(!format!("{stream:?}").contains("googlevideo"));
}

#[test]
fn yt_dlp_errors_lose_addresses_and_length() {
    let message = ytdlp::last_error(&format!(
        "ERROR: unable to open https://rr3.googlevideo.com/videoplayback?sig=SECRET {}",
        "x".repeat(400)
    ))
    .unwrap();
    assert!(!message.contains("SECRET") && !message.contains("googlevideo"));
    assert!(message.chars().count() <= 241);
}

#[test]
fn jars_are_identified_without_revealing_cookies() {
    let jar = Jar::parse("SAPISID=abc; SID=secret");
    assert_eq!(jar.identity(), Jar::parse("SAPISID=abc").identity());
    assert_ne!(jar.identity(), Jar::parse("SAPISID=other").identity());
    assert_eq!(Jar::default().identity(), "anonymous");
    let shown = format!("{jar:?}");
    assert!(!shown.contains("secret") && !shown.contains("abc"));
}

#[test]
fn scratch_files_are_private_and_removed() {
    let dir = tempfile::tempdir().unwrap();
    let tool = Tool::new(dir.path().join("yt-dlp"));
    let scratch = tool.scratch("session", b"x").unwrap();
    let path = scratch.path().to_path_buf();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
    }
    drop(scratch);
    assert!(!path.exists());
    assert!(Tool::system_only().scratch("session", b"x").is_err());
}

#[test]
fn yt_dlp_failures_are_classified() {
    assert!(matches!(
        fallback::classify_failure("WARNING: x\nERROR: [youtube] abc: Video unavailable\n"),
        Error::NotFound(_)
    ));
    assert!(matches!(
        fallback::classify_failure("ERROR: Unable to download API page: timed out"),
        Error::Transient(_)
    ));
    assert!(matches!(
        fallback::classify_failure("ERROR: Sign in to confirm you're not a bot"),
        Error::Server(_)
    ));
}

#[test]
fn direct_player_prefers_premium_aac_then_standard_and_skips_cipher_and_drm() {
    let response = json!({
        "playabilityStatus": {"status": "OK"},
        "streamingData": {
            "adaptiveFormats": [
                {"itag": 251, "mimeType": "audio/webm; codecs=\"opus\"", "bitrate": 160_000, "url": "https://rr1.googlevideo.com/v?expire=1800000000"},
                {"itag": 140, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "bitrate": 130_000, "contentLength": "4000000", "url": "https://rr1.googlevideo.com/140?expire=1800000000"},
                {"itag": 141, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "bitrate": 256_000, "contentLength": "8000000", "url": "https://rr1.googlevideo.com/141?expire=1800000000"},
                {"itag": 141, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "bitrate": 500_000, "isDrm": true, "url": "https://rr1.googlevideo.com/drm?expire=1800000000"}
            ]
        }
    });
    match streams::direct_stream_from(&response) {
        streams::DirectOutcome::Ready(stream) => {
            assert!(stream.url.contains("/141?"));
            assert_eq!(stream.size, Some(8_000_000));
            assert_eq!(stream.bitrate_kbps, Some(256));
            assert_eq!(stream.available_at, None);
            assert!(stream.direct);
        }
        other => panic!("expected Ready, got {other:?}"),
    }

    let ciphered_only = json!({
        "playabilityStatus": {"status": "OK"},
        "streamingData": {
            "adaptiveFormats": [
                {"itag": 140, "mimeType": "audio/mp4", "signatureCipher": "s=abc"}
            ]
        }
    });
    assert!(matches!(
        streams::direct_stream_from(&ciphered_only),
        streams::DirectOutcome::Fallback(_)
    ));

    let unavailable = json!({
        "playabilityStatus": {"status": "ERROR", "reason": "Video unavailable"}
    });
    assert!(matches!(
        streams::direct_stream_from(&unavailable),
        streams::DirectOutcome::Unavailable(_)
    ));

    let login = json!({
        "playabilityStatus": {"status": "LOGIN_REQUIRED", "reason": "Sign in to confirm you’re not a bot"}
    });
    assert!(matches!(
        streams::direct_stream_from(&login),
        streams::DirectOutcome::Fallback(_)
    ));
}

#[test]
fn visitor_data_and_merged_cookies_are_extracted_cleanly() {
    let html =
        r#"<html><script>ytcfg.set({"VISITOR_DATA":"CgtTest123","HL":"en"});</script></html>"#;
    assert_eq!(
        streams::extract_visitor_data(html).as_deref(),
        Some("CgtTest123")
    );
    assert_eq!(streams::extract_visitor_data("no visitor here"), None);

    let jar = Jar::parse("SAPISID=user; PREF=custom");
    let merged = jar.merged_header(&[
        ("PREF".into(), "default".into()),
        ("SOCS".into(), "CAI".into()),
    ]);
    assert_eq!(merged, "SAPISID=user; PREF=custom; SOCS=CAI");
}

#[test]
fn play_and_view_counts_are_not_mistaken_for_unlinked_artists() {
    let item = json!({"musicResponsiveListItemRenderer": {
        "playlistItemData": {"videoId": "VJ5aMSqNkJc"},
        "flexColumns": [
            column(vec![json!({"text": "Track"})]),
            column(vec![
                json!({"text": "Song"}), json!({"text": " • "}),
                json!({"text": "12.4M plays"}), json!({"text": " • "}),
                json!({"text": "Actual Artist"}), json!({"text": " • "}),
                json!({"text": "3:00"}),
            ]),
        ]
    }});
    let tracks = parse::search_tracks(&json!({ "contents": [item] }));
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].artists, vec!["Actual Artist"]);
}

#[test]
fn browser_cookie_sources() {
    use crate::Browser;
    let all = Browser::all();
    assert!(all.contains(&Browser::Chrome) && all.contains(&Browser::Firefox));
    assert_eq!(Browser::Chrome.cookie_source().unwrap(), "chrome");
    assert_eq!(Browser::Firefox.cookie_source().unwrap(), "firefox");
    assert!(Browser::Edge.is_chromium() && !Browser::Floorp.is_chromium());
    if all.contains(&Browser::Floorp) {
        let source = Browser::Floorp.cookie_source().unwrap();
        assert!(source.to_string_lossy().starts_with("firefox:"));
    } else {
        assert!(Browser::Floorp.cookie_source().is_err());
    }
}

#[test]
fn accounts_list_parses_multiple_google_and_brand_accounts() {
    let response = json!({
        "actions": [{
            "getMultiPageMenuAction": {
                "menu": {
                    "multiPageMenuRenderer": {
                        "sections": [{
                            "accountSectionListRenderer": {
                                "contents": [
                                    {
                                        "accountItemSectionRenderer": {
                                            "header": {
                                                "googleAccountHeaderRenderer": {
                                                    "email": { "simpleText": "main@example.com" }
                                                }
                                            },
                                            "contents": [
                                                {
                                                    "accountItemRenderer": {
                                                        "accountName": { "simpleText": "Main User" },
                                                        "channelHandle": { "simpleText": "@mainuser" },
                                                        "serviceEndpoint": {
                                                            "selectActiveIdentityEndpoint": {
                                                                "supportedTokens": [
                                                                    { "accountSigninToken": { "signinUrl": "/signin?action_handle_signin=true&authuser=0" } },
                                                                    { "datasyncIdToken": { "datasyncIdToken": "111111111111111111111||" } }
                                                                ]
                                                            }
                                                        }
                                                    }
                                                },
                                                {
                                                    "accountItemRenderer": {
                                                        "accountName": { "simpleText": "Music Brand" },
                                                        "channelHandle": { "simpleText": "@musicbrand" },
                                                        "serviceEndpoint": {
                                                            "selectActiveIdentityEndpoint": {
                                                                "supportedTokens": [
                                                                    { "accountSigninToken": { "signinUrl": "/signin?authuser=0&pageid=103948576123456789012" } },
                                                                    { "pageIdToken": { "pageId": "103948576123456789012" } }
                                                                ]
                                                            }
                                                        }
                                                    }
                                                },
                                                {
                                                    "accountItemRenderer": {
                                                        "accountName": { "simpleText": "Disabled" },
                                                        "isDisabled": true
                                                    }
                                                }
                                            ]
                                        }
                                    },
                                    {
                                        "accountItemSectionRenderer": {
                                            "header": {
                                                "googleAccountHeaderRenderer": {
                                                    "email": { "simpleText": "alt@example.com" }
                                                }
                                            },
                                            "contents": [
                                                {
                                                    "accountItemRenderer": {
                                                        "accountName": { "simpleText": "Alt User" },
                                                        "serviceEndpoint": {
                                                            "selectActiveIdentityEndpoint": {
                                                                "supportedTokens": [
                                                                    { "accountSigninToken": { "signinUrl": "/signin?action_handle_signin=true&authuser=1" } }
                                                                ]
                                                            }
                                                        }
                                                    }
                                                },
                                                {
                                                    "accountItemRenderer": {
                                                        "accountName": { "simpleText": "Alt Brand" },
                                                        "serviceEndpoint": {
                                                            "selectActiveIdentityEndpoint": {
                                                                "supportedTokens": [
                                                                    { "accountSigninToken": { "signinUrl": "/signin?authuser=1" } },
                                                                    { "datasyncIdToken": { "datasyncIdToken": "109999999999999999999||222222222222222222222" } }
                                                                ]
                                                            }
                                                        }
                                                    }
                                                }
                                            ]
                                        }
                                    }
                                ]
                            }
                        }]
                    }
                }
            }
        }]
    });

    let accounts = parse::accounts_list(&response, 0);
    assert_eq!(accounts.len(), 4);

    assert_eq!(accounts[0].name, "Main User");
    assert_eq!(accounts[0].handle.as_deref(), Some("@mainuser"));
    assert_eq!(accounts[0].auth_user, 0);
    assert_eq!(accounts[0].page_id, None);
    assert_eq!(
        accounts[0].label(),
        "Main User (@mainuser · main@example.com)"
    );

    assert_eq!(accounts[1].name, "Music Brand");
    assert_eq!(accounts[1].auth_user, 0);
    assert_eq!(
        accounts[1].page_id.as_deref(),
        Some("103948576123456789012")
    );

    assert_eq!(accounts[2].name, "Alt User");
    assert_eq!(accounts[2].handle, None);
    assert_eq!(accounts[2].byline.as_deref(), Some("alt@example.com"));
    assert_eq!(accounts[2].auth_user, 1);
    assert_eq!(accounts[2].page_id, None);
    assert_eq!(accounts[2].label(), "Alt User (alt@example.com)");

    assert_eq!(accounts[3].name, "Alt Brand");
    assert_eq!(accounts[3].auth_user, 1);
    assert_eq!(
        accounts[3].page_id.as_deref(),
        Some("109999999999999999999")
    );
}

#[test]
fn context_sets_on_behalf_of_user_only_for_brand_accounts() {
    let personal = context(1_700_000_000, None);
    assert_eq!(personal["user"], json!({}));

    let brand = context(1_700_000_000, Some("103948576123456789012"));
    assert_eq!(
        brand["user"]["onBehalfOfUser"],
        json!("103948576123456789012")
    );
}

#[test]
fn dedup_accounts_merges_metadata_for_same_identity() {
    let list = vec![
        Account {
            name: "Alt".into(),
            handle: None,
            byline: Some("alt@example.com".into()),
            auth_user: 1,
            page_id: None,
        },
        Account {
            name: "Alt".into(),
            handle: Some("@alt".into()),
            byline: None,
            auth_user: 1,
            page_id: None,
        },
        Account {
            name: "Alt Brand".into(),
            handle: None,
            byline: None,
            auth_user: 1,
            page_id: Some("10999".into()),
        },
    ];
    let unique = dedup_accounts(list);
    assert_eq!(unique.len(), 2);
    assert_eq!(unique[0].handle.as_deref(), Some("@alt"));
    assert_eq!(unique[0].byline.as_deref(), Some("alt@example.com"));
    assert_eq!(unique[1].page_id.as_deref(), Some("10999"));
}

#[test]
fn the_full_web_switcher_is_requested_separately_from_music() {
    let request = switcher_request(1_797_206_400);
    assert_eq!(
        request["requestType"],
        "ACCOUNTS_LIST_REQUEST_TYPE_CHANNEL_SWITCHER"
    );
    assert_eq!(request["callCircumstance"], "SWITCHING_USERS_FULL");
    assert_eq!(request["context"]["client"]["clientName"], "WEB");
    assert_eq!(
        request["context"]["client"]["clientVersion"],
        "2.20261214.01.00"
    );
    assert_eq!(
        context(1_797_206_400, None)["client"]["clientName"],
        "WEB_REMIX"
    );
}

#[test]
fn web_switcher_keeps_google_emails_separate_even_with_the_same_display_name() {
    let section = |email: &str, handle: &str, index: u32| {
        json!({
            "accountItemSectionRenderer": {
                "header": {"googleAccountHeaderRenderer": {"email": {"simpleText": email}}},
                "contents": [
                    {"accountItem": {
                        "accountName": {"simpleText": "Alex"},
                        "channelHandle": {"runs": [{"text": handle}]},
                        "serviceEndpoint": {"selectActiveIdentityEndpoint": {"supportedTokens": [
                            {"accountSigninToken": {"signinUrl": format!("/signin?action_handle_signin=true&authuser={index}&next=%2F")}},
                            {"datasyncIdToken": {"datasyncIdToken": "123||"}}
                        ]}}
                    }},
                    {"compactLinkRenderer": {"title": {"simpleText": "Add account"}}},
                    {"accountItem": {"isDisabled": true, "accountName": {"simpleText": "Signed out"}}}
                ]
            }
        })
    };
    let response = json!({"data": {"actions": [{"accountSectionListRenderer": {"contents": [
        section("one@example.com", "@first", 0),
        section("two@example.com", "@second", 2)
    ]}}]}});
    let raw = format!(")]}}'\n{response}");
    let found = parse::browser_switcher(raw.as_bytes());
    assert_eq!(found.len(), 2);
    assert_eq!(found, parse::accounts_list(&response, 0));
    let accounts = discover_accounts(found[0].clone(), found, |_| panic!(), |_| panic!());
    assert_eq!(accounts[0].label(), "Alex (@first · one@example.com)");
    assert_eq!(accounts[1].label(), "Alex (@second · two@example.com)");
    assert_eq!(accounts[1].auth_user, 2);
    assert!(!accounts[1].matches_identity(&accounts[0]));
    assert!(parse::browser_switcher(b"<html>").is_empty());
}

#[test]
fn missing_session_indexes_do_not_collapse_distinct_accounts() {
    let response = json!({"contents": [
        {"accountItem": {"accountName": {"simpleText": "First"}}},
        {"accountItemRenderer": {"accountName": {"simpleText": "Second"}}}
    ]});
    let found = parse::accounts_list(&response, 0);
    let primary = found[0].clone();
    let extra = Account {
        auth_user: 2,
        ..found[1].clone()
    };
    let accounts = discover_accounts(
        primary.clone(),
        found,
        |idx| match idx {
            1 => Ok(primary.clone()),
            2 => Ok(extra.clone()),
            _ => Err(Error::Auth),
        },
        |_| vec![],
    );
    assert_eq!(accounts, vec![primary, extra]);
}

#[test]
fn a_fallback_to_the_wrong_email_fails_identity_verification() {
    let first = Account {
        name: "Alex".into(),
        byline: Some("first@example.com".into()),
        ..Default::default()
    };
    let second = Account {
        byline: Some("second@example.com".into()),
        ..first.clone()
    };
    assert!(!second.matches_identity(&first));
    assert_eq!(dedup_accounts(vec![first.clone(), second]).len(), 2);
    let accounts = discover_accounts(first.clone(), vec![], |_| Err(Error::Auth), |_| panic!());
    assert_eq!(accounts, vec![first]);
}
