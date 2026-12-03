use crate::tr;

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::Context;

use crate::{
    model::reference::{yandex_user_playlist_parts, yandex_valid_playlist_id},
    playlist::PlaylistKey,
    providers::{
        ProviderId,
        yandex::{PlaylistVisibility, playlist_visibility, set_playlist_visibility},
    },
    storage::{Account, Store},
    ui::{MainView, connections::yandex},
};

#[derive(Default)]
pub(in crate::ui) struct VisibilitySettings {
    open: Option<Open>,
    writing: bool,
}

impl VisibilitySettings {
    pub(in crate::ui) fn writing(&self) -> bool {
        self.writing
    }
}

struct Open {
    key: PlaylistKey,
    profile: String,
    generation: Arc<AtomicBool>,
    state: State,
}

impl Drop for Open {
    fn drop(&mut self) {
        self.generation.store(true, Ordering::Relaxed);
    }
}

enum State {
    Loading,
    Unavailable,
    Ready(Account, PlaylistVisibility),
    Saving,
    Error(String),
}

pub(super) enum VisibilityMenu {
    Loading,
    Ready {
        current: PlaylistVisibility,
        next: PlaylistVisibility,
    },
    Saving,
    Error(String),
}

pub(super) fn visibility_label(visibility: PlaylistVisibility) -> &'static str {
    match visibility {
        PlaylistVisibility::Private => tr!("playlist.visibility.private"),
        PlaylistVisibility::Public => tr!("playlist.visibility.public"),
    }
}

pub(super) fn visibility_action(visibility: PlaylistVisibility) -> &'static str {
    match visibility {
        PlaylistVisibility::Private => tr!("playlist.visibility.make-private"),
        PlaylistVisibility::Public => tr!("playlist.visibility.make-public"),
    }
}

fn next_visibility(current: PlaylistVisibility) -> PlaylistVisibility {
    match current {
        PlaylistVisibility::Private => PlaylistVisibility::Public,
        PlaylistVisibility::Public => PlaylistVisibility::Private,
    }
}

fn candidate<'a>(key: &'a PlaylistKey, connected: &str) -> Option<&'a str> {
    match key {
        PlaylistKey::Source {
            provider: ProviderId::YandexMusic,
            profile,
            id,
        } if profile
            .as_deref()
            .is_none_or(|profile| profile == connected)
            && yandex_valid_playlist_id(id)
            && !yandex_user_playlist_parts(id).is_some_and(|(owner, kind)| {
                matches!(kind.parse::<u64>(), Ok(0 | 3))
                    || (owner.bytes().all(|byte| byte.is_ascii_digit()) && owner != connected)
            }) =>
        {
            Some(id)
        }
        _ => None,
    }
}

impl MainView {
    pub(in crate::ui) fn close_playlist_visibility(&mut self) {
        self.playlist_visibility.open = None;
    }

    pub(super) fn open_playlist_visibility(&mut self, cx: &mut Context<Self>) {
        let Some(open) = &self.playlist.open else {
            return;
        };
        let Some(profile) = self.connected_provider_profile(ProviderId::YandexMusic) else {
            return;
        };
        let key = open.target.key.clone();
        if candidate(&key, profile).is_none() {
            return;
        }
        self.playlist_visibility.open = Some(Open {
            key,
            profile: profile.to_owned(),
            generation: Arc::new(AtomicBool::new(false)),
            state: State::Loading,
        });
        if !self.playlist_visibility.writing {
            self.load_playlist_visibility(cx);
        }
    }

    fn visibility_open(&self) -> Option<&Open> {
        let open = self.playlist_visibility.open.as_ref()?;
        (self.playlist_menu_open()
            && self.playlist.open.as_ref()?.target.key == open.key
            && self.connected_provider_profile(ProviderId::YandexMusic)? == open.profile.as_str())
        .then_some(open)
    }

    pub(super) fn playlist_visibility_menu(&self) -> Option<VisibilityMenu> {
        Some(match &self.visibility_open()?.state {
            State::Loading => VisibilityMenu::Loading,
            State::Saving => VisibilityMenu::Saving,
            State::Unavailable => return None,
            State::Ready(_, current) => VisibilityMenu::Ready {
                current: *current,
                next: next_visibility(*current),
            },
            State::Error(message) => VisibilityMenu::Error(message.clone()),
        })
    }

