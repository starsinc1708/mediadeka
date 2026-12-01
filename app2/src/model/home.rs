use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct HomeItem {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artwork: Option<String>,
}

impl HomeItem {
    pub(crate) fn is_artist(&self) -> bool {
        self.id.starts_with("artist:")
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Home {
    pub title: String,
    pub items: Vec<HomeItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<HomeSection>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct HomeSection {
    pub title: String,
    pub start: usize,
    pub len: usize,
    pub quick: bool,
    #[serde(default)]
    pub personal: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tabs: Vec<HomeTab>,
    #[serde(default, skip_serializing_if = "HomeSectionStyle::is_default")]
    pub style: HomeSectionStyle,
    #[serde(default, skip_serializing_if = "HomeSectionPage::is_default")]
    pub page: HomeSectionPage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soundcloud_shelf: Option<SoundCloudShelf>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct HomeTab {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artwork: Option<String>,
    pub indices: Vec<usize>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum HomeSectionStyle {
    #[default]
    Cards,
    Releases,
    Collections,
    Artists,
}

impl HomeSectionStyle {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum HomeSectionPage {
    #[default]
    Home,
    Activity,
    Library,
}

impl HomeSectionPage {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SoundCloudShelf {
    Discover,
    Buzzing,
    Activity,
    Recent,
    History,
    Likes,
    Following,
}

impl SoundCloudShelf {
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Discover => "Рекомендации",
            Self::Buzzing => "Buzzing",
            Self::Activity => "Лента подписок",
            Self::Recent => "Недавно открытое",
            Self::History => "История прослушивания",
            Self::Likes => "Понравившиеся треки",
            Self::Following => "Подписки",
        }
    }

    pub(crate) fn page(self) -> HomeSectionPage {
        match self {
            Self::Discover | Self::Buzzing => HomeSectionPage::Home,
            Self::Activity => HomeSectionPage::Activity,
            Self::Recent | Self::History | Self::Likes | Self::Following => {
                HomeSectionPage::Library
            }
        }
    }

    pub(crate) fn from_section(section: &HomeSection) -> Option<Self> {
        section.soundcloud_shelf.or_else(|| match section.page {
            HomeSectionPage::Activity => Some(Self::Activity),
            HomeSectionPage::Home => Some(if section.title == Self::Buzzing.title() {
                Self::Buzzing
            } else {
                Self::Discover
            }),
            HomeSectionPage::Library => [Self::Recent, Self::History, Self::Likes, Self::Following]
                .into_iter()
                .find(|shelf| shelf.title() == section.title),
        })
    }
}
