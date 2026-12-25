use std::{
    fs,
    path::{Component, Path, PathBuf},
};

#[derive(PartialEq)]
enum Volume<'a> {
    Unix,
    Drive(u8),
    Share(&'a str, &'a str),
}

struct RemotePath<'a> {
    volume: Volume<'a>,
    parts: Vec<&'a str>,
}

impl<'a> RemotePath<'a> {
    fn parse(value: &'a str) -> Option<Self> {
        if value.len() > 4096 || value.chars().any(char::is_control) {
            return None;
        }
        let bytes = value.as_bytes();
        let sep = |c: char| matches!(c, '/' | '\\');
        let (volume, parts) = if let Some(tail) = value
            .strip_prefix("\\\\")
            .or_else(|| value.strip_prefix("//"))
        {
            let mut pieces = tail.trim_end_matches(sep).split(sep);
            let host = pieces.next().filter(|v| valid_part(v, true))?;
            let share = pieces.next().filter(|v| valid_part(v, true))?;
            (Volume::Share(host, share), pieces.collect::<Vec<_>>())
        } else if bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'/' | b'\\')
        {
            let tail = value[3..].trim_end_matches(sep);
            (
                Volume::Drive(bytes[0].to_ascii_lowercase()),
                if tail.is_empty() {
                    vec![]
                } else {
                    tail.split(sep).collect()
                },
            )
        } else {
            let tail = value.strip_prefix('/')?.trim_end_matches('/');
            (
                Volume::Unix,
                if tail.is_empty() {
                    vec![]
                } else {
                    tail.split('/').collect()
                },
            )
        };
        (parts.len() <= 128
            && parts
                .iter()
                .all(|v| valid_part(v, volume != Volume::Unix || cfg!(windows))))
        .then_some(Self { volume, parts })
    }

    fn relative<'b>(&self, file: &'b Self) -> Option<&'b [&'a str]> {
        let volume_matches = match (&self.volume, &file.volume) {
            (Volume::Share(a, b), Volume::Share(c, d)) => {
                a.eq_ignore_ascii_case(c) && b.eq_ignore_ascii_case(d)
            }
            (a, b) => a == b,
        };
        let prefix = file.parts.get(..self.parts.len())?;
        let root_matches = self.parts.iter().zip(prefix).all(|(a, b)| {
            if self.volume == Volume::Unix {
                a == b
            } else {
                a.eq_ignore_ascii_case(b)
            }
        });
        (volume_matches && root_matches).then_some(&file.parts[self.parts.len()..])
    }
}

fn valid_part(part: &str, windows: bool) -> bool {
    if part.is_empty() || matches!(part, "." | "..") || part.contains('/') {
        return false;
    }
    if !windows {
        return true;
    }
    if part.ends_with([' ', '.']) || part.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) {
        return false;
    }
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !(matches!(
        stem.as_str(),
        "CON" | "NUL" | "AUX" | "PRN" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        }))
}

fn plain(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return false;
            }
        }
        !meta.file_type().is_symlink()
    })
}

pub(super) struct Mapping<'a> {
    remote: RemotePath<'a>,
    local: PathBuf,
    protected: PathBuf,
}

impl<'a> Mapping<'a> {
    pub(super) fn new(remote: &'a str, local: &Path, profile: &Path) -> Option<Self> {
        let remote = RemotePath::parse(remote)?;
        if !local.is_absolute()
            || local.components().any(|c| c == Component::ParentDir)
            || !plain(local)
        {
            return None;
        }
        let local = local.canonicalize().ok()?;
        let protected = profile.canonicalize().ok()?;
        (local.parent().is_some() && local.is_dir() && !local.starts_with(&protected)).then_some(
            Self {
                remote,
                local,
                protected,
            },
        )
    }

    pub(super) fn is_root(&self, reported: &str) -> bool {
        RemotePath::parse(reported)
            .is_some_and(|path| self.remote.relative(&path).is_some_and(<[_]>::is_empty))
    }

