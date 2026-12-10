use super::{Endpoint, UNKNOWN, artwork, endpoint};
use ureq::http::{HeaderMap, Uri};

fn spotify_endpoint(mut parts: std::str::Split<'_, char>) -> Endpoint {
    let (operation, path) = match (parts.next(), parts.next(), parts.next()) {
        (Some("search"), _, _) => ("search", "/v1/search"),
        (Some("albums"), Some(_), Some("tracks")) => ("album_tracks", "/v1/albums/{id}/tracks"),
        (Some("albums"), _, _) => ("album", "/v1/albums/{id}"),
        (Some("artists"), Some(_), Some("albums")) => ("artist_albums", "/v1/artists/{id}/albums"),
        (Some("artists"), _, _) => ("artist", "/v1/artists/{id}"),
        (Some("playlists"), Some(_), Some("tracks" | "items")) => {
            ("playlist_tracks", "/v1/playlists/{id}/items")
        }
        (Some("playlists"), _, _) => ("playlist", "/v1/playlists/{id}"),
        (Some("tracks"), None, _) => ("track_batch", "/v1/tracks"),
        (Some("tracks"), _, _) => ("track", "/v1/tracks/{id}"),
        (Some("me"), Some("tracks"), Some("contains")) => ("check_likes", "/v1/me/tracks/contains"),
        (Some("me"), Some("library"), Some("contains")) => {
            ("check_likes", "/v1/me/library/contains")
        }
        (Some("me"), Some("library"), None) => ("like_write", "/v1/me/library"),
        (Some("me"), Some("tracks"), _) => ("library_tracks", "/v1/me/tracks"),
        (Some("me"), Some("playlists"), _) => ("library_playlists", "/v1/me/playlists"),
        (Some("me"), None, _) => ("profile", "/v1/me"),
        _ => ("other", "redacted"),
    };
    endpoint("spotify", "spotify_web_api", operation, path)
}

fn yandex_endpoint(mut parts: std::str::Split<'_, char>) -> Endpoint {
    let (operation, path) = match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some("search"), _, _, _) => ("search", "/search"),
        (Some("tracks"), Some(_), Some("lyrics"), _) => ("lyrics", "/tracks/{id}/lyrics"),
        (Some("tracks"), Some(_), Some("credits"), _) => ("credits", "/tracks/{id}/credits"),
        (Some("tracks"), None, _, _) => ("track_batch", "/tracks"),
        (Some("tracks"), Some(_), None, _) => ("track", "/tracks/{id}"),
        (Some("albums"), Some(_), Some("with-tracks"), _) => ("album", "/albums/{id}/with-tracks"),
        (Some("artists"), Some(_), Some("brief-info"), _) => ("artist", "/artists/{id}/brief-info"),
        (Some("artists"), Some(_), Some("direct-albums"), _) => {
            ("artist_albums", "/artists/{id}/direct-albums")
        }
        (Some("users"), Some(_), Some("likes"), Some("tracks")) => {
            ("library_tracks", "/users/{id}/likes/tracks")
        }
        (Some("users"), Some(_), Some("likes"), Some("playlists")) => {
            ("liked_playlists", "/users/{id}/likes/playlists")
        }
        (Some("users"), Some(_), Some("playlists"), Some("list")) => {
            ("library_playlists", "/users/{id}/playlists/list")
        }
        (Some("users"), Some(_), Some("playlists"), Some(_)) => {
            ("playlist", "/users/{id}/playlists/{id}")
        }
        (Some("account"), Some("status"), _, _) => ("profile", "/account/status"),
        (Some("landing-blocks" | "landing"), _, _, _) => ("editorial_home", "/landing/{section}"),
        (Some("wheel"), Some("new"), _, _) => ("home_wheel", "/wheel/new"),
        (Some("tracks"), Some(_), Some("download-info"), _) => {
            ("stream", "/tracks/{id}/download-info")
        }
        (Some("rotor"), _, _, _) => ("station", "/rotor/{route}"),
        (Some("landing3"), _, _, _) => ("home", "/landing3"),
        _ => ("other", "redacted"),
    };
    endpoint("yandex", "yandex_api", operation, path)
}

