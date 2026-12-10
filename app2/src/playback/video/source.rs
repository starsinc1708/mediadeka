use std::path::PathBuf;

use sha2::{Digest, Sha256};
use url::Url;

#[derive(Clone, Debug)]
pub(crate) enum VideoSource {
    File(PathBuf),
    TorrServer(TorrServerStream),
    Jellyfin {
        account: crate::storage::Account,
        item: String,
        resume_ms: u64,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct TorrServerStream {
    url: String,
    key: [u8; 32],
}

impl TorrServerStream {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        let authority = value.split_once("://")?.1.split(['/', '?', '#']).next()?;
        if authority.contains('@') {
            return None;
        }
        let mut url = Url::parse(value).ok()?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || url.path() != "/stream"
        {
            return None;
        }
        let mut hash = None;
        let mut index = None;
        let mut play = false;
        for (name, value) in url.query_pairs() {
            match name.as_ref() {
                "link"
                    if hash.is_none()
                        && value.len() == 40
                        && value.bytes().all(|c| c.is_ascii_hexdigit()) =>
                {
                    hash = Some(value.to_ascii_lowercase());
                }
                "index"
                    if index.is_none()
                        && !value.is_empty()
                        && value.bytes().all(|c| c.is_ascii_digit()) =>
                {
                    index = value.parse::<u32>().ok().filter(|index| *index > 0);
                    index?;
                }
                "play" if !play && value.is_empty() => play = true,
                _ => return None,
            }
        }
        let (hash, index) = (hash?, index?);
        if !play {
            return None;
        }
        url.set_query(None);
        let canonical = format!("{url}?link={hash}&index={index}&play");
        let mut digest = Sha256::new();
        digest.update(b"mediadeka:torrserver-stream:v1\0");
        digest.update(canonical.as_bytes());
        Some(Self {
            url: canonical,
            key: digest.finalize().into(),
        })
    }

    pub(in crate::playback) fn input(&self) -> &str {
        &self.url
    }
    pub(super) fn key(&self) -> [u8; 32] {
        self.key
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn canonical_stream_identity_ignores_query_order_and_case() {
        let a = TorrServerStream::parse(&format!(
            "HTTP://LOCALHOST:80/stream?index=01&play&link={HASH}"
        ))
        .unwrap();
        let b = TorrServerStream::parse(&format!(
            "http://localhost/stream?link={}&index=1&play=",
            HASH.to_uppercase()
        ))
        .unwrap();
        assert_eq!(a.url, b.url);
        assert_eq!(a.key, b.key);
        assert_ne!(
            a.key,
            TorrServerStream::parse(&format!("http://localhost/stream?link={HASH}&index=2&play"))
                .unwrap()
                .key
        );
        assert_ne!(
            a.key,
            TorrServerStream::parse(&format!(
                "https://localhost/stream?link={HASH}&index=1&play"
            ))
            .unwrap()
            .key
        );
    }

    #[test]
    fn rejects_credentials_extra_options_and_non_stream_targets() {
        for url in [
            format!("http://user@localhost/stream?link={HASH}&index=1&play"),
            format!("http://@localhost/stream?link={HASH}&index=1&play"),
            format!("file:///stream?link={HASH}&index=1&play"),
            format!("http://localhost/stream?link={HASH}&index=1&play&save"),
            format!("http://localhost/stream?link={HASH}&index=1&play&tls_verify=no"),
            format!("http://localhost/stream?link={HASH}&index=1&play#fragment"),
            format!("http://localhost/stream?link={HASH}&index=1&index=2&play"),
            format!("http://localhost/stream?link={HASH}&index=0&play"),
            format!("http://localhost/stream?link={HASH}&index=1"),
        ] {
            assert!(TorrServerStream::parse(&url).is_none(), "{url}");
        }
    }
}
