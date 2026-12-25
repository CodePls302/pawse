//! What the Rust side has to tell the app without being asked: a server answered, a track
//! can go on. `jni.rs` installs the way there; without one nothing is listening.

use std::path::Path;
use std::sync::OnceLock;

use serde_json::{Value, json};

type Listener = Box<dyn Fn(&str) + Send + Sync>;

static LISTENER: OnceLock<Listener> = OnceLock::new();

pub fn listen(listener: impl Fn(&str) + Send + Sync + 'static) {
    let _ = LISTENER.set(Box::new(listener));
}

fn send(event: &Value) {
    if let Some(listener) = LISTENER.get() {
        listener(&event.to_string());
    }
}

/// A track that was waited for is there.
pub fn audio() {
    send(&json!({ "event": "audio" }));
}

/// Something happened on the device that is played on, see `Casting::news`.
pub fn cast() {
    send(&json!({ "event": "cast" }));
}

/// A browser wants the player to do something, see `WebRemote::hear`.
pub fn remote(order: &Value) {
    let mut event = order.clone();
    event["event"] = json!("remote");
    send(&event);
}

/// Tracks, likes or playlists are different now.
pub fn library() {
    send(&json!({ "event": "library" }));
}

/// There are new files in this folder that Android does not know of.
pub fn files(folder: &Path) {
    send(&json!({ "event": "files", "folder": folder.to_string_lossy() }));
}

/// Something about `what` changed: `servers`, `lyrics`, `scrobbling`, `artist`, `jobs`,
/// `cast`, `volume`.
pub fn changed(what: &str) {
    send(&json!({ "event": "changed", "what": what }));
}

/// Show the listener a message.
pub fn say(text: &str) {
    log::info!("{text}");
    send(&json!({ "event": "say", "text": text }));
}
