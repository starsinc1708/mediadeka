use super::super::client::{self, Request};
use super::*;
use crate::providers::{playlist_edit::write_denied, transfer::invalid_input};
use librespot_protocol::playlist4_external::Op;

pub(super) fn uncertain() -> ProviderError {
    ProviderError::new(ErrorKind::InvalidResponse, crate::tr!("transfer.awaiting"))
}

async fn post(session: &Session, path: &str, payload: &[u8]) -> Result<Vec<u8>, ProviderError> {
    timeout(
        PAGE_TIMEOUT,
        client::request(
            session,
            Request::Playlist {
                path,
                payload: Some(payload),
            },
        ),
    )
    .await
    .map_err(|_| uncertain())?
}

async fn commit(
    session: &Session,
    path: &str,
    revision: &[u8],
    ops: Vec<Op>,
) -> Result<Option<Vec<u8>>, ProviderError> {
    let payload = changes::edit(revision, ops)?;
    let bytes = post(session, &format!("{path}/changes"), &payload).await?;
    if !bytes.is_empty() {
        let result = SelectedListContent::parse_from_bytes(&bytes).map_err(|_| uncertain())?;
        if result.multiple_heads() {
            return Err(uncertain());
        }
        if let [revision] = result.resulting_revisions.as_slice()
            && !revision.is_empty()
        {
            return Ok(Some(revision.clone()));
        }
    }
    Ok(None)
}

fn confirm_revision(expected: Option<&[u8]>, observed: &[u8]) -> Result<(), ProviderError> {
    if observed.is_empty() || expected != Some(observed) {
        return Err(uncertain());
    }
    Ok(())
}

async fn permission(session: &Session, id: &str) -> Result<serde_json::Value, ProviderError> {
    let bytes = timeout(
        PAGE_TIMEOUT,
        client::request(session, Request::Permission { id, payload: None }),
    )
    .await
    .map_err(|_| timed_out())??;
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| invalid_response(PROVIDER))?;
    if !value.is_object() {
        return Err(invalid_response(PROVIDER));
    }
    Ok(value)
}

fn restriction(permission: &serde_json::Value) -> Option<bool> {
    match permission["permissionLevel"].as_str()? {
        "BLOCKED" => Some(true),
        "VIEWER" | "CONTRIBUTOR" => Some(false),
        _ => None,
    }
}

pub(super) async fn private(session: &Session, id: &str) -> Result<Option<bool>, ProviderError> {
    Ok(restriction(&permission(session, id).await?))
}

async fn set_access(session: &Session, id: &str, public: bool) -> Result<(), ProviderError> {
    let mut current = permission(session, id).await?;
    if restriction(&current) == Some(!public) {
        return Ok(());
    }
    if restriction(&current).is_none() {
        return Err(write_denied());
    }
    current["permissionLevel"] = if public { "VIEWER" } else { "BLOCKED" }.into();
    let body = serde_json::to_vec(&current).map_err(|_| invalid_response(PROVIDER))?;
    timeout(
        PAGE_TIMEOUT,
        client::request(
            session,
            Request::Permission {
                id,
                payload: Some(&body),
            },
        ),
    )
    .await
    .map_err(|_| uncertain())??;
    if private(session, id).await.map_err(|_| uncertain())? != Some(!public) {
        return Err(uncertain());
    }
    Ok(())
}