pub(super) fn normalize(uri: &Uri) -> Endpoint {
    let host = uri.host().unwrap_or_default().to_ascii_lowercase();
    let mut parts = uri.path().trim_start_matches('/').split('/');
    match host.as_str() {
        "api.spotify.com" if parts.next() == Some("v1") => spotify_endpoint(parts),
        "accounts.spotify.com" if uri.path() == "/api/token" => {
            endpoint("spotify", "ureq", "oauth_token", "/api/token")
        }
        "api.music.yandex.net" => yandex_endpoint(parts),
        "lrclib.net" => endpoint("lrclib", "ureq", "lyrics", "redacted"),
        "lrc.red" => endpoint("lrc_red", "ureq", "lyrics", "redacted"),
        "api.genius.com" => endpoint("genius", "ureq", "lyrics_metadata", "redacted"),
        "open.spotify.com" | "open.spotifycdn.com" => {
            endpoint("spotify", "ureq", "pathfinder_discovery", "redacted")
        }
        "i.scdn.co" | "dailymix-images.scdn.co" => artwork("spotify"),
        "avatars.yandex.net" | "avatars.mds.yandex.net" => artwork("yandex"),
        "music.youtube.com" if uri.path() == "/image/mixart" => artwork("youtube_music"),
        "music.youtube.com" | "www.youtube.com" if uri.path().starts_with("/youtubei/v1/") => {
            let op = match uri.path().rsplit('/').next() {
                Some("browse") => "browse",
                Some("search") => "search",
                Some("player") => "player",
                Some("next") => "queue",
                _ => "youtube_api",
            };
            endpoint("youtube_music", "innertube", op, "redacted")
        }
        "oauth.yandex.ru" if uri.path() == "/token" => {
            endpoint("yandex", "oauth", "oauth_token", "/token")
        }
        "oauth.yandex.ru" if uri.path() == "/device/code" => {
            endpoint("yandex", "oauth", "oauth_device", "/device/code")
        }
        "api-v2.soundcloud.com" => {
            let op = match parts.next() {
                Some("me") => "profile",
                Some("tracks") => "track",
                Some("playlists") => "playlist",
                Some("users") => "user_catalog",
                Some("search") => "search",
                Some("stream") => "feed",
                Some("likes") => "likes",
                Some("resolve") => "resolve",
                _ => "soundcloud_api",
            };
            endpoint("soundcloud", "soundcloud_api", op, "redacted")
        }
        "soundcloud.com" | "secure.soundcloud.com" => {
            endpoint("soundcloud", "ureq", "web_account", "redacted")
        }
        "api-partner.spotify.com" => endpoint("spotify", "pathfinder", "query", "redacted"),
        "musicbrainz.org" => metadata("musicbrainz"),
        "api.listenbrainz.org" => {
            let op = match uri.path() {
                "/1/validate-token" => "validate_token",
                "/1/submit-listens" => "submit_listens",
                "/1/latest-import" => "latest_import",
                "/1/feedback/recording-feedback" | "/1/recommendation/feedback/submit" => {
                    "feedback"
                }
                p if p.starts_with("/1/user/") && p.ends_with("/listens") => "listen_history",
                p if p.starts_with("/1/user/") && p.ends_with("/playing-now") => "playing_now",
                p if p.starts_with("/1/user/") && p.ends_with("/listen-count") => "listen_count",
                p if p.starts_with("/1/stats/") => "statistics",
                p if p.starts_with("/1/lb-radio/") || p.starts_with("/1/cf/recommendation/") => {
                    "recommendations"
                }
                _ => "listenbrainz_api",
            };
            endpoint("listenbrainz", "ureq", op, "redacted")
        }
        "api.deezer.com" | "www.deezer.com" => metadata("deezer"),
        "itunes.apple.com" | "music.apple.com" => metadata("apple_music"),
        "tidal.com" => metadata("tidal"),
        "genius.com" | "www.genius.com" => metadata("genius"),
        "ws.audioscrobbler.com" => endpoint("lastfm", "ureq", "scrobble_api", "redacted"),
        "api.musiccloud.io" => metadata("musiccloud"),
        "soloist-builds.spotifycdn.com" => {
            endpoint("spotify", "ureq_soloist", "installer_download", "redacted")
        }
        "i.ytimg.com" | "lh3.googleusercontent.com" => artwork("youtube_music"),
        "i1.sndcdn.com" | "al.sndcdn.com" => artwork("soundcloud"),
        _ => UNKNOWN,
    }
}

fn metadata(provider: &'static str) -> Endpoint {
    endpoint(provider, "ureq_metadata", "public_metadata", "redacted")
}

pub(super) fn private_route(mut fallback: Endpoint, path: &str) -> Endpoint {
    let mut parts = path.trim_end_matches('/').rsplit('/');
    let last = parts.next().unwrap_or_default();
    let previous = parts.next();
    fallback.operation = match (fallback.provider, previous, last.trim_end_matches(".view")) {
        ("opensubsonic", Some("rest"), "getAlbum") => "album",
        ("opensubsonic", Some("rest"), "getArtist") => "artist",
        ("opensubsonic", Some("rest"), "getSong") => "track",
        ("opensubsonic", Some("rest"), "getPlaylist") => "playlist",
        ("opensubsonic", Some("rest"), "search3") => "search",
        ("opensubsonic", Some("rest"), "ping") => "profile",
        ("jellyfin", Some("Items"), _) => "item",
        ("jellyfin", _, "Items") => "catalog",
        ("jellyfin", Some("Users"), "AuthenticateByName") => "sign_in",
        _ => fallback.operation,
    };
    fallback
}

pub(super) fn auth_code(value: &str) -> Option<&'static str> {
    match value {
        "expired_token" | "token_expired" => Some("expired_token"),
        "invalid_grant" => Some("invalid_grant"),
        "insufficient_scope" => Some("insufficient_scope"),
        "invalid_token" => Some("invalid_token"),
        _ => None,
    }
}

pub(super) fn challenge(headers: &HeaderMap) -> Option<&'static str> {
    headers
        .get_all(ureq::http::header::WWW_AUTHENTICATE)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .find_map(challenge_value)
}

fn challenge_value(value: &str) -> Option<&'static str> {
    let (scheme, parameters) = value.trim().split_once(char::is_whitespace)?;
    if !scheme.eq_ignore_ascii_case("bearer") && !scheme.eq_ignore_ascii_case("oauth") {
        return None;
    }
    let mut input = parameters.trim();
    while !input.is_empty() {
        let (key, tail) = input.split_once('=')?;
        if !key
            .trim()
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return None;
        }
        let tail = tail.trim_start();
        let (value, rest) = if let Some(quoted) = tail.strip_prefix('"') {
            let end = quoted.find(['"', '\\'])?;
            if !quoted[end..].starts_with('"') {
                return None;
            }
            (&quoted[..end], quoted[end + 1..].trim_start())
        } else {
            let end = tail.find(',').unwrap_or(tail.len());
            (tail[..end].trim(), &tail[end..])
        };
        if !rest.is_empty() && !rest.starts_with(',') {
            return None;
        }
        if key.trim().eq_ignore_ascii_case("error") {
            return auth_code(value);
        }
        input = rest.strip_prefix(',').unwrap_or_default().trim_start();
    }
    None
}
