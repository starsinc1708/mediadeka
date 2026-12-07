use std::fmt;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::model::ProviderId;

use super::{CollectionId, EpisodeId, ResumeKey, SeasonId, SourceId, TitleId, VideoId};

const MAX_TEXT_BYTES: usize = 16_384;
const MAX_LOCATOR_BYTES: usize = 4_096;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VideoModelError {
    EmptyName,
    InvalidId,
    InvalidYear,
    InvalidExternalId,
    InvalidArtwork,
    InvalidLocator,
    InvalidDuration,
    InvalidDimensions,
    InvalidEpisode,
    InvalidCollection,
    InvalidResumeKey,
}

impl fmt::Display for VideoModelError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::EmptyName => "video library name is empty",
            Self::InvalidId => "video library ID is invalid",
            Self::InvalidYear => "video library year is invalid",
            Self::InvalidExternalId => "video library external ID is invalid",
            Self::InvalidArtwork => "video library artwork reference is invalid",
            Self::InvalidLocator => "video library locator is invalid",
            Self::InvalidDuration => "video library duration is invalid",
            Self::InvalidDimensions => "video library dimensions are invalid",
            Self::InvalidEpisode => "video library episode relation is invalid",
            Self::InvalidCollection => "video library collection is invalid",
            Self::InvalidResumeKey => "video library resume key is invalid",
        })
    }
}

impl std::error::Error for VideoModelError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TitleKind {
    Movie,
    Series,
}

impl TitleKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Series => "series",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "movie" => Some(Self::Movie),
            "series" => Some(Self::Series),
            _ => None,
        }
    }
}

impl TitleId {
    pub fn for_title(kind: TitleKind, parts: &[&str]) -> Self {
        let mut values = Vec::with_capacity(parts.len() + 1);
        values.push(kind.as_str());
        values.extend_from_slice(parts);
        Self::stable(&values)
    }
}

impl SeasonId {
    pub fn for_season(series: &TitleId, number: u16) -> Self {
        let number = number.to_string();
        Self::stable(&[series.as_str(), &number])
    }
}

impl EpisodeId {
    pub fn for_episode(series: &TitleId, season: u16, number: u16) -> Self {
        let season = season.to_string();
        let number = number.to_string();
        Self::stable(&[series.as_str(), &season, &number])
    }
}

impl VideoId {
    pub fn for_video(source: &SourceId, locator: &str) -> Self {
        Self::stable(&[source.as_str(), locator])
    }
}

