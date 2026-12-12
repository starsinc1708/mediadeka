use librespot_core::SpotifyId;
use librespot_protocol::playlist4_external::{
    Add, ChangeInfo, CreateListReply, Delta, Item, ItemAttributes, ItemAttributesPartialState,
    ListAttributes, ListAttributesPartialState, ListChanges, Mov, Op, RegisterPlaylistImageRequest,
    RegisterPlaylistImageResponse, Rem, SourceInfo, UpdateItemAttributes, UpdateListAttributes,
    op::Kind, source_info::Client,
};
use protobuf::{EnumOrUnknown, Message, MessageField};

use crate::providers::{ProviderError, transfer::invalid_input, transport::invalid_response};

use super::PROVIDER;

pub(in crate::providers::spotify) fn create(
    title: &str,
    description: Option<&str>,
) -> Result<Vec<u8>, ProviderError> {
    encode_changes(None, [attributes(Some(title), description)])
}

pub(in crate::providers::spotify) fn created_id(bytes: &[u8]) -> Result<String, ProviderError> {
    let reply = CreateListReply::parse_from_bytes(bytes).map_err(|_| invalid_response(PROVIDER))?;
    reply
        .uri()
        .strip_prefix("spotify:playlist:")
        .filter(|id| super::validate_playlist(id).is_ok())
        .and_then(|id| SpotifyId::from_base62(id).ok())
        .map(|id| id.to_base62())
        .ok_or_else(|| invalid_response(PROVIDER))
}

pub(in crate::providers::spotify) fn edit(
    revision: &[u8],
    ops: impl IntoIterator<Item = Op>,
) -> Result<Vec<u8>, ProviderError> {
    if revision.is_empty() {
        return Err(invalid_response(PROVIDER));
    }
    encode_changes(Some(revision.to_vec()), ops)
}

fn encode_changes(
    revision: Option<Vec<u8>>,
    ops: impl IntoIterator<Item = Op>,
) -> Result<Vec<u8>, ProviderError> {
    let mut source = SourceInfo::new();
    source.set_client(Client::CLIENT);
    let delta = Delta {
        ops: ops.into_iter().collect(),
        info: MessageField::some(ChangeInfo {
            source: MessageField::some(source),
            ..Default::default()
        }),
        ..Default::default()
    };
    encode(ListChanges {
        base_revision: revision,
        deltas: vec![delta],
        want_resulting_revisions: Some(true),
        ..Default::default()
    })
}

pub(in crate::providers::spotify) fn attributes(
    title: Option<&str>,
    description: Option<&str>,
) -> Op {
    update_list(ListAttributes {
        name: title.map(str::to_owned),
        description: description.map(str::to_owned),
        ..Default::default()
    })
}

pub(in crate::providers::spotify) fn set_picture(id: Vec<u8>) -> Op {
    update_list(ListAttributes {
        picture: Some(id),
        ..Default::default()
    })
}

fn update_list(values: ListAttributes) -> Op {
    let state = ListAttributesPartialState {
        values: MessageField::some(values),
        ..Default::default()
    };
    Op {
        kind: Some(EnumOrUnknown::new(Kind::UPDATE_LIST_ATTRIBUTES)),
        update_list_attributes: MessageField::some(UpdateListAttributes {
            new_attributes: MessageField::some(state),
            ..Default::default()
        }),
        ..Default::default()
    }
}

pub(in crate::providers::spotify) fn append(uris: &[String]) -> Op {
    add_items(uris.iter().map(|uri| item(uri)).collect(), None)
}

pub(in crate::providers::spotify) fn insert(uris: &[String], position: i32) -> Op {
    add_items(uris.iter().map(|uri| item(uri)).collect(), Some(position))
}

pub(in crate::providers::spotify) fn add_private(uri: &str) -> Op {
    let mut entry = item(uri);
    entry.attributes = MessageField::some(rootlist_attributes(false));
    add_items(vec![entry], None)
}

fn add_items(items: Vec<Item>, position: Option<i32>) -> Op {
    Op {
        kind: Some(EnumOrUnknown::new(Kind::ADD)),
        add: MessageField::some(Add {
            from_index: position,
            items,
            add_last: position.is_none().then_some(true),
            ..Default::default()
        }),
        ..Default::default()
    }
}

