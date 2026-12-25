//! In a process of its own: the keys are chosen once for each.

use secret_store::{KEY_LEN, Source};

#[derive(serde::Serialize, serde::Deserialize)]
struct Login {
    #[serde(with = "secret_store::serde_string")]
    token: String,
}

#[test]
fn a_key_the_app_keeps_seals_and_opens() {
    assert_eq!(secret_store::init_with([7; KEY_LEN]), Source::App);
    let token = "a token".to_string();
    let kept = serde_json::to_string(&Login { token }).unwrap();
    assert!(!kept.contains("a token"), "{kept}");
    let back: Login = serde_json::from_str(&kept).unwrap();
    assert_eq!(back.token, "a token");
}
