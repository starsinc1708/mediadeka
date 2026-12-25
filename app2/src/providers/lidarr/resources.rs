use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    pub app_name: String,
    pub version: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Artist {
    #[serde(default)]
    pub id: i64,
    pub artist_name: String,
    pub foreign_artist_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Album {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub artist_id: i64,
    pub title: String,
    pub foreign_album_id: Option<String>,
    pub artist: Option<Artist>,
    pub release_date: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TrackFile {
    pub id: i64,
    pub album_id: i64,
    pub artist_id: i64,
    pub path: String,
    pub size: Option<i64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RootFolder {
    pub id: i64,
    pub path: String,
}
