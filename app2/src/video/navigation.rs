use super::{CollectionId, TitleId, VideoId};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum VideoSection {
    #[default]
    Overview,
    Movies,
    Series,
    Continue,
    History,
    Folders,
}

impl VideoSection {
    pub const ALL: [Self; 6] = [
        Self::Overview,
        Self::Movies,
        Self::Series,
        Self::Continue,
        Self::History,
        Self::Folders,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Overview => "overview",
            Self::Movies => "movies",
            Self::Series => "series",
            Self::Continue => "continue",
            Self::History => "history",
            Self::Folders => "folders",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "overview" => Some(Self::Overview),
            "movies" => Some(Self::Movies),
            "series" => Some(Self::Series),
            "continue" => Some(Self::Continue),
            "history" => Some(Self::History),
            "folders" => Some(Self::Folders),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VideoRoute {
    Library(VideoSection),
    Movie(TitleId),
    Series(TitleId),
    Collection(CollectionId),
    Player(VideoId),
}

impl VideoRoute {
    pub fn parse(value: &str) -> Option<Self> {
        let rest = value.strip_prefix("video")?;
        if rest.is_empty() {
            return Some(Self::Library(VideoSection::Overview));
        }
        let rest = rest.strip_prefix('/')?;
        let (kind, id) = rest.split_once('/')?;
        match kind {
            "movie" => TitleId::parse(id).ok().map(Self::Movie),
            "series" => TitleId::parse(id).ok().map(Self::Series),
            "collection" => CollectionId::parse(id).ok().map(Self::Collection),
            "play" => VideoId::parse(id).ok().map(Self::Player),
            "library" => VideoSection::parse(id).map(Self::Library),
            _ => None,
        }
    }

    pub fn key(&self) -> String {
        match self {
            Self::Library(VideoSection::Overview) => "video".to_owned(),
            Self::Library(section) => format!("video/library/{}", section.as_str()),
            Self::Movie(id) => format!("video/movie/{id}"),
            Self::Series(id) => format!("video/series/{id}"),
            Self::Collection(id) => format!("video/collection/{id}"),
            Self::Player(id) => format!("video/play/{id}"),
        }
    }

    pub fn section(&self) -> Option<VideoSection> {
        match self {
            Self::Library(section) => Some(*section),
            _ => None,
        }
    }
}
