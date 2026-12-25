//! What is told to others about listening: the accounts, the log, the rules, and likes that
//! come back.

use std::sync::Arc;

use i18n::strings;
use music_library::LibraryRepository;
use online::accounts::{ScrobbleSettings, ServiceState};
use online::loved::{self, ImportSource};
use online::scrobbling::library_samples;
use scrobble::rewrite::{self, CustomRule, Field, PRESETS, Rewriter};
use scrobble::{SessionError, TargetId};
use serde_json::{Value, json};

use crate::app::{App, lock};
use crate::commands::{Answer, Args, text_of};
use crate::events;

const EXAMPLES: usize = 3;

#[derive(Clone, Copy)]
enum Service {
    Lastfm,
    Librefm,
}

impl Service {
    fn named(name: &str) -> Result<Self, String> {
        match name {
            "lastfm" => Ok(Self::Lastfm),
            "librefm" => Ok(Self::Librefm),
            _ => Err(format!("no such service: {name}")),
        }
    }

    fn state(self, settings: &mut ScrobbleSettings) -> &mut ServiceState {
        match self {
            Self::Lastfm => &mut settings.lastfm,
            Self::Librefm => &mut settings.librefm,
        }
    }

    fn client(self) -> Option<scrobble::AudioscrobblerClient> {
        match self {
            Self::Lastfm => scrobble::lastfm_client(),
            Self::Librefm => Some(scrobble::librefm_client()),
        }
    }
}

fn change(app: &App, edit: impl FnOnce(&mut ScrobbleSettings)) -> Answer {
    let network = &app.network;
    network
        .vault
        .change(|accounts| edit(&mut accounts.scrobble))?;
    network.apply_scrobbling();
    Ok(Value::Null)
}

fn log_file(app: &App) -> std::path::PathBuf {
    app.directory.join("pawse-scrobbles.csv")
}

fn state(app: &App) -> Value {
    let accounts = app.network.vault.get();
    let settings = &accounts.scrobble;
    let refusal = |target| app.network.refusal(target);
    let web = |service: &ServiceState, name: &str, target, available: bool| {
        json!({
            "available": available,
            "user": service.session.as_ref().map(|session| session.name.clone()),
            "enabled": service.enabled,
            "loves": service.send_loves,
            "refused": refusal(target),
            "waiting": app.jobs.progress(name).is_some(),
            "error": app.jobs.failure(name),
            "importing": app.jobs.progress(&format!("loved:{name}")).is_some(),
        })
    };
    let own = &settings.listenbrainz;
    let servers: Vec<Value> = app
        .network
        .servers()
        .iter()
        .filter(|server| server.kind().reports_plays() || server.kind().sends_favorites())
        .map(|server| {
            let (key, kind) = (server.key(), server.kind());
            let sends = settings.server(&key);
            json!({
                "key": key,
                "title": kind.title(),
                "name": if kind.titled_by_name() { &server.name } else { &server.uri },
                "plays": kind.reports_plays().then_some(sends.plays),
                "likes": kind.sends_favorites().then_some(sends.likes),
                "stars": kind.imports_favorites(),
                "note": lock(&app.network.notes).get(&server.key()),
            })
        })
        .collect();
    json!({
        "lastfm": web(&settings.lastfm, "lastfm", TargetId::Lastfm, scrobble::is_available()),
        "librefm": web(&settings.librefm, "librefm", TargetId::Librefm, true),
        "listenbrainz": {
            "user": (!own.token.is_empty()).then_some(&own.user),
            "enabled": own.enabled,
            "server": own.api_root,
            "refused": refusal(TargetId::ListenBrainz),
            "importing": app.jobs.progress("loved:listenbrainz").is_some(),
        },
        "log": {
            "enabled": settings.csv_log.enabled,
            "exists": log_file(app).exists(),
        },
        "first_artist_only": settings.first_artist_only,
        "servers": servers,
        "rules": settings.rewrite.rules.len()
            + settings.rewrite.presets.len(),
    })
}