pub(super) async fn create(
    session: &Session,
    title: &str,
    description: Option<&str>,
    allocated: Option<&str>,
    checkpoint: impl Fn(&str) -> Result<(), ProviderError>,
) -> Result<String, ProviderError> {
    let before = root(session, None).await?;
    let id = if let Some(id) = allocated {
        validate_playlist(id).map_err(|_| uncertain())?;
        if let Some(entry) = before.find(id) {
            if entry.card.owned
                && !entry.published
                && entry.card.title == title
                && private(session, id).await? == Some(true)
            {
                return Ok(id.to_owned());
            }
            return Err(uncertain());
        }
        id.to_owned()
    } else {
        let body = changes::create("Mediadeka", None)?;
        checkpoint("")?;
        let bytes = post(session, "/playlist/v2/playlist", &body).await?;
        let id = changes::created_id(&bytes)?;
        validate_playlist(&id).map_err(|_| uncertain())?;
        if before.find(&id).is_some() {
            return Err(uncertain());
        }
        checkpoint(&id)?;
        id
    };
    let list = header(session, &id).await?;
    if list.owner_username() != session.username()
        || list.length != Some(0)
        || (allocated.is_some()
            && !list.attributes.name().is_empty()
            && list.attributes.name() != "Mediadeka"
            && list.attributes.name() != title)
    {
        return Err(uncertain());
    }
    set_access(session, &id, false).await?;
    if list.attributes.name() != title
        || description.is_some_and(|d| list.attributes.description() != d)
    {
        update(session, &id, Some(title), description).await?;
    }
    let uri = format!("spotify:playlist:{id}");
    commit(
        session,
        &root_path(session),
        &before.revision,
        vec![changes::add_private(&uri)],
    )
    .await?;
    let after = root(session, None).await.map_err(|_| uncertain())?;
    let entry = after.find(&id).ok_or_else(uncertain)?;
    if !entry.card.owned
        || entry.published
        || entry.card.title != title
        || private(session, &id).await? != Some(true)
    {
        return Err(uncertain());
    }
    Ok(id)
}

async fn header(session: &Session, id: &str) -> Result<SelectedListContent, ProviderError> {
    let playlist_id = SpotifyId::from_base62(id).map_err(|_| invalid_input(PROVIDER))?;
    let list = page(session, &playlist_id, 0).await?;
    if list.revision().is_empty()
        || list.length.is_none_or(|n| n < 0)
        || list.changes_require_resync()
        || list.multiple_heads()
    {
        return Err(invalid_response(PROVIDER));
    }
    Ok(list)
}

async fn owned(session: &Session, id: &str) -> Result<SelectedListContent, ProviderError> {
    let list = header(session, id).await?;
    if list.owner_username() != session.username()
        || list.capabilities.can_edit_metadata == Some(false)
    {
        return Err(write_denied());
    }
    Ok(list)
}

fn path(id: &str) -> String {
    format!("/playlist/v2/playlist/{id}")
}

pub(super) async fn update(
    session: &Session,
    id: &str,
    title: Option<&str>,
    description: Option<&str>,
) -> Result<(), ProviderError> {
    let list = owned(session, id).await?;
    let matches = |list: &SelectedListContent| {
        title.is_none_or(|t| t == list.attributes.name())
            && description.is_none_or(|d| d == list.attributes.description())
    };
    if !matches(&list) {
        commit(
            session,
            &path(id),
            list.revision(),
            vec![changes::attributes(title, description)],
        )
        .await?;
        if !matches(&header(session, id).await.map_err(|_| uncertain())?) {
            return Err(uncertain());
        }
    }
    Ok(())
}

pub(super) async fn change_root(
    session: &Session,
    id: &str,
    public: Option<bool>,
) -> Result<(), ProviderError> {
    let before = root(session, None).await?;
    let entry = before
        .find(id)
        .filter(|e| e.card.owned)
        .ok_or_else(write_denied)?;
    let op = match public {
        Some(value) => {
            set_access(session, id, value).await?;
            changes::visibility(entry.position, value)
        }
        None => changes::remove(entry.position),
    };
    if public != Some(entry.published) {
        commit(session, &root_path(session), &before.revision, vec![op])
            .await
            .map_err(|mut error| {
                if public.is_some() {
                    error.message =
                        crate::trf!("playlist.spotify.profile-incomplete", error = error.message);
                }
                error
            })?;
    }
    let after = root(session, None).await.map_err(|_| uncertain())?;
    match (public, after.find(id)) {
        (None, None) => Ok(()),
        (Some(value), Some(entry))
            if entry.published == value && private(session, id).await? == Some(!value) =>
        {
            Ok(())
        }
        _ => Err(uncertain()),
    }
}

