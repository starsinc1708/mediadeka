use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Availability {
    Ready,
    Checking,
    Unavailable,
}

pub(super) enum SourceAvailability {
    File(Option<bool>),
    Other(bool),
}

pub(super) fn evaluate(id: &str, resolvable: bool, source: SourceAvailability) -> Availability {
    if id.starts_with("missing:native:") || !resolvable {
        return Availability::Unavailable;
    }
    match source {
        SourceAvailability::File(None) => Availability::Checking,
        SourceAvailability::File(Some(true)) | SourceAvailability::Other(true) => {
            Availability::Ready
        }
        SourceAvailability::File(Some(false)) | SourceAvailability::Other(false) => {
            Availability::Unavailable
        }
    }
}

pub(super) fn file_available(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_missing_tombstone_and_disconnected_account_are_not_playable() {
        assert_eq!(
            evaluate("local-id", true, SourceAvailability::File(None)),
            Availability::Checking
        );
        assert_eq!(
            evaluate("local-id", true, SourceAvailability::File(Some(false))),
            Availability::Unavailable
        );
        assert_eq!(
            evaluate("local-id", true, SourceAvailability::File(Some(true))),
            Availability::Ready
        );
        assert_eq!(
            evaluate(
                "missing:native:42",
                true,
                SourceAvailability::File(Some(true))
            ),
            Availability::Unavailable
        );
        assert_eq!(
            evaluate("remote-id", true, SourceAvailability::Other(false)),
            Availability::Unavailable
        );
        assert_eq!(
            evaluate("metadata-id", false, SourceAvailability::Other(true)),
            Availability::Unavailable
        );
    }

    #[test]
    fn physical_file_check_distinguishes_directory_missing_and_restored_file() {
        let dir =
            std::env::temp_dir().join(format!("mediadeka-recording-check-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("track.flac");
        assert!(!file_available(&dir));
        assert!(!file_available(&path));
        std::fs::write(&path, b"test").unwrap();
        assert!(file_available(&path));
        std::fs::remove_file(&path).unwrap();
        assert!(!file_available(&path));
        std::fs::write(&path, b"test").unwrap();
        assert!(file_available(&path));
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
}
