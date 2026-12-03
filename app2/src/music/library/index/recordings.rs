use std::collections::BTreeMap;

use crate::{
    music::{artist_names, matching::root, normalized, service::aligned_recording},
    playlist::PlaylistTrack,
};

use super::{EntryAction, Member};

struct Candidate<'a> {
    index: usize,
    track: &'a PlaylistTrack,
    duration: u32,
}

pub(super) fn merge_saved_recordings(members: &[Member], groups: &mut [usize]) {
    let mut candidates = BTreeMap::<_, Vec<_>>::new();
    let mut providers = vec![0_u32; members.len()];
    for (index, member) in members.iter().enumerate() {
        let entry = member.entry();
        let Some(provider) = entry.key.0.provider() else {
            continue;
        };
        providers[groups[index]] |= 1 << (provider as u32);
        let EntryAction::Track(_, track) = &entry.action else {
            continue;
        };
        let Some(duration) = track.duration.filter(|&duration| duration > 0) else {
            continue;
        };
        if !entry.liked || entry.title_sort.is_empty() || entry.album_sort.is_empty() {
            continue;
        }
        let artists = if track.artists.is_empty() {
            vec![normalized(&track.artist)]
        } else {
            artist_names(&track.artists)
        };
        if artists.first().is_none_or(String::is_empty) {
            continue;
        }
        candidates
            .entry((
                entry.title_sort.as_str(),
                entry.album_sort.as_str(),
                artists,
            ))
            .or_default()
            .push(Candidate {
                index,
                track,
                duration,
            });
    }
    for mut bucket in candidates.into_values() {
        bucket.sort_unstable_by_key(|candidate| (candidate.duration, candidate.index));
        for cluster in bucket.chunk_by(|a, b| aligned_recording(a.track, b.track)) {
            let first = &cluster[0];
            let last = &cluster[cluster.len() - 1];
            if cluster.len() > 1 && aligned_recording(first.track, last.track) {
                merge_cluster(cluster, groups, &mut providers);
            }
        }
    }
    for index in 0..groups.len() {
        groups[index] = root(groups, index);
    }
}

fn merge_cluster(cluster: &[Candidate<'_>], groups: &mut [usize], providers: &mut [u32]) {
    let mut roots: Vec<_> = cluster
        .iter()
        .map(|candidate| root(groups, candidate.index))
        .collect();
    roots.sort_unstable();
    roots.dedup();
    let mut combined = 0;
    for &group in &roots {
        if combined & providers[group] != 0 {
            return;
        }
        combined |= providers[group];
    }
    let first = roots[0];
    for group in roots {
        groups[group] = first;
    }
    providers[first] = combined;
}