    pub(super) fn map(&self, remote: &str) -> Option<PathBuf> {
        let parsed = RemotePath::parse(remote)?;
        let tail = self.remote.relative(&parsed)?;
        if tail.is_empty() {
            return None;
        }
        let path = self.local.join(tail.iter().collect::<PathBuf>());
        self.permits(&path).then_some(path)
    }

    pub(super) fn permits(&self, path: &Path) -> bool {
        let Ok(resolved) = path.canonicalize() else {
            return false;
        };
        let Ok(tail) = resolved.strip_prefix(&self.local) else {
            return false;
        };
        if resolved.starts_with(&self.protected)
            || tail.as_os_str().is_empty()
            || !plain(&self.local)
        {
            return false;
        }
        let mut ancestors = path.ancestors();
        for _ in tail.components() {
            if !ancestors.next().is_some_and(plain) {
                return false;
            }
        }
        ancestors
            .next()
            .is_some_and(|root| plain(root) && root.canonicalize().is_ok_and(|v| v == self.local))
            && resolved.is_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        env,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn exact_remote_volume_and_component_boundary() {
        let unix = RemotePath::parse("/mnt/music/").unwrap();
        let correct = RemotePath::parse("/mnt/music/Artist/Song.wav").unwrap();
        assert_eq!(unix.relative(&correct).unwrap(), &["Artist", "Song.wav"]);
        for remote in [
            "/mnt/music-other/song.wav",
            "/mnt/Music/song.wav",
            "D:/mnt/music/song.wav",
        ] {
            assert!(unix.relative(&RemotePath::parse(remote).unwrap()).is_none());
        }
        let win = RemotePath::parse(r"D:\MUSIC").unwrap();
        assert!(
            win.relative(&RemotePath::parse("d:/music/a.wav").unwrap())
                .is_some()
        );
        let share = RemotePath::parse(r"\\host\share\music").unwrap();
        assert!(
            share
                .relative(&RemotePath::parse("//HOST/SHARE/Music/a.wav").unwrap())
                .is_some()
        );
        for malformed in [
            "/media/../music.wav",
            "/media/./file.wav",
            "/media//file.wav",
            "C:/media/a.wav:secret",
            "C:relative",
            "C:/media/NUL.wav",
            r"C:/media/..\a.wav",
            r"\\?\C:\device",
            r"\\.\pipe\name",
        ] {
            assert!(RemotePath::parse(malformed).is_none(), "{malformed}");
        }
    }

    #[test]
    fn only_a_regular_file_under_the_selected_local_directory() {
        let root = env::temp_dir().join(format!(
            "mediadeka-lidarr-path-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let library = root.join("music");
        let profile = library.join("private-profile");
        let outside = root.join("outside");
        fs::create_dir_all(&profile).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let map = Mapping::new("/server/audio", &library, &profile).unwrap();
        let owned = library.join("track.wav");
        fs::write(&owned, []).unwrap();
        fs::write(profile.join("track.wav"), []).unwrap();
        assert_eq!(
            map.map("/server/audio/track.wav"),
            Some(owned.canonicalize().unwrap())
        );
        assert!(map.is_root("/server/audio/"));
        assert!(!map.is_root("/server/audio/sub"));
        for value in [
            "/server/audio/../outside/track.wav",
            "/server/audio/private-profile/track.wav",
            "/server/audio/missing.wav",
            "/server/audio",
            "/server/other/track.wav",
        ] {
            assert!(map.map(value).is_none(), "{value}");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(&owned, library.join("inside-link.wav")).unwrap();
            symlink(&outside, library.join("outside-link")).unwrap();
            fs::write(outside.join("track.wav"), []).unwrap();
            assert!(map.map("/server/audio/inside-link.wav").is_none());
            assert!(map.map("/server/audio/outside-link/track.wav").is_none());
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
