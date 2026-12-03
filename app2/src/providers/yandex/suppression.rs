use std::{
    collections::{HashMap, HashSet},
    sync::atomic::AtomicBool,
};

use serde_json::Value;

use crate::providers::{
    Credentials, ErrorKind, Profile, ProviderError,
    transport::{agent, check_cancelled, fetch_once, field, invalid_response},
};

use super::{
    PROVIDER, api_endpoint, confirmed_account, get, numeric_id,
    playlists::{track, valid_track_id},
};

const BATCH_SIZE: usize = 100;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Kind {
    Track,
    Artist,
}

impl Kind {
    fn resource(self) -> &'static str {
        match self {
            Self::Track => "tracks",
            Self::Artist => "artists",
        }
    }

    fn form_key(self) -> &'static str {
        match self {
            Self::Track => "track-ids",
            Self::Artist => "artist-ids",
        }
    }

    fn confirms_removal(self, result: &Value) -> bool {
        match self {
            Self::Track => numeric_id(&result["revision"]).is_some(),
            Self::Artist => result.as_str() == Some("ok"),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Item {
    pub id: String,
    pub title: String,
    pub subtitle: String,
}

pub(crate) fn read(
    credentials: &Credentials,
    profile: &Profile,
    kind: Kind,
    cancelled: &AtomicBool,
) -> Result<Vec<Item>, ProviderError> {
    let agent = agent();
    let token = confirmed_account(&agent, credentials, profile, cancelled)?;
    let revision = match kind {
        Kind::Track => "?if_modified_since_revision=0",
        Kind::Artist => "",
    };
    let path = format!(
        "/users/{}/dislikes/{}{revision}",
        profile.id,
        kind.resource()
    );
    let response = get(&agent, &path, token, Some(cancelled))?;
    check_cancelled(cancelled)?;
    let result = &response["result"];
    match kind {
        Kind::Track => tracks(&agent, token, &result["library"]["tracks"], cancelled),
        Kind::Artist => artists(result),
    }
}

pub(crate) fn remove(
    credentials: &Credentials,
    profile: &Profile,
    kind: Kind,
    id: &str,
    cancelled: &AtomicBool,
) -> Result<(), ProviderError> {
    if !valid_track_id(id) || id.contains(':') {
        return Err(crate::providers::catalog::invalid_id(PROVIDER));
    }
    let agent = agent();
    let token = confirmed_account(&agent, credentials, profile, cancelled)?;
    let endpoint = api_endpoint(&format!(
        "/users/{}/dislikes/{}/remove",
        profile.id,
        kind.resource()
    ));
    let response: Value = fetch_once(PROVIDER, Some(cancelled), || {
        agent
            .post(&endpoint)
            .header("Authorization", format!("OAuth {token}"))
            .send_form([(kind.form_key(), id)])
    })?;
    check_cancelled(cancelled)?;
    if !kind.confirms_removal(&response["result"]) {
        return Err(invalid_response(PROVIDER));
    }
    Ok(())
}

fn rows(value: &Value) -> Result<impl Iterator<Item = (String, &Value)>, ProviderError> {
    let mut seen = HashSet::new();
    Ok(value
        .as_array()
        .ok_or_else(|| invalid_response(PROVIDER))?
        .iter()
        .filter_map(move |row| {
            let id = numeric_id(&row["id"]).filter(|id| valid_track_id(id))?;
            seen.insert(id.clone()).then_some((id, row))
        }))
}

fn tracks(
    agent: &ureq::Agent,
    token: &str,
    value: &Value,
    cancelled: &AtomicBool,
) -> Result<Vec<Item>, ProviderError> {
    let rows = rows(value)?.collect::<Vec<_>>();
    let mut items = Vec::with_capacity(rows.len());
    let mut enrich = true;
    for batch in rows.chunks(BATCH_SIZE) {
        check_cancelled(cancelled)?;
        let full = if enrich {
            match track_details(agent, token, batch, cancelled) {
                Ok(full) => full,
                Err(error) if error.kind == ErrorKind::Cancelled || error.needs_sign_in() => {
                    return Err(error);
                }
                Err(_) => {
                    enrich = false;
                    HashMap::new()
                }
            }
        } else {
            HashMap::new()
        };
        items.extend(batch.iter().map(|(id, row)| {
            let Some(details) = full.get(id).or_else(|| row.get("track")) else {
                return unavailable(Kind::Track, id.clone());
            };
            if field(details, "title").is_none() {
                return unavailable(Kind::Track, id.clone());
            }
            let details = track(details, 0);
            Item {
                id: id.clone(),
                title: details.title,
                subtitle: details.artist,
            }
        }));
    }
    Ok(items)
}

fn track_details(
    agent: &ureq::Agent,
    token: &str,
    rows: &[(String, &Value)],
    cancelled: &AtomicBool,
) -> Result<HashMap<String, Value>, ProviderError> {
    let ids = rows
        .iter()
        .map(|(id, row)| {
            numeric_id(&row["albumId"])
                .filter(|album| valid_track_id(album))
                .map_or_else(|| id.clone(), |album| format!("{id}:{album}"))
        })
        .collect::<Vec<_>>()
        .join(",");
    let response = get(
        agent,
        &format!("/tracks?track-ids={ids}"),
        token,
        Some(cancelled),
    )?;
    Ok(self::rows(&response["result"])?
        .map(|(id, row)| (id, row.clone()))
        .collect())
}

fn artists(value: &Value) -> Result<Vec<Item>, ProviderError> {
    Ok(rows(value)?
        .map(|(id, row)| match field(row, "name") {
            Some(title) => Item {
                id,
                title,
                subtitle: String::new(),
            },
            None => unavailable(Kind::Artist, id),
        })
        .collect())
}

fn unavailable(kind: Kind, id: String) -> Item {
    let title = match kind {
        Kind::Track => "Недоступный трек",
        Kind::Artist => "Недоступный исполнитель",
    };
    Item {
        title: title.into(),
        subtitle: format!("Яндекс Музыка · {id}"),
        id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_an_artist_removable_when_its_name_is_no_longer_available() {
        let artists = artists(&json!([
            {"id": 7, "name": "Artist"},
            {"id": "7", "name": "Duplicate"},
            {"id": "8"},
            {"id": "9:3", "name": "Invalid"}
        ]))
        .unwrap();
        assert_eq!(artists.len(), 2);
        assert_eq!(artists[0].title, "Artist");
        assert_eq!(artists[1], unavailable(Kind::Artist, "8".into()));
        assert!(super::artists(&json!({})).is_err());
    }

    #[test]
    fn removal_needs_the_expected_confirmation_for_each_resource() {
        assert!(Kind::Track.confirms_removal(&json!({"revision": 3})));
        assert!(!Kind::Track.confirms_removal(&json!({"revision": false})));
        assert!(!Kind::Track.confirms_removal(&json!("ok")));
        assert!(Kind::Artist.confirms_removal(&json!("ok")));
        assert!(!Kind::Artist.confirms_removal(&json!({"revision": 3})));
    }
}