    fn load_playlist_visibility(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.visibility_open() else {
            return;
        };
        let Some(id) = candidate(&open.key, &open.profile).map(str::to_owned) else {
            return;
        };
        let profile = open.profile.clone();
        let generation = open.generation.clone();
        let cancelled = generation.clone();
        cx.spawn(async move |view, cx| {
            let result = crate::runtime::network()
                .spawn(move || {
                    let store = Store::open_default().map_err(|error| error.to_string())?;
                    let (account, credentials) = yandex::access(&store, &profile, None)?;
                    let value =
                        playlist_visibility(&credentials, &account.profile, &id, &cancelled)
                            .map_err(|error| error.to_string())?;
                    yandex::current(&store, &profile, Some(&account))?;
                    Ok(value.map(|value| (account, value)))
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.receive_playlist_visibility(&generation, result, cx);
            });
        })
        .detach();
    }

    fn receive_playlist_visibility(
        &mut self,
        generation: &Arc<AtomicBool>,
        result: Result<Option<(Account, PlaylistVisibility)>, String>,
        cx: &mut Context<Self>,
    ) {
        if !self
            .visibility_open()
            .is_some_and(|open| Arc::ptr_eq(&open.generation, generation))
        {
            return;
        }
        if let Some(open) = &mut self.playlist_visibility.open {
            open.state = match result {
                Ok(Some((account, visibility))) => State::Ready(account, visibility),
                Ok(None) => State::Unavailable,
                Err(error) => State::Error(error),
            };
            cx.notify();
        }
    }

    pub(super) fn change_playlist_visibility(
        &mut self,
        desired: PlaylistVisibility,
        cx: &mut Context<Self>,
    ) {
        if self.playlist_visibility.writing
            || self.shutdown_window.is_some()
            || self.disconnecting()
        {
            return;
        }
        let Some(open) = self.visibility_open() else {
            return;
        };
        let State::Ready(account, current) = &open.state else {
            return;
        };
        if desired != next_visibility(*current) {
            return;
        }
        let Some(id) = candidate(&open.key, &open.profile).map(str::to_owned) else {
            return;
        };
        let expected = account.clone();
        let generation = open.generation.clone();
        self.playlist_visibility.writing = true;
        if let Some(open) = &mut self.playlist_visibility.open {
            open.state = State::Saving;
        }
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = crate::runtime::network()
                .spawn(move || {
                    yandex::write(&expected, |account, credentials, cancelled| {
                        set_playlist_visibility(
                            credentials,
                            &account.profile,
                            &id,
                            desired,
                            cancelled,
                        )
                        .map(|value| Some((account.clone(), value)))
                        .map_err(|error| error.to_string())
                    })
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.playlist_visibility.writing = false;
                if view
                    .visibility_open()
                    .is_some_and(|open| !Arc::ptr_eq(&open.generation, &generation))
                {
                    view.load_playlist_visibility(cx);
                } else {
                    view.receive_playlist_visibility(&generation, result, cx);
                }
                view.finish_shutdown(cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_yandex_playlist_candidates_for_the_connected_profile_are_checked() {
        let key = |provider, profile, id: &str| PlaylistKey::Source {
            provider,
            profile,
            id: id.into(),
        };
        assert_eq!(
            candidate(&key(ProviderId::YandexMusic, Some("7".into()), "7:42"), "7"),
            Some("7:42")
        );
        assert_eq!(
            candidate(&key(ProviderId::YandexMusic, None, "nickname:42"), "7"),
            Some("nickname:42")
        );
        for key in [
            key(ProviderId::Spotify, Some("7".into()), "7:42"),
            key(ProviderId::YandexMusic, Some("8".into()), "7:42"),
            key(ProviderId::YandexMusic, None, "8:42"),
            key(ProviderId::YandexMusic, None, "7:3"),
            PlaylistKey::Local(42),
        ] {
            assert_eq!(candidate(&key, "7"), None, "{key:?}");
        }
    }
}
