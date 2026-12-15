mod mix;

use std::{fs, io, path::Path, sync::atomic::AtomicBool};

use chrono::{Days, Local};
use gpui::{Context, Window};

use crate::{
    music::likes::LikeIdentity,
    playback::{ListeningCheckpoint, Status},
    playlist::PlaylistKey,
    providers::{
        Capabilities, ErrorKind, Home, HomeItem, HomeSection, HomeSectionPage, HomeSectionStyle,
        Profile, ProviderError, ProviderId,
    },
    state::{ActiveSession, HomeContent, HomeView, Intent, Issue, Screen},
    storage::{AccountSummary, Snapshot, Store},
    ui::workspace::{Page, Target},
};

use super::MainView;

impl MainView {
    #[cfg(windows)]
    pub fn start_local_guest_for_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_local_guest_for_capture(
            HomeContent::Fresh(Snapshot::received(Home {
                title: super::super::TITLE.into(),
                items: Vec::new(),
                sections: Vec::new(),
            })),
            window,
            cx,
        );
        self.load_like_defaults(cx);
    }

    #[cfg(windows)]
    pub fn show_local_guest_feed_for_capture(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = ["Тихие улицы", "Отражения в окнах"]
            .into_iter()
            .enumerate()
            .map(|(index, title)| HomeItem {
                id: format!("guest-fixture-{index}"),
                title: title.into(),
                subtitle: String::new(),
                url: None,
                artwork: None,
            })
            .collect();
        self.set_local_guest_for_capture(
            HomeContent::Fresh(Snapshot::received(Home {
                title: "Знакомство с музыкой".into(),
                items,
                sections: Vec::new(),
            })),
            window,
            cx,
        );
    }

    #[cfg(windows)]
    pub fn show_local_guest_issue_for_capture(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_local_guest_for_capture(
            HomeContent::Empty(Issue::Provider(ProviderError {
                kind: ErrorKind::Unavailable,
                message: "Гостевая подборка недоступна.".into(),
            })),
            window,
            cx,
        );
    }

    #[cfg(windows)]
    fn set_local_guest_for_capture(
        &mut self,
        content: HomeContent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let startup = self.state.begin(Intent::Startup);
        self.state.finish(
            &startup,
            Screen::Home(HomeView {
                session: ActiveSession::Guest,
                content,
                accounts: Vec::new(),
                switch_issue: None,
            }),
        );
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn show_paged_shelf_for_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let provider = ProviderId::Spotify;
        let profile = Profile {
            id: "capture-shelf".into(),
            name: "Тестовый профиль".into(),
        };
        let items: Vec<_> = (1..=31)
            .map(|index| HomeItem {
                id: format!("spotify:playlist:{index:022}"),
                title: format!("Плейлист {index:02}"),
                subtitle: "Подборка Spotify".into(),
                url: None,
                artwork: None,
            })
            .collect();
        let snapshot = Snapshot::received(Home {
            title: "Плейлисты Spotify".into(),
            sections: vec![HomeSection {
                title: "Плейлисты Spotify".into(),
                len: items.len(),
                style: HomeSectionStyle::Collections,
                ..Default::default()
            }],
            items,
        });
        let request = self.state.begin(Intent::Startup);
        self.state.finish(
            &request,
            Screen::Home(HomeView {
                session: ActiveSession::Account {
                    provider,
                    profile: profile.clone(),
                    capabilities: Capabilities {
                        home: true,
                        profile_selection: false,
                        device_code: false,
                    },
                },
                content: HomeContent::Fresh(snapshot),
                accounts: vec![AccountSummary { provider, profile }],
                switch_issue: None,
            }),
        );
        self.show_music_page(Page::Home, window, cx);
        self.filter_home(Some(provider), cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn show_soundcloud_partial_for_capture(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let provider = ProviderId::SoundCloud;
        let profile = Profile {
            id: "capture-soundcloud".into(),
            name: "Тестовый профиль".into(),
        };
        let items = [
            ("1", "Ночная сессия", "Новая рекомендация"),
            ("2", "После полуночи", "Новая рекомендация"),
            ("3", "Городские огни", "Сохранённая публикация"),
            ("4", "Долгая дорога домой", "Сохранённый репост"),
        ]
        .map(|(id, title, subtitle)| HomeItem {
            id: id.into(),
            title: title.into(),
            subtitle: subtitle.into(),
            url: None,
            artwork: None,
        })
        .to_vec();
        let snapshot = Snapshot::received(Home {
            title: "SoundCloud".into(),
            items,
            sections: vec![
                HomeSection {
                    title: "Рекомендации для вас".into(),
                    len: 2,
                    ..Default::default()
                },
                HomeSection {
                    title: "Лента подписок".into(),
                    start: 2,
                    len: 2,
                    page: HomeSectionPage::Activity,
                    ..Default::default()
                },
            ],
        });
        let request = self.state.begin(Intent::Startup);
        self.state.finish(
            &request,
            Screen::Home(HomeView {
                session: ActiveSession::Account {
                    provider,
                    profile: profile.clone(),
                    capabilities: Capabilities {
                        home: true,
                        profile_selection: false,
                        device_code: false,
                    },
                },
                content: HomeContent::Partial {
                    snapshot,
                    issue: Issue::Provider(ProviderError {
                        kind: ErrorKind::Unavailable,
                        message: "Лента подписок временно недоступна.".into(),
                    }),
                },
                accounts: vec![AccountSummary { provider, profile }],
                switch_issue: None,
            }),
        );
        self.filter_home(Some(provider), cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn filter_active_home_for_capture(&mut self, cx: &mut Context<Self>) {
        if let Some((home, _)) = self.state.home_view() {
            self.filter_home(Some(super::FeedSource::active(home).provider), cx);
        }
    }

    pub fn show_combined_home_for_capture(&mut self, cx: &mut Context<Self>) {
        use super::FeedSource;

        let spotify = ProviderId::Spotify;
        let jellyfin = ProviderId::Jellyfin;
        let youtube = ProviderId::YouTubeMusic;
        let yandex = ProviderId::YandexMusic;
        let soundcloud = ProviderId::SoundCloud;
        let make_account = |provider: ProviderId| AccountSummary {
            provider,
            profile: Profile {
                id: format!("capture-{}", provider.as_str()),
                name: "Тестовый профиль".into(),
            },
        };
        let accounts = vec![
            make_account(spotify),
            make_account(jellyfin),
            make_account(youtube),
            make_account(yandex),
            make_account(soundcloud),
        ];
        let profile = accounts[0].profile.clone();
        let spotify_home = sample_collection(spotify, 1, ["Новые релизы", "Снова в наушниках"]);
        let request = self.state.begin(Intent::Startup);
        self.state.finish(
            &request,
            Screen::Home(HomeView {
                session: ActiveSession::Account {
                    provider: spotify,
                    profile,
                    capabilities: Capabilities {
                        home: true,
                        profile_selection: false,
                        device_code: false,
                    },
                },
                content: HomeContent::Fresh(spotify_home),
                accounts: accounts.clone(),
                switch_issue: None,
            }),
        );
        self.home.feeds.set_for_capture(
            FeedSource {
                provider: jellyfin,
                profile: Some(accounts[1].profile.id.clone()),
            },
            HomeContent::Cached {
                snapshot: sample_collection(
                    jellyfin,
                    3,
                    ["Из домашней коллекции", "Последние альбомы"],
                ),
                issue: Issue::Provider(ProviderError {
                    kind: ErrorKind::Network,
                    message: "Сервер недоступен.".into(),
                }),
            },
        );
        self.home.feeds.set_for_capture(
            FeedSource {
                provider: youtube,
                profile: Some(accounts[2].profile.id.clone()),
            },
            HomeContent::Fresh(sample_collection(
                youtube,
                2,
                ["Миксы для вас", "Утренние миксы"],
            )),
        );
        self.home.feeds.set_for_capture(
            FeedSource {
                provider: yandex,
                profile: Some(accounts[3].profile.id.clone()),
            },
            HomeContent::Fresh(sample_collection(
                yandex,
                1,
                ["Новое для тебя", "Твои плейлисты"],
            )),
        );
        self.home.feeds.set_for_capture(
            FeedSource {
                provider: soundcloud,
                profile: Some(accounts[4].profile.id.clone()),
            },
            HomeContent::Fresh(sample_collection(
                soundcloud,
                1,
                ["Рекомендации", "Понравившиеся треки"],
            )),
        );
        self.filter_home(None, cx);
        cx.notify();
    }

    pub fn fail_home_switch_for_capture(&mut self, cx: &mut Context<Self>) {
        let switch = self
            .state
            .begin_account(ProviderId::Spotify, "missing".into());
        self.state.finish(
            &switch,
            Screen::Failed(crate::state::Failure {
                intent: Intent::SwitchAccount,
                issue: Issue::Provider(ProviderError {
                    kind: ErrorKind::Network,
                    message: "Тестовая ошибка подключения".into(),
                }),
            }),
        );
        cx.notify();
    }

    pub fn populate_for_you_for_capture(&mut self, cx: &mut Context<Self>) {
        let provider = ProviderId::YandexMusic;
        let mut snapshot = sample_collection(provider, 5, ["Знакомое", "Открытия"]);
        snapshot.home.items[0].id = "playlist:12:23".into();
        snapshot.home.items[0].title = "Плейлист дня".into();
        self.home.feeds.set_for_capture(
            super::FeedSource {
                provider,
                profile: Some(format!("capture-{}", provider.as_str())),
            },
            HomeContent::Fresh(snapshot),
        );
        let entries = [
            ("Тихий вечер", "Северный ансамбль", 238),
            ("Свет в переходе", "Линии", 192),
        ]
        .into_iter()
        .enumerate()
        .map(
            |(index, (title, artist, duration))| crate::playback::QueueEntry {
                playlist: PlaylistKey::Local(1),
                playlist_revision: None,
                recommendations: Vec::new(),
                index,
                track: crate::playlist::PlaylistTrack {
                    id: format!("for-you-{index}"),
                    title: title.into(),
                    artist: artist.into(),
                    artists: Vec::new(),
                    artist_credits: Vec::new(),
                    album: None,
                    album_ref: None,
                    artwork: None,
                    added: None,
                    duration: Some(duration),
                    media: Some(crate::playlist::Media::File(
                        format!("for-you-{index}.wav").into(),
                    )),
                },
            },
        )
        .collect();
        self.player.update(cx, |bar, cx| {
            bar.command(cx, |playback| playback.append(entries))
        });
        cx.notify();
    }

    pub fn publish_late_home_source_for_capture(
        &mut self,
        provider: ProviderId,
        cx: &mut Context<Self>,
    ) {
        let source = super::FeedSource {
            provider,
            profile: Some(format!("capture-{}", provider.as_str())),
        };
        let mut snapshot =
            sample_collection(provider, 4, ["Вечерняя коллекция", "Недавние релизы"]);
        snapshot.home.sections.pop();
        self.publish_home_source_for_capture(source, HomeContent::Fresh(snapshot), cx);
    }

    pub fn combined_home_semantics_for_capture(&self) -> serde_json::Value {
        let Some((home, refreshing)) = self.state.home_view() else {
            return serde_json::Value::Null;
        };
        let active = super::FeedSource::active(home);
        let sources = super::FeedSource::available(home);
        let visible = self.home_visible_sources(&sources).into_iter()
            .map(|source| {
                let feed = self.home.feeds.get(source, &active, home, refreshing);
                serde_json::json!({"provider": source.provider.as_str(), "status": feed.status(), "shelves": feed.snapshot().map_or(0, |snapshot| snapshot.home.sections.len()) })
            }).collect::<Vec<_>>();
        serde_json::json!({"active": active.provider.as_str(), "visible": visible})
    }

    pub fn seed_home_listening_for_capture(profile: &Path, fixture: &Path) -> gpui::Result<i64> {
        let archived =
            profile.join("Архивная запись с длинным названием для проверки компактного окна.wav");
        fs::copy(fixture, &archived)?;
        let lyrics = fixture.with_extension("lrc");
        if lyrics.is_file() {
            fs::copy(lyrics, archived.with_extension("lrc"))?;
        }
        let id = crate::ui::seed_playlist_capture(profile, &[fixture.to_owned(), archived])?;
        let store = Store::open(profile)?;
        let playlist = PlaylistKey::Local(id);
        let tracks = store
            .local_playlist(id)?
            .ok_or_else(|| io::Error::other("Тестовый плейлист не проиндексирован."))?
            .tracks;
        let [repeat, forgotten] = tracks.as_slice() else {
            return Err(io::Error::other("Ожидались две тестовые записи.").into());
        };
        let today = Local::now().date_naive();
        let checkpoint =
            |track: &crate::playlist::PlaylistTrack, days, play_id: &str| ListeningCheckpoint {
                play_id: play_id.to_owned(),
                day: today - Days::new(days),
                listened_ms: u64::from(track.duration.unwrap_or_default()) * 750,
                playlist: playlist.clone(),
                track: track.clone(),
                account: None,
                metadata_account: None,
            };
        store.write_listening_stats(&[
            checkpoint(repeat, 2, "repeat-first"),
            checkpoint(repeat, 1, "repeat-second"),
            checkpoint(forgotten, 120, "archive"),
        ])?;
        let like = LikeIdentity::from_track(&playlist, forgotten)
            .ok_or_else(|| io::Error::other("Нет локальной идентичности тестовой записи."))?;
        store.set_local_like(&like, forgotten, true, &AtomicBool::new(false))?;
        Ok(id)
    }

    pub fn open_home_listening_fixture(
        &mut self,
        id: i64,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.show_combined_home_for_capture(cx);
        self.refresh_local_playlists(cx);
        self.show_playlist(Target::local(id, "Локальный плейлист".into()), window, cx);
    }

    pub fn return_home_from_listening_fixture(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.show_music_page(Page::Home, window, cx);
    }

    pub fn home_fixture_queue_open(&self) -> bool {
        self.panel_is_open_on_queue()
    }

    pub fn home_listening_playback_for_capture(&self, cx: &Context<Self>) -> serde_json::Value {
        let player = self.player.read(cx).snapshot();
        serde_json::json!({
            "revision": player.queue_revision,
            "current_index": player.queue_position,
            "length": player.queue_len,
            "playing": player.status == Status::Playing,
        })
    }

    pub fn home_for_you_origin_for_capture(&self) -> f32 {
        self.home.for_you_origin.get()
    }

    pub fn pause_home_listening_fixture(&mut self, cx: &mut Context<Self>) {
        self.player.update(cx, |bar, cx| {
            bar.command(cx, |playback| playback.toggle_pause())
        });
    }

    pub fn seek_home_listening_fixture(&mut self, cx: &mut Context<Self>) {
        self.player.update(cx, |bar, cx| {
            bar.command(cx, |playback| {
                if let Some(duration) = playback.duration() {
                    playback.seek(duration * 0.42);
                }
            });
        });
    }

    pub fn home_listening_fixture_state(
        &self,
        id: i64,
        cx: &Context<Self>,
    ) -> (Option<u64>, f64, bool, f32, usize, usize) {
        let key = PlaylistKey::Local(id);
        let collection_key = crate::playback::CollectionKey::Playlist(key.clone());
        let resume = self
            .history
            .collections
            .iter()
            .find(|record| record.key == collection_key);
        let position = self.player.read(cx).position();
        let playing = self.player_snapshot.status == Status::Playing;
        let recent = self
            .history
            .rows()
            .iter()
            .filter(|row| row.key == key)
            .count();
        (
            resume.map(|record| record.progress.position_ms),
            position,
            playing,
            resume.map_or(0., |record| record.progress.fraction()),
            recent,
            self.player_snapshot.queue_len,
        )
    }
}

fn sample_collection(provider: ProviderId, received_at_ms: i64, shelves: [&str; 2]) -> Snapshot {
    let mut items = Vec::new();
    let mut sections = Vec::new();
    for title in shelves {
        let start = items.len();
        for track in [
            "Ночной поезд",
            "Первые огни",
            "Последняя остановка",
            "На рассвете",
        ] {
            let id = match provider {
                ProviderId::Spotify => format!("spotify:track:{:022}", items.len() + 1),
                ProviderId::YouTubeMusic if title == "Миксы для вас" => {
                    format!("browse:VLPL{:011}", items.len() + 1)
                }
                ProviderId::YouTubeMusic => format!("video:{:011}", items.len() + 1),
                ProviderId::YandexMusic => format!("track:{}", items.len() + 1),
                ProviderId::SoundCloud => format!("{}", items.len() + 1),
                _ => format!("{:032}", items.len() + 1),
            };
            items.push(HomeItem {
                id,
                title: track.into(),
                subtitle: provider.display_name().into(),
                url: None,
                artwork: None,
            });
        }
        sections.push(HomeSection {
            title: title.into(),
            start,
            len: items.len() - start,
            ..Default::default()
        });
    }
    Snapshot {
        home: Home {
            title: provider.display_name().into(),
            sections,
            items,
        },
        received_at_ms,
    }
}