pub(in crate::providers::spotify) fn visibility(index: i32, public: bool) -> Op {
    let state = ItemAttributesPartialState {
        values: MessageField::some(rootlist_attributes(public)),
        ..Default::default()
    };
    Op {
        kind: Some(EnumOrUnknown::new(Kind::UPDATE_ITEM_ATTRIBUTES)),
        update_item_attributes: MessageField::some(UpdateItemAttributes {
            index: Some(index),
            new_attributes: MessageField::some(state),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn rootlist_attributes(public: bool) -> ItemAttributes {
    ItemAttributes {
        public: Some(public),
        ..Default::default()
    }
}

pub(in crate::providers::spotify) fn remove(index: i32) -> Op {
    Op {
        kind: Some(EnumOrUnknown::new(Kind::REM)),
        rem: MessageField::some(Rem {
            from_index: Some(index),
            length: Some(1),

            ..Default::default()
        }),
        ..Default::default()
    }
}

pub(in crate::providers::spotify) fn move_item(from: i32, to: i32) -> Op {
    let before_removal = to.saturating_add(i32::from(from < to));
    Op {
        kind: Some(EnumOrUnknown::new(Kind::MOV)),
        mov: MessageField::some(Mov {
            from_index: Some(from),
            length: Some(1),
            to_index: Some(before_removal),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn item(uri: &str) -> Item {
    Item {
        uri: Some(uri.to_owned()),
        ..Default::default()
    }
}

pub(in crate::providers::spotify) fn register(token: &str) -> Result<Vec<u8>, ProviderError> {
    if token.is_empty() {
        return Err(invalid_input(PROVIDER));
    }
    encode(RegisterPlaylistImageRequest {
        upload_token: Some(token.to_owned()),
        ..Default::default()
    })
}

pub(in crate::providers::spotify) fn picture(bytes: &[u8]) -> Result<Vec<u8>, ProviderError> {
    RegisterPlaylistImageResponse::parse_from_bytes(bytes)
        .map_err(|_| invalid_response(PROVIDER))?
        .picture
        .filter(|id| !id.is_empty())
        .ok_or_else(|| invalid_response(PROVIDER))
}

fn encode(message: impl Message) -> Result<Vec<u8>, ProviderError> {
    message
        .write_to_bytes()
        .map_err(|_| invalid_input(PROVIDER))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0000000000000000000001";

    #[test]
    fn create_encodes_metadata_without_revision() {
        let body = ListChanges::parse_from_bytes(&create("Новый", Some("")).unwrap()).unwrap();
        assert_eq!(body.base_revision, None);
        assert_eq!(body.want_resulting_revisions, Some(true));
        let [delta] = body.deltas.as_slice() else {
            panic!("expected one creation delta");
        };
        assert_eq!(delta.info.source.client(), Client::CLIENT);
        let [op] = delta.ops.as_slice() else {
            panic!("expected one creation operation");
        };
        assert_eq!(op.kind(), Kind::UPDATE_LIST_ATTRIBUTES);
        let values = &op.update_list_attributes.new_attributes.values;
        assert_eq!(values.name(), "Новый");
        assert_eq!(values.description.as_deref(), Some(""));
    }

    #[test]
    fn created_id_requires_a_canonical_playlist_uri() {
        let response = |uri: String| {
            CreateListReply {
                uri: Some(uri),
                revision: Some(vec![1, 2]),
                ..Default::default()
            }
            .write_to_bytes()
            .unwrap()
        };
        assert_eq!(
            created_id(&response(format!("spotify:playlist:{ID}"))).unwrap(),
            ID
        );
        assert!(created_id(&response(format!("spotify:track:{ID}"))).is_err());
        assert!(created_id(&response(format!("spotify:playlist:{ID}:extra"))).is_err());
        assert!(created_id(&[]).is_err());
    }

    #[test]
    fn edit_retains_revision_and_order_of_position_operations() {
        let tracks = ["spotify:track:a".to_owned(), "spotify:track:a".to_owned()];
        assert!(edit(&[], [append(&tracks)]).is_err());
        let ops = [
            append(&tracks),
            insert(&tracks, 0),
            remove(2),
            move_item(0, 3),
            move_item(4, 1),
        ];
        let body = ListChanges::parse_from_bytes(&edit(&[1, 2], ops).unwrap()).unwrap();
        assert_eq!(body.base_revision(), [1, 2]);
        let [add, insert, rem, forward, backward] = body.deltas[0].ops.as_slice() else {
            panic!("expected five edits");
        };
        assert_eq!(add.add.add_last, Some(true));
        assert!(
            add.add
                .items
                .iter()
                .map(Item::uri)
                .eq(tracks.iter().map(String::as_str))
        );
        assert_eq!(insert.add.from_index, Some(0));
        assert_eq!(insert.add.add_last, None);
        assert_eq!(insert.add.items, add.add.items);
        assert_eq!(rem.rem.from_index, Some(2));
        assert_eq!(rem.rem.length, Some(1));
        assert!(!rem.rem.items_as_key());
        assert!(rem.rem.items.is_empty());
        assert_eq!(forward.mov.from_index, Some(0));
        assert_eq!(forward.mov.length, Some(1));
        assert_eq!(forward.mov.to_index, Some(4));
        assert_eq!(backward.mov.to_index, Some(1));
    }

    #[test]
    fn rootlist_uses_explicit_public_values() {
        let uri = format!("spotify:playlist:{ID}");
        let ops = [add_private(&uri), visibility(0, true), visibility(0, false)];
        let body = ListChanges::parse_from_bytes(&edit(&[1], ops).unwrap()).unwrap();
        let [add, publish, unpublish] = body.deltas[0].ops.as_slice() else {
            panic!("expected three rootlist edits");
        };
        let entry = &add.add.items[0];
        assert_eq!(entry.uri(), uri);
        assert_eq!(entry.attributes.public, Some(false));
        for (op, public) in [(publish, true), (unpublish, false)] {
            assert_eq!(op.kind(), Kind::UPDATE_ITEM_ATTRIBUTES);
            let update = &op.update_item_attributes;
            assert_eq!(update.index, Some(0));
            assert_eq!(update.new_attributes.values.public, Some(public));
        }
    }

    #[test]
    fn cover_registration_returns_a_nonempty_picture_id() {
        let request =
            RegisterPlaylistImageRequest::parse_from_bytes(&register("token").unwrap()).unwrap();
        assert_eq!(request.upload_token(), "token");
        assert!(register("").is_err());
        let id = picture(&[0x0a, 0x02, 0xff, 0x00]).unwrap();
        let op = set_picture(id);
        let values = &op.update_list_attributes.new_attributes.values;
        assert_eq!(values.picture(), [0xff, 0x00]);
        assert_eq!(values.name, None);
        assert!(picture(&[0x0a, 0x00]).is_err());
        assert!(picture(&[]).is_err());
    }
}
