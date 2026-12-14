use std::{path::Path, sync::Arc, sync::atomic::AtomicBool};

use lofty::{
    config::ParseOptions,
    file::TaggedFileExt,
    ogg::tag::VorbisComments,
    probe::Probe,
    tag::{ItemKey, TagType},
};

use crate::{
    model::ContentVersion,
    music::identity::{VersionMarker, edition_suffix_markers},
    providers::ProviderError,
};

use super::*;

pub(crate) fn content_page(
    store: &Store,
    reference: &ObjectRef,
    profile: Option<&str>,
    refresh: Option<&AtomicBool>,
) -> Result<Option<Arc<MusicPage>>, ProviderError> {
    let query = PageQuery::resolve(store, reference, profile, &region())?;
    let cached = query.cached()?;
    if let Some(page) = cached.as_ref()
        && (refresh.is_none()
            || (page.fresh(ObjectKind::Track) && page.data.content_version.is_some()))
    {
        return Ok(exact_page(reference, Arc::clone(&page.data)));
    }
    if matches!(
        reference.provider,
        ProviderId::YandexMusic | ProviderId::Spotify
    ) && let Some(stop) = refresh
    {
        return query
            .refresh_content_version(stop)
            .map(|page| exact_page(reference, page));
    }
    Ok(cached.and_then(|page| exact_page(reference, page.data)))
}

fn exact_page(reference: &ObjectRef, page: Arc<MusicPage>) -> Option<Arc<MusicPage>> {
    let exact = page.reference == *reference
        || (reference.provider == ProviderId::YandexMusic
            && !reference.id.contains(':')
            && crate::model::reference::yandex_track_id(&page.reference.id) == reference.id
            && page.reference.provider == reference.provider
            && page.reference.kind == reference.kind);
    exact.then_some(page)
}

pub(crate) fn confirmed_version_streams(
    store: &Store,
    playlist: &PlaylistKey,
    track: &PlaylistTrack,
) -> Vec<AlternateStream> {
    let Some(source) = LikeIdentity::from_track(playlist, track)
        .filter(|identity| identity.provider != Some(ProviderId::OpenSubsonic))
    else {
        return Vec::new();
    };
    store
        .reviewed_track_pairs_for(&source)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(left, right)| {
            let target = if same_recording_identity(&source, &left) {
                right
            } else if same_recording_identity(&source, &right) {
                left
            } else {
                return None;
            };
            if same_recording_identity(&source, &target) {
                return None;
            }
            let reference = target.reference()?;
            if !STREAM_PROVIDERS.contains(&reference.provider) {
                return None;
            }
            let profile = target.profile.or_else(|| {
                if reference.provider.is_profile_scoped() {
                    return None;
                }
                Some(
                    store
                        .preferred_account(reference.provider)
                        .ok()??
                        .profile
                        .id,
                )
            })?;
            Some(AlternateStream {
                provider: reference.provider,
                profile,
                id: reference.id,
                evidence: "Подтверждённое соответствие записи",
            })
        })
        .collect()
}

pub(crate) fn compatible_version_row(
    source: &PlaylistTrack,
    source_version: ContentVersion,
    page: &MusicPage,
) -> bool {
    let Some(target) = page.tracks.first() else {
        return false;
    };
    let mut source = source.clone();
    let mut target = target.clone();
    source.title = without_content_rating(&source.title).into();
    let qualified = crate::model::qualified_track_title(&target.title, page.version.as_deref());
    target.title = without_content_rating(&qualified).into();
    if !matching_album_track(&source, &target) {
        return false;
    }
    let distinct_edition = source
        .album_ref
        .as_ref()
        .zip(target.album_ref.as_ref())
        .is_some_and(|(left, right)| left.provider == right.provider && left != right);
    let versions_differ = matches!(
        (source_version, page.content_version()),
        (ContentVersion::Clean, ContentVersion::Explicit)
            | (ContentVersion::Explicit, ContentVersion::Clean)
    );
    source
        .album
        .as_deref()
        .zip(target.album.as_deref())
        .is_some_and(|(source, target)| {
            let name = normalized(source);
            let base = normalized(without_content_rating(source));
            (!distinct_edition && !name.is_empty() && name == normalized(target))
                || (versions_differ
                    && !base.is_empty()
                    && base == normalized(without_content_rating(target)))
        })
}

fn without_content_rating(title: &str) -> &str {
    let title = title.trim_end();
    for (open, close) in [('(', ')'), ('[', ']')] {
        if let Some((base, label)) = title
            .strip_suffix(close)
            .and_then(|title| title.rsplit_once(open))
            && edition_suffix_markers(label).is_some_and(|markers| {
                markers.len() == 1
                    && (markers.contains(&VersionMarker::Clean)
                        || markers.contains(&VersionMarker::Explicit))
            })
        {
            return base.trim_end();
        }
    }
    title
}

pub(crate) fn tagged_content_version(audio: &Path) -> ContentVersion {
    let file = Probe::open(audio)
        .ok()
        .and_then(|probe| probe.guess_file_type().ok())
        .and_then(|probe| {
            probe
                .options(
                    ParseOptions::new()
                        .read_properties(false)
                        .read_cover_art(false),
                )
                .read()
                .ok()
        });
    let Some(file) = file else {
        return ContentVersion::Unknown;
    };
    let mut explicit = false;
    let mut clean = false;
    let mut observe = |value: &str| match value.trim() {
        "1" | "4" => explicit = true,
        "2" => clean = true,
        label => match ContentVersion::from_declarations(None, Some(label)) {
            ContentVersion::Explicit => explicit = true,
            ContentVersion::Clean => clean = true,
            ContentVersion::Unknown => (),
        },
    };
    for tag in file.tags() {
        if tag.tag_type() == TagType::VorbisComments {
            for value in VorbisComments::from(tag.clone()).get_all("ITUNESADVISORY") {
                observe(value);
            }
        } else {
            for value in tag
                .get_items(ItemKey::ParentalAdvisory)
                .filter_map(|item| item.value().text())
            {
                observe(value);
            }
        }
    }
    match (explicit, clean) {
        (true, false) => ContentVersion::Explicit,
        (false, true) => ContentVersion::Clean,
        _ => ContentVersion::Unknown,
    }
}
