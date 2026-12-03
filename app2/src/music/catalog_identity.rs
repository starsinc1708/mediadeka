use std::{borrow::Cow, fmt};

use serde::{Deserialize, Deserializer, Serialize, de};

use super::{ObjectKind, ObjectRef, links};
use crate::providers::{ProviderId, catalog};

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct CatalogId(#[serde(deserialize_with = "deserialize_id")] String);

impl CatalogId {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        valid_id(value).then(|| Self(value.to_owned()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CatalogId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

fn valid_id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn deserialize_id<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let value = String::deserialize(deserializer)?;
    if !valid_id(&value) {
        return Err(de::Error::custom("invalid Mediadeka catalog ID"));
    }
    Ok(value)
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub(crate) struct CatalogBinding {
    pub object: ObjectRef,
    pub profile: Option<String>,
    pub address: Option<String>,
}

impl CatalogBinding {
    pub(crate) fn new(
        object: ObjectRef,
        profile: Option<String>,
        address: Option<String>,
    ) -> Option<Self> {
        if !matches!(object.kind, ObjectKind::Artist | ObjectKind::Album)
            || !object.is_valid()
            || profile.as_deref().is_some_and(|profile| {
                profile.is_empty() || profile.len() > 2_048 || profile.chars().any(char::is_control)
            })
        {
            return None;
        }
        if object.provider == ProviderId::Jellyfin {
            if !catalog::valid_jellyfin_item_id(&object.id) {
                return None;
            }
            let (server, user) = catalog::jellyfin_catalog_profile(profile.as_deref()?)?;
            let address = links::jellyfin::DetailsLink::canonical_address(
                server.join("web/").ok()?,
                &jellyfin_item_key(&object.id),
            );
            return Some(Self {
                object,
                profile: Some(format!("{server}#{user}")),
                address: Some(address),
            });
        }
        if object.provider == ProviderId::OpenSubsonic {
            return Some(Self {
                object,
                profile: Some(profile.filter(|value| !value.is_empty())?),
                address: None,
            });
        }
        let address = address
            .as_deref()
            .and_then(|address| public_address(&object, address))
            .or_else(|| object.url());
        Some(Self {
            object,
            profile,
            address,
        })
    }

    pub(crate) fn checked(&self) -> Option<Self> {
        Self::new(
            self.object.clone(),
            self.profile.clone(),
            self.address.clone(),
        )
    }

    pub(crate) fn native_key(&self) -> Cow<'_, str> {
        if self.object.provider == ProviderId::Jellyfin {
            Cow::Owned(jellyfin_item_key(&self.object.id))
        } else {
            Cow::Borrowed(&self.object.id)
        }
    }

    pub(crate) fn identity_scope(&self) -> &str {
        if self.object.provider.is_profile_scoped() {
            self.access_scope()
        } else {
            ""
        }
    }

    pub(crate) fn access_scope(&self) -> &str {
        self.profile.as_deref().unwrap_or_default()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CatalogEntity {
    pub id: CatalogId,
    pub kind: ObjectKind,
    pub bindings: Vec<CatalogBinding>,
    pub preferred: Option<CatalogBinding>,
}

pub(crate) fn jellyfin_lookup_address(value: &str, profile: &str) -> Option<(String, String)> {
    let (server, user) = catalog::jellyfin_catalog_profile(profile)?;
    let address = links::jellyfin::DetailsLink::parse(value)?.scoped_address(&server)?;
    Some((address, format!("{server}#{user}")))
}

pub(super) fn jellyfin_item_key(id: &str) -> String {
    id.replace('-', "").to_ascii_lowercase()
}

fn public_address(object: &ObjectRef, address: &str) -> Option<String> {
    let link = links::public_link(address)?;
    if link.platform != object.provider.as_str() {
        return None;
    }
    if link.kind == object.kind && link.id == object.id {
        return Some(link.url);
    }
    let native_soundcloud = object.provider == ProviderId::SoundCloud
        && object.id.bytes().all(|byte| byte.is_ascii_digit())
        && (object.kind == link.kind
            || (object.kind == ObjectKind::Album && link.kind == ObjectKind::Playlist));
    let youtube_album_alias = object.provider == ProviderId::YouTubeMusic
        && object.kind == ObjectKind::Album
        && link.kind == ObjectKind::Album
        && object.id.starts_with("MPRE")
        && link.id.starts_with("OLAK5uy_");
    (native_soundcloud || youtube_album_alias).then_some(link.url)
}