pub(super) async fn upload(session: &Session, id: &str, jpeg: &[u8]) -> Result<(), ProviderError> {
    let list = owned(session, id).await?;
    let reply = timeout(PAGE_TIMEOUT, client::request(session, Request::Image(jpeg)))
        .await
        .map_err(|_| timed_out())??;
    let token = serde_json::from_slice::<serde_json::Value>(&reply)
        .ok()
        .and_then(|v| field(&v, "uploadToken"))
        .ok_or_else(|| invalid_response(PROVIDER))?;
    let response = post(
        session,
        &format!("{}/register-image", path(id)),
        &changes::register(&token)?,
    )
    .await?;
    let picture = changes::picture(&response)?;
    commit(
        session,
        &path(id),
        list.revision(),
        vec![changes::set_picture(picture.clone())],
    )
    .await?;
    let after = header(session, id).await.map_err(|_| uncertain())?;
    if after.attributes.picture() != picture {
        return Err(uncertain());
    }
    Ok(())
}

pub(super) struct Snapshot {
    pub(super) revision: String,
    pub(super) uris: Vec<String>,
    occurrences: Vec<(Vec<u8>, i64)>,
    pub(super) owned: bool,
    pub(super) editable: bool,
}

pub(super) async fn snapshot(session: &Session, id: &str) -> Result<Snapshot, ProviderError> {
    let playlist_id = SpotifyId::from_base62(id).map_err(|_| invalid_input(PROVIDER))?;
    let first = header(session, id).await?;
    let owned = first.owner_username() == session.username();
    let mut snapshot = Snapshot {
        revision: STANDARD.encode(first.revision()),
        uris: Vec::new(),
        occurrences: Vec::new(),
        owned,
        editable: first.capabilities.can_edit_items.unwrap_or(owned),
    };
    walk(session, &playlist_id, first, async |items, _, _, _| {
        snapshot.occurrences.extend(items.iter().map(|item| {
            (
                item.attributes.item_id().to_vec(),
                item.attributes.timestamp(),
            )
        }));
        snapshot
            .uris
            .extend(items.into_iter().map(|mut item| item.take_uri()));
        Ok(())
    })
    .await?;
    Ok(snapshot)
}

pub(super) async fn insert(
    session: &Session,
    id: &str,
    uris: &[String],
    revision: &str,
    position: usize,
) -> Result<String, ProviderError> {
    let list = header(session, id).await?;
    if list.owner_username() != session.username()
        || list.capabilities.can_edit_items == Some(false)
    {
        return Err(write_denied());
    }
    let length = list.length() as usize;
    if STANDARD.encode(list.revision()) != revision || position > length {
        return Err(conflict());
    }
    let op = if position == length {
        changes::append(uris)
    } else {
        changes::insert(uris, position as i32)
    };
    let playlist_id = SpotifyId::from_base62(id).map_err(|_| invalid_input(PROVIDER))?;
    let expected = commit(session, &path(id), list.revision(), vec![op]).await?;
    let after = page(session, &playlist_id, position)
        .await
        .map_err(|_| uncertain())?;
    confirm_revision(expected.as_deref(), after.revision())?;
    if after.revision() == list.revision()
        || after.changes_require_resync()
        || after.multiple_heads()
        || usize::try_from(after.length()) != Ok(length + uris.len())
        || usize::try_from(after.contents.pos()) != Ok(position)
        || after
            .contents
            .items
            .iter()
            .take(uris.len())
            .map(Item::uri)
            .ne(uris.iter().map(String::as_str))
    {
        return Err(uncertain());
    }
    Ok(STANDARD.encode(after.revision()))
}