impl CollectionId {
    pub fn for_collection(name: &str) -> Self {
        Self::stable(&["collection", name])
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceKind {
    LocalFolder,
    LocalFile,
    Jellyfin,
    TorrServer,
    DirectUrl,
}

impl SourceKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LocalFolder => "local-folder",
            Self::LocalFile => "local-file",
            Self::Jellyfin => "jellyfin",
            Self::TorrServer => "torrserver",
            Self::DirectUrl => "direct-url",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "local-folder" => Some(Self::LocalFolder),
            "local-file" => Some(Self::LocalFile),
            "jellyfin" => Some(Self::Jellyfin),
            "torrserver" => Some(Self::TorrServer),
            "direct-url" => Some(Self::DirectUrl),
            _ => None,
        }
    }

    pub const fn is_local(self) -> bool {
        matches!(self, Self::LocalFolder | Self::LocalFile)
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
pub struct ProfileScope {
    pub provider: ProviderId,
    pub profile_id: String,
}

impl ProfileScope {
    pub fn new(
        provider: ProviderId,
        profile_id: impl Into<String>,
    ) -> Result<Self, VideoModelError> {
        let profile_id = profile_id.into();
        if !valid_text(&profile_id) {
            return Err(VideoModelError::InvalidId);
        }
        Ok(Self {
            provider,
            profile_id,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub id: SourceId,
    pub kind: SourceKind,
    pub profile: Option<ProfileScope>,
    pub location: String,
    pub name: String,
    pub enabled: bool,
    pub indexed_at_ms: Option<u64>,
}

impl Source {
    pub fn local_folder(
        id: SourceId,
        path: impl AsRef<std::path::Path>,
        name: impl Into<String>,
    ) -> Result<Self, VideoModelError> {
        let path = path.as_ref();
        if !path.is_absolute() {
            return Err(VideoModelError::InvalidLocator);
        }
        Self::new(
            id,
            SourceKind::LocalFolder,
            None,
            path.to_string_lossy().into_owned(),
            name,
        )
    }

    pub fn local_file(
        id: SourceId,
        path: impl AsRef<std::path::Path>,
        name: impl Into<String>,
    ) -> Result<Self, VideoModelError> {
        let path = path.as_ref();
        if !path.is_absolute() {
            return Err(VideoModelError::InvalidLocator);
        }
        Self::new(
            id,
            SourceKind::LocalFile,
            None,
            path.to_string_lossy().into_owned(),
            name,
        )
    }

    pub fn jellyfin(
        id: SourceId,
        profile: ProfileScope,
        base_url: &str,
        name: impl Into<String>,
    ) -> Result<Self, VideoModelError> {
        Self::new(
            id,
            SourceKind::Jellyfin,
            Some(profile),
            normalized_base_url(base_url)?,
            name,
        )
    }

    pub fn torrserver(
        id: SourceId,
        endpoint: &str,
        name: impl Into<String>,
    ) -> Result<Self, VideoModelError> {
        Self::new(
            id,
            SourceKind::TorrServer,
            None,
            normalized_base_url(endpoint)?,
            name,
        )
    }

    pub fn direct_url(id: SourceId, url: &str) -> Result<Self, VideoModelError> {
        Self::new(id, SourceKind::DirectUrl, None, normalized_url(url)?, url)
    }

    fn new(
        id: SourceId,
        kind: SourceKind,
        profile: Option<ProfileScope>,
        location: String,
        name: impl Into<String>,
    ) -> Result<Self, VideoModelError> {
        let source = Self {
            id,
            kind,
            profile,
            location,
            name: name.into(),
            enabled: true,
            indexed_at_ms: None,
        };
        source.validate()?;
        Ok(source)
    }

    pub fn validate(&self) -> Result<(), VideoModelError> {
        if !valid_text(&self.name) {
            return Err(VideoModelError::EmptyName);
        }
        if !valid_text(&self.location) || self.location.len() > MAX_LOCATOR_BYTES {
            return Err(VideoModelError::InvalidLocator);
        }
        let profile_valid = match self.kind {
            SourceKind::Jellyfin => self
                .profile
                .as_ref()
                .is_some_and(|profile| profile.provider == ProviderId::Jellyfin),
            SourceKind::LocalFolder
            | SourceKind::LocalFile
            | SourceKind::TorrServer
            | SourceKind::DirectUrl => self.profile.is_none(),
        };
        if !profile_valid {
            return Err(VideoModelError::InvalidLocator);
        }
        if self.kind.is_local() {
            let path = std::path::Path::new(&self.location);
            if !path.is_absolute() {
                return Err(VideoModelError::InvalidLocator);
            }
        }
        Ok(())
    }

    pub fn dedup_key(&self) -> String {
        let location = if self.kind.is_local() {
            local_path_key(&self.location)
        } else {
            self.location.clone()
        };
        match &self.profile {
            Some(profile) => format!(
                "{}\u{1f}{}\u{1f}{}\u{1f}{}",
                self.kind.as_str(),
                profile.provider.as_str(),
                profile.profile_id,
                location
            ),
            None => format!("{}\u{1f}{location}", self.kind.as_str()),
        }
    }

    pub fn stable_id(&self) -> SourceId {
        SourceId::stable(&[&self.dedup_key()])
    }
}

fn local_path_key(value: &str) -> String {
    let mut path = std::path::PathBuf::new();
    for component in std::path::Path::new(value).components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                path.pop();
            }
            other => path.push(other.as_os_str()),
        }
    }
    let value = path.to_string_lossy().replace('\\', "/");
    #[cfg(windows)]
    {
        value.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        value
    }
}

fn normalized_base_url(value: &str) -> Result<String, VideoModelError> {
    let url = normalized_url(value)?;
    let parsed = Url::parse(&url).map_err(|_| VideoModelError::InvalidLocator)?;
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(VideoModelError::InvalidLocator);
    }
    Ok(url.trim_end_matches('/').to_owned())
}