fn sign_in(app: &App, name: &str) -> Answer {
    let service = Service::named(name)?;
    let client = service
        .client()
        .ok_or_else(|| strings().lastfm_unavailable.to_string())?;
    let bound = scrobble::bind_callback_listener().map_err(|e| format!("{e:#}"))?;
    let (listener, port, expected) = bound;
    let url = client.auth_url(port, &expected);
    let network = Arc::clone(&app.network);
    let started = app.jobs.run(name, move |progress| {
        let session = scrobble::wait_for_callback(
            listener,
            &expected,
            scrobble::CALLBACK_TIMEOUT,
            progress.stop_flag(),
        )
        .and_then(|token| client.get_session(&token));
        let session = match session {
            Ok(session) => session,
            Err(SessionError::Cancelled) => return Ok(()),
            Err(
                SessionError::TokenExpired
                | SessionError::TimedOut
                | SessionError::NotAuthorized
                | SessionError::Denied,
            ) => return Err(strings().scrobble_auth_link_expired.to_string()),
            Err(error) => return Err(format!("{error:#}")),
        };
        if progress.is_stopped() {
            return Ok(());
        }
        network.vault.change(|accounts| {
            let state = service.state(&mut accounts.scrobble);
            state.session = Some(session);
            state.enabled = true;
        })?;
        network.apply_scrobbling();
        events::changed("scrobbling");
        Ok(())
    });
    if started {
        Ok(json!(url))
    } else {
        Err(strings().lastfm_status_awaiting.to_string())
    }
}

fn import_loved(app: &App, name: &str) -> Answer {
    let source = match name {
        "lastfm" => ImportSource::Lastfm,
        "librefm" => ImportSource::Librefm,
        "listenbrainz" => ImportSource::ListenBrainz,
        _ => return Err(format!("no such service: {name}")),
    };
    let settings = app.network.vault.with(|accounts| accounts.scrobble.clone());
    let library = Arc::clone(&app.library);
    app.jobs.run(&format!("loved:{name}"), move |_| {
        let repo = library.repo();
        let result = match loved::collect(repo, &settings, source) {
            None => return Ok(()),
            Some(Err(error)) => Err(format!("{error:#}")),
            Some(Ok(loved)) => repo
                .like_many(&loved.to_like)
                .map(|()| strings().scrobble_import_result(loved.found, loved.total))
                .map_err(text_of),
        };
        library.forget();
        events::library();
        events::say(&result.clone().unwrap_or_else(|error| error));
        result.map(|_| ())
    });
    Ok(Value::Null)
}

fn field_label(field: Field) -> String {
    let s = strings();
    match field {
        Field::Artist => &s.rule_field_artist,
        Field::Title => &s.rule_field_title,
        Field::Album => &s.rule_field_album,
        Field::AlbumArtist => &s.rule_field_album_artist,
    }
    .to_string()
}

fn preview(rewriter: &Rewriter, samples: &[rewrite::Sample]) -> Value {
    let found = rewrite::preview(rewriter, samples, EXAMPLES);
    let s = strings();
    json!({
        "summary": if found.tracks > 0 {
            s.rule_affects(&s.n_tracks(found.tracks as i64))
        } else {
            s.rule_no_matches.to_string()
        },
        "examples": found.examples,
    })
}

fn rules(app: &App) -> Value {
    let settings = app.network.vault.with(|accounts| accounts.scrobble.clone());
    let presets: Vec<Value> = PRESETS
        .iter()
        .map(|preset| {
            let text = |suffix: &str| {
                let name = format!("preset_{}{suffix}", preset.id);
                i18n::text(&name).unwrap_or(preset.id)
            };
            json!({
                "id": preset.id,
                "name": text(""),
                "about": text("_desc"),
                "on": settings.rewrite.presets.contains(preset.id),
                "example": [preset.example.0, preset.example.1],
            })
        })
        .collect();
    json!({
        "presets": presets,
        "rules": settings.rewrite.rules,
        "fields": Field::ALL.map(|field| json!([field, field_label(field)])),
    })
}

fn rule_of(args: &Args) -> Result<CustomRule, String> {
    let rule = args.get("rule").cloned().unwrap_or_default();
    let rule: CustomRule = serde_json::from_value(rule).map_err(text_of)?;
    Rewriter::for_rule(&rule)
        .map(|_| rule)
        .map_err(|error| strings().rule_invalid(&error))
}

