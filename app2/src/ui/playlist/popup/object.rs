use guise::IconName;

use crate::{music::ObjectKind, tr};

use super::{Command, Item, MainView};

fn has_catalog_header(view: &MainView) -> bool {
    view.displayed_music_target()
        .is_some_and(|target| matches!(target.object.kind, ObjectKind::Album | ObjectKind::Artist))
}

fn append_group(items: &mut Vec<Item>, mut group: impl Iterator<Item = Item>) {
    if let Some(first) = group.next() {
        items.push(first.separated(!items.is_empty()));
        items.extend(group);
    }
}

fn copies(view: &MainView) -> impl Iterator<Item = Item> {
    view.music_link_copy_entries().map(|(title, link)| {
        Item::new(
            title,
            IconName::Copy,
            Command::CopyMusicLink {
                platform: link.platform.clone(),
                url: link.url.clone(),
            },
        )
    })
}

pub(super) fn links(view: &MainView, can_search: bool) -> Vec<Item> {
    let search = can_search.then(|| {
        Item::new(
            view.music_platform_search_label(),
            IconName::Search,
            Command::ToggleMusicPlatformSearch,
        )
    });
    if has_catalog_header(view) {
        let mut items: Vec<_> = search.into_iter().collect();
        append_group(&mut items, copies(view));
        items
    } else {
        let mut items: Vec<_> = copies(view).collect();
        append_group(&mut items, search.into_iter());
        items
    }
}

pub(super) fn hero(view: &MainView, playable: bool) -> Vec<Item> {
    let catalog_header = has_catalog_header(view);
    let at_object = view
        .displayed_music_target()
        .is_some_and(|target| view.workspace.routes.current().music_target() == Some(target));
    let radio = view
        .object_radio_label()
        .filter(|_| !catalog_header || at_object)
        .map(|label| Item::new(label, IconName::Radio, Command::ObjectRadio));
    let queue = [
        (tr!("playlist.play-next"), IconName::ListStart, true),
        (tr!("playlist.queue-end"), IconName::ListEnd, false),
    ]
    .into_iter()
    .filter(move |_| playable)
    .map(|(label, icon, next)| Item::new(label, icon, Command::ObjectQueue { next }));
    let original = view.catalog_header_original_request().map(|request| {
        Item::new(
            request.label(),
            IconName::Download,
            Command::FindOriginal(request),
        )
    });
    let pin = view
        .object_action_target()
        .and_then(|target| crate::ui::workspace::pins::pin_of_object(&target))
        .map(|pin| {
            let (title, glyph) = if view.is_pinned(&pin.id) {
                (tr!("action.unpin"), IconName::PinOff)
            } else {
                (tr!("action.pin"), IconName::Pin)
            };
            Item::new(title, glyph, Command::PinObject(pin))
        });
    let permalink = if !catalog_header || at_object {
        view.catalog_permalink()
    } else {
        None
    };
    let links = permalink
        .map(|url| {
            Item::new(
                tr!("playlist.copy-app-link"),
                IconName::Copy,
                Command::CopyMusicLink {
                    platform: "mediadeka".into(),
                    url,
                },
            )
        })
        .into_iter()
        .chain(copies(view).filter(|_| at_object));

    if !catalog_header {
        return queue.chain(radio).chain(pin).chain(links).collect();
    }
    let mut items = Vec::new();
    append_group(&mut items, radio.into_iter());
    append_group(&mut items, queue);
    append_group(&mut items, original.into_iter());
    append_group(
        &mut items,
        view.album_offline_info()
            .map(|_| {
                Item::new(
                    tr!("acq.bulk-title"),
                    IconName::Download,
                    Command::AlbumAvailableOffline,
                )
            })
            .into_iter(),
    );
    append_group(&mut items, pin.into_iter());
    append_group(&mut items, links);
    items
}