fn normalized_url(value: &str) -> Result<String, VideoModelError> {
    let value = value.trim();
    if value.is_empty() || value.len() > MAX_LOCATOR_BYTES || value.chars().any(char::is_control) {
        return Err(VideoModelError::InvalidLocator);
    }
    let parsed = Url::parse(value).map_err(|_| VideoModelError::InvalidLocator)?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
    {
        return Err(VideoModelError::InvalidLocator);
    }
    Ok(parsed.to_string())
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExternalScheme {
    Tmdb,
    Tvdb,
    Imdb,
}

impl ExternalScheme {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tmdb => "tmdb",
            Self::Tvdb => "tvdb",
            Self::Imdb => "imdb",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "tmdb" => Some(Self::Tmdb),
            "tvdb" => Some(Self::Tvdb),
            "imdb" => Some(Self::Imdb),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ExternalId {
    pub scheme: ExternalScheme,
    pub value: String,
}

impl ExternalId {
    pub fn new(scheme: ExternalScheme, value: impl Into<String>) -> Result<Self, VideoModelError> {
        let id = Self {
            scheme,
            value: value.into(),
        };
        id.validate()?;
        Ok(id)
    }

    pub fn validate(&self) -> Result<(), VideoModelError> {
        let valid = match self.scheme {
            ExternalScheme::Tmdb | ExternalScheme::Tvdb => {
                (1..=12).contains(&self.value.len())
                    && self.value.bytes().all(|byte| byte.is_ascii_digit())
            }
            ExternalScheme::Imdb => {
                let digits = self.value.strip_prefix("tt").unwrap_or_default();
                (7..=10).contains(&digits.len()) && digits.bytes().all(|byte| byte.is_ascii_digit())
            }
        };
        if valid {
            Ok(())
        } else {
            Err(VideoModelError::InvalidExternalId)
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Artwork {
    pub uri: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

impl Artwork {
    pub fn new(uri: impl Into<String>) -> Result<Self, VideoModelError> {
        let artwork = Self {
            uri: uri.into(),
            width: None,
            height: None,
        };
        artwork.validate()?;
        Ok(artwork)
    }

    pub fn validate(&self) -> Result<(), VideoModelError> {
        if !valid_text(&self.uri) || self.uri.len() > MAX_LOCATOR_BYTES {
            return Err(VideoModelError::InvalidArtwork);
        }
        if self.width.is_some_and(|width| width == 0)
            || self.height.is_some_and(|height| height == 0)
        {
            return Err(VideoModelError::InvalidArtwork);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Movie {
    pub id: TitleId,
    pub name: String,
    pub original_name: Option<String>,
    pub year: Option<u16>,
    pub overview: Option<String>,
    pub poster: Option<Artwork>,
    pub backdrop: Option<Artwork>,
    pub external_ids: Vec<ExternalId>,
    pub added_at_ms: u64,
    pub updated_at_ms: u64,
}

impl Movie {
    pub fn new(id: TitleId, name: impl Into<String>) -> Result<Self, VideoModelError> {
        let movie = Self {
            id,
            name: name.into(),
            original_name: None,
            year: None,
            overview: None,
            poster: None,
            backdrop: None,
            external_ids: Vec::new(),
            added_at_ms: 0,
            updated_at_ms: 0,
        };
        movie.validate()?;
        Ok(movie)
    }

    pub fn validate(&self) -> Result<(), VideoModelError> {
        validate_title_text(
            &self.name,
            self.original_name.as_deref(),
            self.overview.as_deref(),
        )?;
        validate_year(self.year)?;
        validate_external_ids(&self.external_ids)?;
        validate_artwork(self.poster.as_ref())?;
        validate_artwork(self.backdrop.as_ref())?;
        if self.updated_at_ms < self.added_at_ms {
            return Err(VideoModelError::InvalidId);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Series {
    pub id: TitleId,
    pub name: String,
    pub original_name: Option<String>,
    pub year: Option<u16>,
    pub overview: Option<String>,
    pub poster: Option<Artwork>,
    pub backdrop: Option<Artwork>,
    pub external_ids: Vec<ExternalId>,
    pub added_at_ms: u64,
    pub updated_at_ms: u64,
    pub seasons: Vec<Season>,
}

impl Series {
    pub fn new(id: TitleId, name: impl Into<String>) -> Result<Self, VideoModelError> {
        let series = Self {
            id,
            name: name.into(),
            original_name: None,
            year: None,
            overview: None,
            poster: None,
            backdrop: None,
            external_ids: Vec::new(),
            added_at_ms: 0,
            updated_at_ms: 0,
            seasons: Vec::new(),
        };
        series.validate()?;
        Ok(series)
    }

    pub fn validate(&self) -> Result<(), VideoModelError> {
        validate_title_text(
            &self.name,
            self.original_name.as_deref(),
            self.overview.as_deref(),
        )?;
        validate_year(self.year)?;
        validate_external_ids(&self.external_ids)?;
        validate_artwork(self.poster.as_ref())?;
        validate_artwork(self.backdrop.as_ref())?;
        if self.updated_at_ms < self.added_at_ms {
            return Err(VideoModelError::InvalidId);
        }
        let mut numbers = Vec::with_capacity(self.seasons.len());
        for season in &self.seasons {
            season.validate()?;
            if season.series_id != self.id || numbers.contains(&season.number) {
                return Err(VideoModelError::InvalidEpisode);
            }
            numbers.push(season.number);
        }
        Ok(())
    }

    pub fn season(&self, id: &SeasonId) -> Option<&Season> {
        self.seasons.iter().find(|season| &season.id == id)
    }

    pub fn episode(&self, id: &EpisodeId) -> Option<&Episode> {
        self.seasons
            .iter()
            .flat_map(|season| &season.episodes)
            .find(|episode| &episode.id == id)
    }

    pub fn ordered_episodes(&self) -> Vec<&Episode> {
        let mut episodes = self
            .seasons
            .iter()
            .flat_map(|season| season.episodes.iter())
            .collect::<Vec<_>>();
        episodes.sort_by_key(|episode| (episode.season_number, episode.number));
        episodes
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Season {
    pub id: SeasonId,
    pub series_id: TitleId,
    pub number: u16,
    pub name: Option<String>,
    pub overview: Option<String>,
    pub poster: Option<Artwork>,
    pub episodes: Vec<Episode>,
}

impl Season {
    pub fn validate(&self) -> Result<(), VideoModelError> {
        if self.name.as_deref().is_some_and(|name| !valid_text(name)) {
            return Err(VideoModelError::EmptyName);
        }
        if self
            .overview
            .as_deref()
            .is_some_and(|text| text.len() > MAX_TEXT_BYTES)
        {
            return Err(VideoModelError::InvalidEpisode);
        }
        validate_artwork(self.poster.as_ref())?;
        let mut numbers = Vec::with_capacity(self.episodes.len());
        for episode in &self.episodes {
            episode.validate()?;
            if episode.series_id != self.series_id
                || episode.season_id != self.id
                || episode.season_number != self.number
                || numbers.contains(&episode.number)
            {
                return Err(VideoModelError::InvalidEpisode);
            }
            numbers.push(episode.number);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Episode {
    pub id: EpisodeId,
    pub series_id: TitleId,
    pub season_id: SeasonId,
    pub season_number: u16,
    pub number: u16,
    pub name: String,
    pub overview: Option<String>,
    pub runtime_ms: Option<u64>,
    pub air_date: Option<String>,
    pub still: Option<Artwork>,
}

impl Episode {
    pub fn validate(&self) -> Result<(), VideoModelError> {
        if !valid_text(&self.name) {
            return Err(VideoModelError::EmptyName);
        }
        if self
            .overview
            .as_deref()
            .is_some_and(|text| text.len() > MAX_TEXT_BYTES)
            || self
                .air_date
                .as_deref()
                .is_some_and(|date| date.len() > 32 || date.chars().any(char::is_control))
        {
            return Err(VideoModelError::InvalidEpisode);
        }
        if self.runtime_ms.is_some_and(|runtime| runtime == 0) {
            return Err(VideoModelError::InvalidDuration);
        }
        validate_artwork(self.still.as_ref())?;
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Title {
    Movie(Movie),
    Series(Series),
}

impl Title {
    pub fn id(&self) -> &TitleId {
        match self {
            Self::Movie(movie) => &movie.id,
            Self::Series(series) => &series.id,
        }
    }

    pub fn kind(&self) -> TitleKind {
        match self {
            Self::Movie(_) => TitleKind::Movie,
            Self::Series(_) => TitleKind::Series,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Movie(movie) => &movie.name,
            Self::Series(series) => &series.name,
        }
    }

    pub fn year(&self) -> Option<u16> {
        match self {
            Self::Movie(movie) => movie.year,
            Self::Series(series) => series.year,
        }
    }

    pub fn external_ids(&self) -> &[ExternalId] {
        match self {
            Self::Movie(movie) => &movie.external_ids,
            Self::Series(series) => &series.external_ids,
        }
    }

    pub fn series(&self) -> Option<&Series> {
        match self {
            Self::Movie(_) => None,
            Self::Series(series) => Some(series),
        }
    }

    pub fn validate(&self) -> Result<(), VideoModelError> {
        match self {
            Self::Movie(movie) => movie.validate(),
            Self::Series(series) => series.validate(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProbeState {
    Pending,
    Complete,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VideoAvailability {
    Available,
    Missing,
    Unreachable,
}

impl VideoAvailability {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Missing => "missing",
            Self::Unreachable => "unreachable",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "available" => Some(Self::Available),
            "missing" => Some(Self::Missing),
            "unreachable" => Some(Self::Unreachable),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Video {
    pub id: VideoId,
    pub source_id: SourceId,
    pub title_id: Option<TitleId>,
    pub season_id: Option<SeasonId>,
    pub episode_id: Option<EpisodeId>,
    pub locator: String,
    pub resume_key: ResumeKey,
    pub size_bytes: Option<u64>,
    pub modified_at_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub container: Option<String>,
    pub probe: ProbeState,
    pub availability: VideoAvailability,
}

impl Video {
    pub fn validate(&self) -> Result<(), VideoModelError> {
        if !valid_text(&self.locator) || self.locator.len() > MAX_LOCATOR_BYTES {
            return Err(VideoModelError::InvalidLocator);
        }
        if (self.season_id.is_some() || self.episode_id.is_some()) && self.title_id.is_none() {
            return Err(VideoModelError::InvalidEpisode);
        }
        if self.season_id.is_some() != self.episode_id.is_some() {
            return Err(VideoModelError::InvalidEpisode);
        }
        if self.duration_ms.is_some_and(|duration| duration == 0) {
            return Err(VideoModelError::InvalidDuration);
        }
        if self.width.is_some_and(|width| width == 0)
            || self.height.is_some_and(|height| height == 0)
        {
            return Err(VideoModelError::InvalidDimensions);
        }
        if self
            .video_codec
            .as_deref()
            .is_some_and(|codec| !valid_text(codec))
            || self
                .audio_codec
                .as_deref()
                .is_some_and(|codec| !valid_text(codec))
            || self
                .container
                .as_deref()
                .is_some_and(|container| !valid_text(container))
        {
            return Err(VideoModelError::InvalidLocator);
        }
        Ok(())
    }

    pub fn episode_key(&self) -> Option<(TitleId, EpisodeId)> {
        Some((self.title_id.clone()?, self.episode_id.clone()?))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CollectionKind {
    Manual,
    Smart,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CollectionItem {
    pub title_id: TitleId,
    pub order: u32,
    pub added_at_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    pub id: CollectionId,
    pub name: String,
    pub kind: CollectionKind,
    pub items: Vec<CollectionItem>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

impl Collection {
    pub fn new(id: CollectionId, name: impl Into<String>) -> Result<Self, VideoModelError> {
        let collection = Self {
            id,
            name: name.into(),
            kind: CollectionKind::Manual,
            items: Vec::new(),
            created_at_ms: 0,
            updated_at_ms: 0,
        };
        collection.validate()?;
        Ok(collection)
    }

    pub fn validate(&self) -> Result<(), VideoModelError> {
        if !valid_text(&self.name) {
            return Err(VideoModelError::EmptyName);
        }
        if self.updated_at_ms < self.created_at_ms {
            return Err(VideoModelError::InvalidCollection);
        }
        let mut titles = Vec::with_capacity(self.items.len());
        let mut orders = Vec::with_capacity(self.items.len());
        for item in &self.items {
            if titles.contains(&item.title_id) || orders.contains(&item.order) {
                return Err(VideoModelError::InvalidCollection);
            }
            titles.push(item.title_id.clone());
            orders.push(item.order);
        }
        Ok(())
    }

    pub fn insert(&mut self, title_id: TitleId, added_at_ms: u64) -> Result<(), VideoModelError> {
        if self.items.iter().any(|item| item.title_id == title_id) {
            return Ok(());
        }
        let order = self
            .items
            .iter()
            .map(|item| item.order)
            .max()
            .map_or(0, |order| order + 1);
        self.items.push(CollectionItem {
            title_id,
            order,
            added_at_ms,
        });
        self.updated_at_ms = self.updated_at_ms.max(added_at_ms);
        self.validate()
    }

    pub fn remove(&mut self, title_id: &TitleId) -> bool {
        let before = self.items.len();
        self.items.retain(|item| &item.title_id != title_id);
        self.items.len() != before
    }
}

fn valid_text(value: &str) -> bool {
    !value.trim().is_empty()
        && value.len() <= MAX_TEXT_BYTES
        && !value.chars().any(char::is_control)
}

fn validate_title_text(
    name: &str,
    original_name: Option<&str>,
    overview: Option<&str>,
) -> Result<(), VideoModelError> {
    if !valid_text(name) {
        return Err(VideoModelError::EmptyName);
    }
    if original_name.is_some_and(|name| !valid_text(name)) {
        return Err(VideoModelError::EmptyName);
    }
    if overview.is_some_and(|text| text.len() > MAX_TEXT_BYTES) {
        return Err(VideoModelError::InvalidEpisode);
    }
    Ok(())
}

fn validate_year(year: Option<u16>) -> Result<(), VideoModelError> {
    if year.is_some_and(|year| !(1870..=2200).contains(&year)) {
        return Err(VideoModelError::InvalidYear);
    }
    Ok(())
}

fn validate_external_ids(ids: &[ExternalId]) -> Result<(), VideoModelError> {
    for id in ids {
        id.validate()?;
    }
    for (index, id) in ids.iter().enumerate() {
        if ids[..index]
            .iter()
            .any(|other| other.scheme == id.scheme && other.value == id.value)
        {
            return Err(VideoModelError::InvalidExternalId);
        }
    }
    Ok(())
}

fn validate_artwork(artwork: Option<&Artwork>) -> Result<(), VideoModelError> {
    artwork.map_or(Ok(()), Artwork::validate)
}
