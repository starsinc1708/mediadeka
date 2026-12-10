use serde_json::Value;
use std::{collections::HashSet, sync::atomic::AtomicBool};

use super::{
    Credentials, PROVIDER, ProviderError, catalog::Client, check_cancelled, invalid_response,
    valid_item_id,
};

pub(crate) const PAGE_SIZE: usize = 60;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Collection {
    #[default]
    Library,
    Seasons(String),
    Episodes(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Movie,
    Series,
    Season,
    Episode,
}

#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub year: Option<u16>,
    pub index: Option<u32>,
    pub season: Option<u32>,
    pub series_id: Option<String>,
    pub series_name: Option<String>,
    pub series_image_tag: Option<String>,
    pub overview: Option<String>,
    pub image_tag: Option<String>,
    pub played: bool,
    pub position_ms: u64,
    pub duration_ms: Option<u64>,
    pub playable: bool,
}

impl Entry {
    pub(crate) fn children(&self) -> Option<Collection> {
        match self.kind {
            Kind::Series => Some(Collection::Seasons(self.id.clone())),
            Kind::Season => Some(Collection::Episodes(self.id.clone())),
            _ => None,
        }
    }
}

pub(crate) struct Page {
    pub entries: Vec<Entry>,
    pub next: Option<usize>,
    pub skipped: usize,
}

pub(crate) fn page(
    credentials: &Credentials,
    profile: &str,
    collection: &Collection,
    offset: usize,
    cancelled: &AtomicBool,
) -> Result<Page, ProviderError> {
    check_cancelled(cancelled)?;
    let offset_string = offset.to_string();
    let limit = PAGE_SIZE.to_string();
    let (parent, types, recurse, sort) = match collection {
        Collection::Library => (None, "Movie,Series", "true", "SortName"),
        Collection::Seasons(parent) => (Some(parent), "Season", "false", "IndexNumber,SortName"),
        Collection::Episodes(parent) => (Some(parent), "Episode", "false", "IndexNumber,SortName"),
    };
    let mut params = vec![
        ("IncludeItemTypes", types),
        ("Recursive", recurse),
        ("StartIndex", offset_string.as_str()),
        ("Limit", limit.as_str()),
        ("SortBy", sort),
        ("SortOrder", "Ascending"),
        ("EnableUserData", "true"),
    ];
    if let Some(parent) = parent {
        if !valid_item_id(parent) {
            return Err(invalid_response(PROVIDER));
        }
        params.push(("ParentId", parent.as_str()));
    } else {
        params.push(("CollapseBoxSetItems", "false"));
    }
    let client = Client::scoped(credentials, profile, cancelled)?;
    let data = client.request_with_fields("Items", &params, "Overview")?;
    let rows = data["Items"]
        .as_array()
        .ok_or_else(|| invalid_response(PROVIDER))?;
    let total = data["TotalRecordCount"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok());
    if rows.len() > PAGE_SIZE
        || data["StartIndex"]
            .as_u64()
            .is_some_and(|n| n != offset as u64)
    {
        return Err(invalid_response(PROVIDER));
    }
    let end = offset
        .checked_add(rows.len())
        .ok_or_else(|| invalid_response(PROVIDER))?;
    if total.is_some_and(|n| (!rows.is_empty() && end > n) || (rows.is_empty() && offset < n)) {
        return Err(invalid_response(PROVIDER));
    }
    let mut seen = HashSet::new();
    let entries: Vec<_> = rows
        .iter()
        .filter_map(entry)
        .filter(|item| {
            matches!(
                (collection, item.kind),
                (Collection::Library, Kind::Movie | Kind::Series)
                    | (Collection::Seasons(_), Kind::Season)
                    | (Collection::Episodes(_), Kind::Episode)
            )
        })
        .filter(|item| seen.insert(item.id.clone()))
        .collect();
    check_cancelled(cancelled)?;
    Ok(Page {
        skipped: rows.len() - entries.len(),
        entries,
        next: (!rows.is_empty() && total.map_or(rows.len() == PAGE_SIZE, |n| end < n))
            .then_some(end),
    })
}

fn entry(row: &Value) -> Option<Entry> {
    let kind = match row["Type"].as_str()? {
        "Movie" => Kind::Movie,
        "Series" => Kind::Series,
        "Season" => Kind::Season,
        "Episode" => Kind::Episode,
        _ => return None,
    };
    let id = row["Id"]
        .as_str()
        .filter(|id| valid_item_id(id))?
        .to_owned();
    let name = row["Name"].as_str()?.trim();
    if name.is_empty() {
        return None;
    }
    let ticks = |value: &Value| value.as_u64().map(|n| n / 10_000);
    Some(Entry {
        id,
        kind,
        name: name.chars().take(512).collect(),
        year: row["ProductionYear"]
            .as_u64()
            .and_then(|n| u16::try_from(n).ok()),
        index: row["IndexNumber"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok()),
        series_id: row["SeriesId"]
            .as_str()
            .filter(|s| valid_item_id(s))
            .map(str::to_owned),
        series_image_tag: image_tag(&row["SeriesPrimaryImageTag"]),
        series_name: row["SeriesName"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.chars().take(512).collect()),
        season: row["ParentIndexNumber"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok()),
        overview: row["Overview"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(2048).collect()),
        image_tag: image_tag(&row["ImageTags"]["Primary"]),
        played: row["UserData"]["Played"].as_bool().unwrap_or(false),
        position_ms: ticks(&row["UserData"]["PlaybackPositionTicks"]).unwrap_or(0),
        duration_ms: ticks(&row["RunTimeTicks"]),
        playable: matches!(kind, Kind::Movie | Kind::Episode)
            && row["IsPlaceHolder"] != true
            && row["LocationType"] != "Virtual"
            && row["PlayAccess"] != "None",
    })
}

