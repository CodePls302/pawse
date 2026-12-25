use crate::SharedString;

named! {
    pub struct StreamingStrings {
        pub spotify_desc: SharedString,
        pub spotify_client_id: SharedString,
        pub spotify_connect: SharedString,
        pub spotify_waiting: SharedString,
        pub spotify_cancel: SharedString,
        pub spotify_dashboard: SharedString,
        pub spotify_redirect: SharedString,
        pub spotify_copy_redirect: SharedString,
        pub spotify_fill_client_id: SharedString,
        pub youtube_desc: SharedString,
        pub youtube_desc_phone: SharedString,
        pub youtube_import_from: SharedString,
        pub youtube_cookie: SharedString,
        pub youtube_connect: SharedString,
        pub youtube_fill_cookie: SharedString,
        pub youtube_not_signed_in: SharedString,
        pub youtube_preparing: SharedString,
        pub youtube_choose_account: SharedString,
        pub youtube_single_account: SharedString,
        pub youtube_wrong_account: SharedString,
        pub playback_note: SharedString,
    }
}

pub fn streaming_strings() -> &'static StreamingStrings {
    &EN
}

static EN: StreamingStrings = StreamingStrings {
    spotify_desc: SharedString::new_static(
        "Brings your Liked Songs, saved albums and your own playlists into the library. \
         Spotify does not let other apps play its audio, so each track is played from \
         the matching recording on YouTube Music. Needs Spotify Premium and a free \
         Spotify developer app: open the dashboard, create an app with the Web API, add \
         the redirect URI below, add your account under User Management, then paste the \
         app's Client ID here.",
    ),
    spotify_client_id: SharedString::new_static("Client ID"),
    spotify_connect: SharedString::new_static("Connect"),
    spotify_waiting: SharedString::new_static("Waiting for you to allow access in the browser…"),
    spotify_cancel: SharedString::new_static("Cancel"),
    spotify_dashboard: SharedString::new_static("Open the Spotify dashboard"),
    spotify_redirect: SharedString::new_static("Redirect URI"),
    spotify_copy_redirect: SharedString::new_static("Copy"),
    spotify_fill_client_id: SharedString::new_static("Paste the Client ID of your Spotify app"),
    youtube_desc: SharedString::new_static(
        "Brings your liked songs, library songs and playlists into the library and plays \
         them in Pawse. Sign in at music.youtube.com in your browser, then import the \
         sign-in from that browser, or paste a Cookie header copied from it. Only YouTube \
         cookies are kept, sealed like your other passwords.",
    ),
    youtube_desc_phone: SharedString::new_static(
        "Brings your liked songs, library songs and playlists into the library and plays \
         them in Pawse. Android keeps other apps away from a browser's sign-in, so copy the \
         Cookie header of a signed-in music.youtube.com request, for example from a computer's \
         browser, and paste it here. Only YouTube cookies are kept, sealed on this phone.",
    ),
    youtube_import_from: SharedString::new_static("Choose an account from"),
    youtube_cookie: SharedString::new_static("…or paste a Cookie header"),
    youtube_connect: SharedString::new_static("Connect"),
    youtube_fill_cookie: SharedString::new_static(
        "Paste the Cookie header from a music.youtube.com request",
    ),
    youtube_not_signed_in: SharedString::new_static(
        "No YouTube sign-in was found. Sign in at music.youtube.com in that browser first.",
    ),
    youtube_preparing: SharedString::new_static("Importing sign-in…"),
    youtube_choose_account: SharedString::new_static("Choose a YouTube Music account to connect"),
    youtube_single_account: SharedString::new_static(
        "YouTube returned one account. Select it to connect, or switch accounts at music.youtube.com and import again.",
    ),
    youtube_wrong_account: SharedString::new_static(
        "Pawse couldn't confirm that account. Switch to it at music.youtube.com, then import again. Nothing was saved.",
    ),
    playback_note: SharedString::new_static(
        "Spotify tracks play from matched YouTube Music audio. Connecting a YouTube Music \
         Premium account enables higher audio quality for both services.",
    ),
};
