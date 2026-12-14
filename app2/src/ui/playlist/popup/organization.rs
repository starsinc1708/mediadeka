use super::{Command, Edit, Item, QueueAction};

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Group {
    Playback,
    Queue,
    Navigate,
    Collection,
    Discovery,
    Information,
    Destructive,
}

impl Command {
    fn group(&self) -> Group {
        match self {
            Self::Queue(QueueAction::Play | QueueAction::Shuffle, _)
            | Self::PlayTrack
            | Self::ObjectRadio => Group::Playback,
            Self::TrackRadio
            | Self::LocalTrackWave
            | Self::LibraryRadioMenu
            | Self::LibraryRadio(_)
            | Self::SimilarTracks => Group::Discovery,
            Self::Queue(..) | Self::LibraryQueue { .. } | Self::ObjectQueue { .. } => Group::Queue,
            Self::Back | Self::Navigate(_) | Self::ToggleMusicPlatformSearch => Group::Navigate,
            Self::LibraryPlaylists
            | Self::AddToPlaylist { .. }
            | Self::SetLocalMembership { .. }
            | Self::LibraryLikeDestinations
            | Self::LikeChoice { .. }
            | Self::PinObject(_)
            | Self::ChangeVisibility(_)
            | Self::Unavailable
            | Self::AddFiles(_)
            | Self::FindOriginal(_)
            | Self::DownloadTrack
            | Self::MakeAvailableOffline
            | Self::AlbumAvailableOffline
            | Self::Import(_)
            | Self::Edit(Edit::Create | Edit::Rename(_)) => Group::Collection,
            Self::Details(_)
            | Self::OpenTrack(_)
            | Self::OpenSource(_)
            | Self::PlayableOnly
            | Self::Density(_)
            | Self::Album
            | Self::Date
            | Self::CopyLink(_)
            | Self::CopyMusicLink { .. }
            | Self::Refresh
            | Self::ExportLocalPlaylist(_) => Group::Information,
            Self::RemoveQueuedTrack
            | Self::RemoveLocalTrack(_)
            | Self::RemoveHistoryEntry(_)
            | Self::Edit(Edit::Delete(_)) => Group::Destructive,
            Self::Spotify(command) if command.destructive() => Group::Destructive,
            Self::Spotify(_) => Group::Collection,
        }
    }

    pub(super) fn destructive(&self) -> bool {
        self.group() == Group::Destructive
    }
}

pub(super) fn group_actions(mut items: Vec<Item>) -> Vec<Item> {
    items.sort_by_key(|item| item.command.group());
    let mut previous = None;
    for item in &mut items {
        let group = item.command.group();
        item.separator = previous.is_some_and(|previous| previous != group);
        previous = Some(group);
    }
    items
}