fn image_tag(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|s| s.len() <= 128 && !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map(str::to_owned)
}

pub(crate) struct PosterRequest {
    endpoint: url::Url,
    header: ureq::http::HeaderValue,
}

impl PosterRequest {
    pub(crate) fn read(&self) -> Option<Vec<u8>> {
        let mut response = super::agent()
            .get(self.endpoint.as_str())
            .config()
            .proxy(None)
            .max_redirects(0)
            .build()
            .header("Authorization", &self.header)
            .call()
            .ok()?;
        if response.status().as_u16() != 200 {
            return None;
        }
        response
            .body_mut()
            .with_config()
            .limit(2 * 1024 * 1024)
            .read_to_vec()
            .ok()
    }
}

pub(crate) struct DirectStream {
    endpoint: url::Url,
    header: ureq::http::HeaderValue,
    pub key: [u8; 32],
    pub info: Entry,
    pub poster: Option<PosterRequest>,
}

impl DirectStream {
    pub(crate) fn request(
        &self,
        agent: &ureq::Agent,
        method: &str,
        range: Option<&str>,
    ) -> Option<ureq::http::Response<ureq::Body>> {
        let request = match method {
            "HEAD" => agent.head(self.endpoint.as_str()),
            "GET" => agent.get(self.endpoint.as_str()),
            _ => return None,
        };
        let mut request = request
            .header("Authorization", &self.header)
            .header("Accept-Encoding", "identity");
        if let Some(range) = range {
            request = request.header("Range", range);
        }
        request.call().ok()
    }
}

pub(crate) fn direct_stream(
    credentials: &Credentials,
    profile: &str,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<DirectStream, ProviderError> {
    use sha2::{Digest, Sha256};
    let client = Client::scoped(credentials, profile, cancelled)?;
    if !valid_item_id(id) {
        return Err(invalid_response(PROVIDER));
    }
    let item = client.request_with_fields(&format!("Items/{id}"), &[], "Overview")?;
    if !matches!(item["Type"].as_str(), Some("Movie" | "Episode"))
        || !item["Id"]
            .as_str()
            .is_some_and(|got| super::catalog::same_item_id(got, id))
        || item["PlayAccess"] == "None"
        || item["IsPlaceHolder"] == true
    {
        return Err(invalid_response(PROVIDER));
    }
    let playback = client.request_with_fields(&format!("Items/{id}/PlaybackInfo"), &[], "")?;
    let media = playback["MediaSources"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| {
            s["SupportsDirectPlay"] == true
                && s["RequiresOpening"] != true
                && s["IsInfiniteStream"] != true
                && s["VideoType"].as_str().is_none_or(|v| v == "VideoFile")
        })
        .filter_map(|s| s["Id"].as_str().filter(|s| valid_item_id(s)))
        .min_by_key(|s| !super::catalog::same_item_id(s, id))
        .ok_or_else(|| {
            ProviderError::new(
                super::ErrorKind::Unavailable,
                crate::tr!("video.remote.no-direct"),
            )
        })?;
    let Credentials::Jellyfin {
        server: address,
        device,
        access_token,
    } = credentials
    else {
        return Err(invalid_response(PROVIDER));
    };
    let mut endpoint = super::at(&super::server(address)?, &format!("Videos/{id}/stream"));
    endpoint
        .query_pairs_mut()
        .append_pair("Static", "true")
        .append_pair("MediaSourceId", media);
    let mut header = ureq::http::HeaderValue::from_str(&super::auth(device, Some(access_token))?)
        .map_err(|_| invalid_response(PROVIDER))?;
    header.set_sensitive(true);
    let mut key = Sha256::new();
    for part in ["mediadeka:jellyfin-video:v1", profile, id, media] {
        key.update((part.len() as u64).to_le_bytes());
        key.update(part.as_bytes());
    }
    let info = entry(&item).ok_or_else(|| invalid_response(PROVIDER))?;
    let poster = match info.kind {
        Kind::Movie => info.image_tag.as_deref().map(|tag| (info.id.as_str(), tag)),
        Kind::Episode => info
            .series_id
            .as_deref()
            .zip(info.series_image_tag.as_deref()),
        _ => None,
    }
    .map(|(item, tag)| {
        let mut endpoint = super::at(
            &super::server(address)?,
            &format!("Items/{item}/Images/Primary"),
        );
        endpoint
            .query_pairs_mut()
            .append_pair("Tag", tag)
            .append_pair("MaxWidth", "320")
            .append_pair("Format", "Jpg");
        Ok::<_, ProviderError>(PosterRequest {
            endpoint,
            header: header.clone(),
        })
    })
    .transpose()?;
    Ok(DirectStream {
        endpoint,
        header,
        info,
        poster,
        key: key.finalize().into(),
    })
}

pub(crate) fn source_id(profile: &str) -> crate::video::SourceId {
    crate::video::SourceId::stable(&["jellyfin-account-v1", profile])
}

pub(crate) fn locator(profile: &str, item: &str) -> String {
    format!("jellyfin-item:{}:{item}", source_id(profile))
}

pub(crate) fn parse_locator<'a>(profile: &str, value: &'a str) -> Option<&'a str> {
    let (source, item) = value.strip_prefix("jellyfin-item:")?.split_once(':')?;
    (source == source_id(profile).as_str() && valid_item_id(item)).then_some(item)
}