pub fn run(app: &App, action: &str, args: &Args) -> Answer {
    match action {
        "state" => Ok(state(app)),
        "sign_in" => sign_in(app, args.text("service")?),
        "cancel" => {
            app.jobs.stop(args.text("service")?);
            Ok(Value::Null)
        }
        "sign_out" => match args.text("service")? {
            "listenbrainz" => change(app, |settings| {
                settings.listenbrainz.token.clear();
                settings.listenbrainz.user.clear();
            }),
            name => {
                let service = Service::named(name)?;
                change(app, |settings| service.state(settings).session = None)
            }
        },
        "token" => {
            let token = args.text("token")?.trim().to_string();
            let root = args.maybe_text("server").unwrap_or_default().trim();
            let root = if root.is_empty() {
                scrobble::LISTENBRAINZ_ROOT.to_string()
            } else {
                online::connect::server_url(root)
            };
            let user = scrobble::ListenBrainzClient::new(root.clone(), token.clone())
                .validate()
                .map_err(|e| format!("{e:#}"))?;
            change(app, |settings| {
                let own = &mut settings.listenbrainz;
                own.token = token;
                own.user = user;
                own.api_root = root;
                own.enabled = true;
            })
        }
        "enable" => {
            let on = args.on("on");
            let log = log_file(app).to_string_lossy().into_owned();
            let name = args.text("service")?;
            let service = Service::named(name);
            change(app, |settings| match name {
                "listenbrainz" => settings.listenbrainz.enabled = on,
                "log" => {
                    settings.csv_log.enabled = on;
                    settings.csv_log.path = log;
                }
                _ => {
                    if let Ok(service) = service {
                        service.state(settings).enabled = on;
                    }
                }
            })
        }
        "loves" => {
            let (service, on) = (Service::named(args.text("service")?)?, args.on("on"));
            change(app, |settings| service.state(settings).send_loves = on)
        }
        "first_artist" => {
            let on = args.on("on");
            change(app, |settings| settings.first_artist_only = on)
        }
        "server" => {
            let (key, on) = (args.text("server")?, args.on("on"));
            let plays = args.text("what")? == "plays";
            change(app, |settings| {
                let server = settings.server_mut(key);
                if plays {
                    server.plays = on;
                } else {
                    server.likes = on;
                }
            })
        }
        "log" => {
            let text = std::fs::read_to_string(log_file(app)).map_err(text_of)?;
            Ok(json!({ "name": "pawse-scrobbles.csv", "text": text }))
        }
        "import" => import_loved(app, args.text("service")?),
        "rules" => Ok(rules(app)),
        // How many tracks each preset changes. Reads all of them, hence apart from `rules`.
        "affected" => {
            let first_only = app
                .network
                .vault
                .with(|accounts| accounts.scrobble.first_artist_only);
            let samples = library_samples(app.library.repo(), first_only);
            if args.get("rule").is_some() {
                let rule = rule_of(args)?;
                let rewriter = Rewriter::for_rule(&rule)?;
                return Ok(preview(&rewriter, &samples));
            }
            Ok(PRESETS
                .iter()
                .map(|preset| preview(&Rewriter::for_preset(preset), &samples))
                .collect())
        }
        "preset" => {
            let (id, on) = (args.text("preset")?.to_string(), args.on("on"));
            change(app, |settings| {
                if on {
                    settings.rewrite.presets.insert(id);
                } else {
                    settings.rewrite.presets.remove(&id);
                }
            })
        }
        // Without `at` a new one.
        "rule" => {
            let (rule, at) = (rule_of(args)?, args.index("at").ok());
            if rule.pattern.is_empty() {
                return Err(strings().rule_find.to_string());
            }
            change(app, |settings| {
                let rules = &mut settings.rewrite.rules;
                match at.and_then(|at| rules.get_mut(at)) {
                    Some(old) => *old = rule,
                    None => rules.push(rule),
                }
            })
        }
        "remove_rule" => {
            let at = args.index("at")?;
            change(app, |settings| {
                if at < settings.rewrite.rules.len() {
                    settings.rewrite.rules.remove(at);
                }
            })
        }
        _ => Err(format!("no such command: scrobble.{action}")),
    }
}
