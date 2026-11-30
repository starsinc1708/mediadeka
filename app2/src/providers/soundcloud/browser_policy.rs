use url::Url;

pub(super) fn login_url(uri: &str) -> bool {
    Url::parse(uri).is_ok_and(|url| {
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none()
            && matches!(
                url.host_str(),
                Some(
                    "soundcloud.com"
                        | "www.soundcloud.com"
                        | "secure.soundcloud.com"
                        | "accounts.google.com"
                        | "www.facebook.com"
                        | "m.facebook.com"
                        | "appleid.apple.com"
                )
            )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_stays_on_first_party_and_known_identity_providers() {
        for allowed in [
            "https://soundcloud.com/signin",
            "https://secure.soundcloud.com/oauth/authorize",
            "https://accounts.google.com/o/oauth2/v2/auth",
            "https://appleid.apple.com/auth/authorize",
        ] {
            assert!(login_url(allowed));
        }
        for denied in [
            "http://soundcloud.com/signin",
            "https://soundcloud.com.example.org/signin",
            "https://soundcloud.com@other.example.org/",
            "https://user@soundcloud.com/",
            "https://soundcloud.com:8080/signin",
        ] {
            assert!(!login_url(denied));
        }
    }
}
