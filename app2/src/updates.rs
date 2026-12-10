use std::{cmp::Ordering, io::Read, time::Duration};

use serde_json::Value;
use ureq::{
    Body,
    http::{Response, StatusCode},
};

pub(crate) const INSTALLED_VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES_API: &str = "https://api.github.com/repositories/1474746614/releases?per_page=100";
const RELEASES_WEB: &str = "https://github.com/starsinc1708/mediadeka/releases";
const MAX_RESPONSE_BYTES: u64 = 1024 * 1024;
const MAX_NOTES_CHARS: usize = 12_000;
const MAX_NOTES_LINES: usize = 160;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Channel {
    Preview,
    Stable,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Version {
    numbers: [u32; 3],
    channel: Channel,
}

impl Version {
    fn parse(version: &str) -> Option<Self> {
        let (version, channel) = version
            .strip_suffix("-preview")
            .map_or((version, Channel::Stable), |version| {
                (version, Channel::Preview)
            });
        let mut parts = version.split('.');
        let mut numbers = [0; 3];
        for number in &mut numbers {
            let part = parts.next()?;
            if !part.bytes().all(|byte| byte.is_ascii_digit())
                || (part.len() > 1 && part.starts_with('0'))
            {
                return None;
            }
            *number = part.parse().ok()?;
        }
        parts.next().is_none().then_some(Self { numbers, channel })
    }

    fn compare_to_installed(self, installed: Self) -> Ordering {
        if installed.channel == Channel::Stable {
            self.numbers.cmp(&installed.numbers)
        } else {
            self.cmp(&installed)
        }
    }
}

#[derive(Debug)]
pub(crate) struct Release {
    tag: String,
    notes: String,
    deb_name: Option<String>,
    comparison: Ordering,
}

impl Release {
    pub(crate) fn tag(&self) -> &str {
        &self.tag
    }

    pub(crate) fn url(&self) -> String {
        format!("{RELEASES_WEB}/tag/{}", self.tag)
    }

    pub(crate) fn notes(&self) -> &str {
        &self.notes
    }

    pub(crate) fn comparison(&self) -> Ordering {
        self.comparison
    }

    pub(crate) fn manual_deb_command(&self) -> Option<String> {
        let name = self.deb_name.as_deref()?;
        (self.comparison != Ordering::Less).then(|| format!("sudo apt install ./{name}"))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CheckError {
    Network,
    HttpStatus(u16),
    RateLimited,
    IncompleteResponse,
    InvalidResponse,
    UnsupportedInstalledVersion,
}

pub(crate) fn check() -> Result<Option<Release>, CheckError> {
    crate::runtime::assert_not_foreground("checking for updates");
    let response = crate::providers::http_agent()
        .get(RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .header(
            "User-Agent",
            concat!("Mediadeka/", env!("CARGO_PKG_VERSION")),
        )
        .config()
        .https_only(true)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(3)))
        .timeout_global(Some(Duration::from_secs(8)))
        .build()
        .call()
        .map_err(|_| CheckError::Network)?;
    read_response(response)
}

fn read_response(mut response: Response<Body>) -> Result<Option<Release>, CheckError> {
    let status = response.status();
    if status == StatusCode::TOO_MANY_REQUESTS
        || (status == StatusCode::FORBIDDEN
            && (response
                .headers()
                .get("x-ratelimit-remaining")
                .is_some_and(|remaining| remaining.as_bytes() == b"0")
                || crate::providers::diagnostic_retry_after(
                    response.headers(),
                    std::time::SystemTime::now(),
                )
                .is_some()))
    {
        return Err(CheckError::RateLimited);
    }
    if status != StatusCode::OK {
        return Err(CheckError::HttpStatus(status.as_u16()));
    }
    if response.headers().get_all("link").iter().any(|header| {
        header
            .to_str()
            .map_or(true, |links| links.contains("rel=\"next\""))
    }) {
        return Err(CheckError::IncompleteResponse);
    }
    let body = crate::telemetry::api_body(response.body_mut().as_reader());
    read_release(body, INSTALLED_VERSION)
}

fn read_release(reader: impl Read, installed_version: &str) -> Result<Option<Release>, CheckError> {
    let mut body = Vec::new();
    reader
        .take(MAX_RESPONSE_BYTES + 1)
        .read_to_end(&mut body)
        .map_err(|_| CheckError::Network)?;
    if body.len() as u64 > MAX_RESPONSE_BYTES {
        return Err(CheckError::IncompleteResponse);
    }
    let releases: Vec<Value> =
        serde_json::from_slice(&body).map_err(|_| CheckError::InvalidResponse)?;
    let installed =
        Version::parse(installed_version).ok_or(CheckError::UnsupportedInstalledVersion)?;
    let latest = releases
        .iter()
        .filter_map(|release| {
            if release["draft"].as_bool() != Some(false) {
                return None;
            }
            let tag = release["tag_name"].as_str()?;
            let version = Version::parse(tag.strip_prefix('v')?)?;
            Some((version, tag, release))
        })
        .max_by_key(|(version, _, _)| *version);
    Ok(latest.map(|(version, tag, release)| Release {
        tag: tag.into(),
        notes: plain_notes(release["body"].as_str().unwrap_or_default()),
        deb_name: published_deb(release, tag),
        comparison: version.compare_to_installed(installed),
    }))
}

fn plain_notes(body: &str) -> String {
    let mut notes = String::new();
    let mut lines = 1;
    let characters = body.trim().chars().filter(|ch| {
        let bidi_control = matches!(
            ch,
            '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        );
        *ch == '\n' || !(ch.is_control() || bidi_control)
    });
    for (index, ch) in characters.enumerate() {
        if index == MAX_NOTES_CHARS || (ch == '\n' && lines == MAX_NOTES_LINES) {
            notes.push('…');
            break;
        }
        lines += usize::from(ch == '\n');
        notes.push(ch);
    }
    notes
}

fn published_deb(release: &Value, tag: &str) -> Option<String> {
    let name = format!("Mediadeka-{}-linux-x64.deb", tag.strip_prefix('v')?);
    let canonical_url = format!("{RELEASES_WEB}/download/{tag}/{name}");
    release["assets"]
        .as_array()?
        .iter()
        .any(|asset| {
            asset["name"].as_str() == Some(&name)
                && asset["state"].as_str() == Some("uploaded")
                && asset["browser_download_url"].as_str() == Some(&canonical_url)
                && asset["size"].as_u64().is_some_and(|size| size > 0)
        })
        .then_some(name)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn select(value: Value, installed: &str) -> Option<Release> {
        read_release(value.to_string().as_bytes(), installed).unwrap()
    }

    #[test]
    fn supported_versions_are_canonical_and_sorted_numerically() {
        let parse = |value| Version::parse(value).unwrap();
        assert!(parse("0.1.10-preview") > parse("0.1.9"));
        assert!(parse("0.1.10") > parse("0.1.10-preview"));
        assert_eq!(
            parse("0.1.10").compare_to_installed(parse("0.1.10-preview")),
            Ordering::Greater
        );
        for malformed in [
            "0.01.4",
            "0.1",
            "0.1.4.0",
            "0.1.4-rc1",
            "0.1.4+1",
            "0.1.+4",
            "0.1.4 ",
            "0.1.4294967296",
        ] {
            assert_eq!(Version::parse(malformed), None, "{malformed}");
        }
    }

    #[test]
    fn live_preview_shape_matches_the_installed_cargo_version() {
        let release = select(
            json!([{
                "tag_name": "v0.1.4-preview", "draft": false, "prerelease": true,
                "body": "## Что нового\n\n[Ссылка](https://example.test)",
                "html_url": "https://example.test/fake"
            }]),
            "0.1.4",
        )
        .unwrap();
        assert_eq!(release.comparison(), Ordering::Equal);
        assert_eq!(release.url(), format!("{RELEASES_WEB}/tag/v0.1.4-preview"));
        assert_eq!(
            release.notes(),
            "## Что нового\n\n[Ссылка](https://example.test)"
        );
    }

    #[test]
    fn newest_published_version_wins_over_drafts_and_malformed_tags() {
        let releases = json!([
            {"tag_name": "v0.1.9", "draft": false},
            {"tag_name": "v10.1.0", "draft": true},
            {"tag_name": "v9.0.0/extra", "draft": false},
            {"tag_name": "v8.0.0"},
            {"tag_name": 7, "draft": false},
            false,
            {"tag_name": "v0.1.10-preview", "draft": false, "body": null}
        ]);
        let release = select(releases.clone(), "0.1.4").unwrap();
        assert_eq!(release.tag(), "v0.1.10-preview");
        assert_eq!(release.comparison(), Ordering::Greater);
        assert!(release.notes().is_empty());
        assert_eq!(
            select(releases, "0.2.0").unwrap().comparison(),
            Ordering::Less
        );
        assert!(select(json!([{"tag_name": "v0.1.5", "draft": true}]), "0.1.4").is_none());
    }

    #[test]
    fn only_a_complete_http_200_response_can_be_used() {
        let forbidden = CheckError::HttpStatus(403);
        let limited = CheckError::RateLimited;
        for (status, header, expected) in [
            (403, None, forbidden),
            (403, Some(("x-ratelimit-remaining", "5")), forbidden),
            (403, Some(("retry-after", "unknown")), forbidden),
            (403, Some(("x-ratelimit-remaining", "0")), limited),
            (403, Some(("retry-after", "30")), limited),
            (429, None, limited),
            (
                500,
                Some(("retry-after", "30")),
                CheckError::HttpStatus(500),
            ),
        ] {
            let mut response = Response::builder().status(status);
            if let Some((name, value)) = header {
                response = response.header(name, value);
            }
            let response = response.body(Body::builder().data(b"[]".to_vec())).unwrap();
            assert_eq!(read_response(response).unwrap_err(), expected);
        }

        let response = Response::builder()
            .status(StatusCode::FOUND)
            .header("Location", "https://example.test/untrusted")
            .body(Body::builder().data(b"[]".to_vec()))
            .unwrap();
        assert_eq!(
            read_response(response).unwrap_err(),
            CheckError::HttpStatus(302)
        );

        let response = Response::builder()
            .status(StatusCode::OK)
            .header("Link", "<https://example.test/page2>; rel=\"next\"")
            .body(Body::builder().data(b"[]".to_vec()))
            .unwrap();
        assert_eq!(
            read_response(response).unwrap_err(),
            CheckError::IncompleteResponse
        );
    }

    #[test]
    fn read_and_display_limits_reject_oversized_feeds_and_bound_notes() {
        let mut at_limit = b"[]".to_vec();
        at_limit.resize(MAX_RESPONSE_BYTES as usize, b' ');
        assert!(
            read_release(at_limit.as_slice(), "0.1.4")
                .unwrap()
                .is_none()
        );
        at_limit.push(b' ');
        assert_eq!(
            read_release(at_limit.as_slice(), "0.1.4").unwrap_err(),
            CheckError::IncompleteResponse
        );
        assert_eq!(
            read_release(br#"{"message":"bad feed"}"#.as_slice(), "0.1.4").unwrap_err(),
            CheckError::InvalidResponse
        );
        assert_eq!(plain_notes("A\r\n\u{202e}Б"), "A\nБ");
        let notes = plain_notes(&"я".repeat(MAX_NOTES_CHARS + 1));
        assert_eq!(notes.chars().count(), MAX_NOTES_CHARS + 1);
        assert!(notes.ends_with('…'));
        let lines = plain_notes(&"я\n".repeat(MAX_NOTES_LINES + 1));
        assert_eq!(lines.lines().count(), MAX_NOTES_LINES);
        assert!(lines.ends_with('…'));
    }

    #[test]
    fn manual_deb_command_requires_the_exact_uploaded_asset() {
        let tag = "v0.1.4-preview";
        let name = "Mediadeka-0.1.4-preview-linux-x64.deb";
        let mut release = json!({
            "tag_name": tag, "draft": false,
            "assets": [{
                "name": name, "state": "uploaded", "size": 23651056,
                "browser_download_url": format!("{RELEASES_WEB}/download/{tag}/{name}")
            }]
        });
        assert_eq!(
            select(json!([&release]), "0.1.4")
                .unwrap()
                .manual_deb_command()
                .as_deref(),
            Some("sudo apt install ./Mediadeka-0.1.4-preview-linux-x64.deb")
        );
        assert!(
            select(json!([&release]), "0.1.5")
                .unwrap()
                .manual_deb_command()
                .is_none()
        );
        release["assets"][0]["state"] = json!("open");
        assert!(
            select(json!([&release]), "0.1.4")
                .unwrap()
                .manual_deb_command()
                .is_none()
        );
        release["assets"][0]["state"] = json!("uploaded");
        release["assets"][0]["browser_download_url"] =
            json!(format!("https://example.test/{name}"));
        assert!(
            select(json!([&release]), "0.1.4")
                .unwrap()
                .manual_deb_command()
                .is_none()
        );
    }
}