#[derive(Clone, Copy)]
pub(super) enum Edit<'a> {
    Insert { uris: &'a [String], position: usize },
    Remove(&'a [usize]),
    Move { from: usize, to: usize },
}

fn plan(uris: &mut Vec<String>, edit: Edit<'_>) -> Result<Vec<Op>, ProviderError> {
    let invalid = || invalid_input(PROVIDER);
    let index = |i: usize| i32::try_from(i).map_err(|_| invalid());
    match edit {
        Edit::Insert {
            uris: added,
            position,
        } if !added.is_empty() && position <= uris.len() => {
            let op = if position == uris.len() {
                changes::append(added)
            } else {
                changes::insert(added, index(position)?)
            };
            uris.splice(position..position, added.iter().cloned());
            Ok(vec![op])
        }
        Edit::Remove(positions) if !positions.is_empty() => {
            let mut selected = positions.to_vec();
            selected.sort_unstable();
            if selected.windows(2).any(|p| p[0] == p[1])
                || selected.last().is_some_and(|&i| i >= uris.len())
            {
                return Err(invalid());
            }
            let mut ops = Vec::with_capacity(selected.len());
            for &i in selected.iter().rev() {
                ops.push(changes::remove(index(i)?));
            }
            let mut rows = selected.into_iter().peekable();
            let mut position = 0;
            uris.retain(|_| {
                let keep = rows.next_if_eq(&position).is_none();
                position += 1;
                keep
            });
            Ok(ops)
        }
        Edit::Move { from, to } if from != to && from < uris.len() && to < uris.len() => {
            let uri = uris.remove(from);
            uris.insert(to, uri);
            Ok(vec![changes::move_item(index(from)?, index(to)?)])
        }
        _ => Err(invalid()),
    }
}

pub(super) async fn apply(
    session: &Session,
    id: &str,
    mut before: Snapshot,
    revision: &str,
    edit: Edit<'_>,
) -> Result<String, ProviderError> {
    if !before.editable || (!before.owned && !matches!(edit, Edit::Insert { .. })) {
        return Err(write_denied());
    }
    if before.revision != revision {
        return Err(conflict());
    }
    let ops = plan(&mut before.uris, edit)?;
    match edit {
        Edit::Move { from, to } => {
            let item = before.occurrences.remove(from);
            before.occurrences.insert(to, item);
        }
        Edit::Remove(positions) => {
            let indices: HashSet<_> = positions.iter().copied().collect();
            let mut index = 0;
            before.occurrences.retain(|_| {
                let keep = !indices.contains(&index);
                index += 1;
                keep
            });
        }
        Edit::Insert { .. } => {}
    }
    let base = STANDARD
        .decode(revision)
        .map_err(|_| invalid_input(PROVIDER))?;
    commit(session, &path(id), &base, ops).await?;
    let after = snapshot(session, id).await.map_err(|_| uncertain())?;
    if after.revision == revision
        || after.uris != before.uris
        || !after.occurrences.starts_with(&before.occurrences)
    {
        return Err(uncertain());
    }
    Ok(after.revision)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn access_is_independent_of_publication_and_unknown_levels_are_not_private() {
        for (level, expected) in [
            ("BLOCKED", Some(true)),
            ("VIEWER", Some(false)),
            ("CONTRIBUTOR", Some(false)),
            ("UNKNOWN", None),
        ] {
            assert_eq!(
                restriction(&serde_json::json!({"permissionLevel":level})),
                expected
            );
        }
        assert_eq!(restriction(&serde_json::json!({"public":false})), None);
    }

    #[test]
    fn insert_never_advances_to_another_clients_revision() {
        assert!(confirm_revision(Some(&[1, 2]), &[1, 2]).is_ok());
        assert_eq!(confirm_revision(Some(&[1, 2]), &[1, 3]), Err(uncertain()));
        assert_eq!(confirm_revision(None, &[1, 3]), Err(uncertain()));
        assert_eq!(confirm_revision(Some(&[]), &[]), Err(uncertain()));
    }

    #[test]
    fn descending_removal_and_moves_preserve_other_occurrences() {
        let mut order = ["a", "b", "a", "c"].map(str::to_owned).to_vec();
        let original = order.clone();
        for positions in [&[0, 0][..], &[4], &[]] {
            assert!(plan(&mut order, Edit::Remove(positions)).is_err());
            assert_eq!(order, original);
        }
        assert!(plan(&mut order, Edit::Move { from: 0, to: 4 }).is_err());
        let ops = plan(&mut order, Edit::Remove(&[0, 3])).unwrap();
        assert_eq!(
            ops.iter().map(|op| op.rem.from_index()).collect::<Vec<_>>(),
            [3, 0]
        );
        assert_eq!(order, ["b", "a"]);
        plan(&mut order, Edit::Move { from: 1, to: 0 }).unwrap();
        assert_eq!(order, ["a", "b"]);
        plan(
            &mut order,
            Edit::Insert {
                uris: &original,
                position: 1,
            },
        )
        .unwrap();
        assert_eq!(order, ["a", "a", "b", "a", "c", "b"]);
    }
}
