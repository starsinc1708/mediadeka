use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ContentVersion {
    Explicit,
    Clean,
    #[default]
    Unknown,
}

impl ContentVersion {
    pub(crate) fn from_declarations(explicit: Option<bool>, label: Option<&str>) -> Self {
        let flag = match explicit {
            Some(true) => Self::Explicit,
            Some(false) => Self::Clean,
            None => Self::Unknown,
        };
        let label = match label {
            Some(label) if label.eq_ignore_ascii_case("explicit") => Self::Explicit,
            Some(label) if label.eq_ignore_ascii_case("clean") => Self::Clean,
            _ => Self::Unknown,
        };
        match (flag, label) {
            (Self::Unknown, declared) | (declared, Self::Unknown) => declared,
            (left, right) if left == right => left,
            _ => Self::Unknown,
        }
    }

    pub(crate) fn is_unknown(&self) -> bool {
        *self == Self::Unknown
    }
}
