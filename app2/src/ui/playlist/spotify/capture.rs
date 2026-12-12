use std::{
    io,
    path::{Path, PathBuf},
};

use gpui::{Bounds, Pixels, SpanId};

use crate::{
    localization::Locale,
    providers::{Capabilities, Home},
    state::{ActiveSession, HomeContent, HomeView, Intent, Screen},
    storage::{AccountSummary, LocalChange, Snapshot, Store},
    ui::TITLE,
};

use super::{Action, Draft, MainView, PROVIDER, Page, Preview};
use gpui::{Context, Div, Task, Window, prelude::*};
use std::sync::Arc;

const FIXTURE_DIRECTORY: &str = "spotify-editor-fixture";
const PROFILE: &str = "capture-spotify-editor";
pub(super) const EDITOR_SPAN: SpanId = u64::from_be_bytes(*b"spotedit");
pub(super) const CONTROLS_SPAN: SpanId = u64::from_be_bytes(*b"spotctrl");

pub(super) fn measure(section: Div, span: SpanId) -> Div {
    section.relative().child(
        gpui::canvas(
            |_, _, _| (),
            move |bounds, (), window, _| window.with_paint_span(span, bounds, |_| {}),
        )
        .absolute()
        .size_full(),
    )
}

impl MainView {
    pub fn spotify_playlist_editor_geometry_for_capture(
        &self,
        window: &Window,
    ) -> Option<[Bounds<Pixels>; 2]> {
        Some([
            window.rendered_span(EDITOR_SPAN)?,
            window.rendered_span(CONTROLS_SPAN)?,
        ])
    }

    pub fn seed_spotify_playlist_editor_for_capture(
        profile: &Path,
        locale: &str,
    ) -> gpui::Result<()> {
        let locale = Locale::from_code(locale).ok_or_else(|| io::Error::other("Invalid locale"))?;
        Store::open(profile)?.write_local_change(LocalChange::InterfaceLanguage(locale))?;
        let fixture = Store::open(profile.join(FIXTURE_DIRECTORY))?;
        let mut connection =
            rusqlite::Connection::open(fixture.directory().join("mediadeka.sqlite3"))?;
        let transaction = connection.transaction()?;
        let capabilities = serde_json::to_string(&Capabilities {
            home: true,
            profile_selection: false,
            device_code: false,
        })?;
        transaction.execute(
            "INSERT INTO account (provider, profile_id, display_name, capabilities, credential_ref)
             VALUES ('spotify', ?1, 'Spotify Preview', ?2, hex(randomblob(16)))",
            rusqlite::params![PROFILE, capabilities],
        )?;
        transaction.execute(
            "INSERT INTO account_source VALUES ('spotify', ?1)",
            [PROFILE],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub fn open_spotify_playlist_editor_for_capture(
        &mut self,
        profile: PathBuf,
        title: &'static str,
        description: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Task<gpui::Result<()>> {
        cx.spawn_in(window, async move |view, cx| {
            let account = crate::runtime::database()
                .spawn(move || {
                    Store::open(profile.join(FIXTURE_DIRECTORY))?.account(PROVIDER, PROFILE)
                })
                .await?
                .ok_or_else(|| io::Error::other("Missing Spotify editor fixture account"))?;
            view.update_in(cx, |view, window, cx| {
                let request = view.state.begin(Intent::Startup);
                view.state.finish(
                    &request,
                    Screen::Home(HomeView {
                        session: ActiveSession::Account {
                            provider: PROVIDER,
                            profile: account.profile.clone(),
                            capabilities: account.capabilities,
                        },
                        content: HomeContent::Fresh(Snapshot::received(Home {
                            title: TITLE.into(),
                            items: Vec::new(),
                            sections: Vec::new(),
                        })),
                        accounts: vec![AccountSummary {
                            provider: PROVIDER,
                            profile: account.profile.clone(),
                        }],
                        switch_issue: None,
                    }),
                );
                view.show_music_page(Page::Playlists, window, cx);
                let ui = &mut view.playlist.spotify;
                ui.draft = Some(Draft {
                    generation: Arc::new(()),
                    route: view.workspace.routes.selection().0,
                    profile: account.profile.id.clone(),
                    key: None,
                    order: None,
                    action: Action::Create,
                    return_focus: window.focused(cx),
                    preview: Some(Preview {
                        account,
                        playlist: None,
                        revision: None,
                    }),
                    cover: None,
                    request: None,
                    picker: None,
                    problem: None,
                });
                ui.title.update(cx, |field, cx| {
                    field.set_text(title, cx);
                    field.focus(window, cx);
                });
                ui.description
                    .update(cx, |field, cx| field.set_text(description, cx));
                cx.notify();
            })?;
            Ok(())
        })
    }
}
