use gpui::{AnyElement, Context, Div, Role, div, prelude::*, px};
use guise::{Button, Size, Variant};

use crate::{
    model::PublicLink,
    music::{
        ObjectKind,
        independent::{CatalogDetail, CatalogHit, CatalogSource},
    },
    ui::{
        MainView,
        components::entity_link,
        design_system::controls::ControlVariant,
        fluid_glass::{artwork::Seed, tokens},
        music::{
            detail::hero::{Hero, HeroArtwork},
            detail_style::{self, Ink, ReleasePresentation},
            heading,
            release_layout::TrackCoverage,
        },
        workspace::{PublicRelation, Route},
    },
};

use super::original;

pub(super) fn public_kind_label(link: &PublicLink, hit: Option<&CatalogHit>) -> &'static str {
    if link.kind == ObjectKind::Album {
        hit.filter(|hit| hit.link.same_address(link))
            .and_then(|hit| hit.release_kind.map(ReleasePresentation::from_kind))
            .map_or_else(|| crate::tr!("catalog.release"), ReleasePresentation::label)
    } else {
        link.kind.label()
    }
}

fn credit_target<'a>(
    page: &'a CatalogDetail,
    kind: ObjectKind,
    name: &str,
) -> Option<&'a CatalogHit> {
    let mut matching = page.related.iter().filter(|row| {
        row.link.kind == kind
            && row.title == name
            && row.link.platform == page.item.link.platform
            && CatalogSource::from_link(&row.link).is_some()
    });
    let target = matching.next()?;
    matching.next().is_none().then_some(target)
}

fn release_facts(hit: &CatalogHit) -> String {
    let date = hit
        .release_date
        .as_deref()
        .filter(|value| !value.is_empty());
    let shown_date = date
        .map(crate::ui::labels::readable_date)
        .or_else(|| hit.year.map(|y| y.to_string()));
    let repeated = match hit.release_kind {
        Some(crate::model::ReleaseKind::Single) => Some("Single"),
        Some(crate::model::ReleaseKind::Album) => Some("Album"),
        Some(crate::model::ReleaseKind::Ep) => Some("EP"),
        None => None,
    };
    let details = hit
        .edition
        .as_deref()
        .filter(|value| !value.is_empty())
        .into_iter()
        .flat_map(|value| value.split(" · "))
        .filter(|value| {
            Some(*value) != date
                && Some(*value) != shown_date.as_deref()
                && !repeated.is_some_and(|kind| value.eq_ignore_ascii_case(kind))
        })
        .map(str::to_owned);
    shown_date
        .iter()
        .cloned()
        .chain(details)
        .collect::<Vec<_>>()
        .join(" · ")
}

impl MainView {
    fn public_header_credit(
        &self,
        id: &'static str,
        name: &str,
        kind: ObjectKind,
        detail: Option<&CatalogDetail>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let label = div()
            .id(id)
            .accessibility_id(id)
            .min_w_0()
            .truncate()
            .tooltip(guise::tooltip(name.to_owned()))
            .child(name.to_owned());
        let Some((page, target)) =
            detail.and_then(|p| credit_target(p, kind, name).map(|t| (p, t)))
        else {
            return label
                .role(Role::Label)
                .aria_label(name.to_owned())
                .into_any_element();
        };
        let parent = page.item.link.clone();
        let target_address = target.link.clone();
        let name = name.to_owned();
        let owner = cx.weak_entity();
        let order = if kind == ObjectKind::Album { 33 } else { 32 };
        entity_link::activate(label, name.clone(), order, move |window, cx| {
            let _ = owner.update(cx, |view, cx| {
                let Route::PublicMusic { link } = view.workspace.routes.current() else {
                    return;
                };
                if !link.same_address(&parent) {
                    return;
                }
                let destination = view
                    .public_display(&parent)
                    .detail
                    .and_then(|result| result.as_ref().ok())
                    .and_then(|p| credit_target(p, kind, &name))
                    .filter(|row| row.link.same_address(&target_address))
                    .cloned();
                if let Some(target) = destination {
                    let origin = PublicRelation::from_hit(&target);
                    view.open_public_result(target, Some(origin), window, cx);
                }
            });
        })
        .into_any_element()
    }

    pub(super) fn public_music_header(
        &self,
        hit: &CatalogHit,
        detail: Option<&CatalogDetail>,
        compact: bool,
        width: f32,
        cx: &Context<Self>,
    ) -> Div {
        let hero = Hero::new(hit.link.kind, width, compact);
        let high_contrast = self.fluid_high_contrast(cx);
        let ink = Ink::new(true, high_contrast);
        let kind = public_kind_label(&hit.link, Some(hit));
        let mut credits = detail_style::catalog_metadata_row()
            .text_color(ink.secondary)
            .text_size(px(tokens::text::METADATA));
        let mut credited = false;
        if let Some((lead, rest)) = hit.artists.split_first() {
            credits = credits.child(self.public_header_credit(
                "public-music-credit-artist",
                lead,
                ObjectKind::Artist,
                detail,
                cx,
            ));
            if !rest.is_empty() {
                credits = credits.child(detail_style::catalog_fact(
                    "public-music-other-artists",
                    rest.join(", "),
                    ink,
                    compact,
                ));
            }
            credited = true;
        }
        if let Some(album) = hit.album.as_deref().filter(|album| *album != hit.title) {
            credits =
                credits
                    .when(credited, |row| row.child("·"))
                    .child(self.public_header_credit(
                        "public-music-credit-album",
                        album,
                        ObjectKind::Album,
                        detail,
                        cx,
                    ));
            credited = true;
        }
        let mut facts = release_facts(hit);
        if hit.link.kind == ObjectKind::Album
            && let Some(page) = detail
        {
            let rows = page
                .related
                .iter()
                .filter(|row| row.link.kind == ObjectKind::Track)
                .count();
            let raw = hit.tracklist.len();
            let loaded = if rows == 0 { raw } else { rows };
            let reported = (raw > 0)
                .then_some(raw)
                .or_else(|| (!page.partial && loaded > 0).then_some(loaded));
            if let Some(count) = TrackCoverage::from_rows(loaded, reported).caption() {
                if !facts.is_empty() {
                    facts.push_str(" · ");
                }
                facts.push_str(&count);
            }
        }
        let mut body = hero
            .body()
            .child(
                detail_style::eyebrow(kind, ink, compact)
                    .id("public-music-kind")
                    .accessibility_id("public-music-kind")
                    .role(Role::Label)
                    .aria_label(kind),
            )
            .child(
                hero.title(heading("public-music-title", hit.title.clone()), &hit.title)
                    .text_color(ink.primary)
                    .tooltip(guise::tooltip(hit.title.clone())),
            )
            .when(credited, |body| body.child(credits))
            .when(!facts.is_empty(), |body| {
                body.child(detail_style::catalog_fact(
                    "public-music-credits",
                    facts,
                    ink,
                    compact,
                ))
            });
        let watch = self.watch_card_controls(
            &hit.link,
            &hit.title,
            self.music.native_page.details_open,
            cx,
        );
        let mut can_find = hit.link.kind == ObjectKind::Track;
        let request = original(hit).and_then(|mut request| {
            if hit.link.kind == ObjectKind::Album
                && let Some(page) = detail.filter(|page| !page.partial)
            {
                let tracks = page
                    .related
                    .iter()
                    .filter(|row| row.link.kind == ObjectKind::Track);
                let count = tracks.clone().count();
                if count > 0 && tracks.clone().all(|row| row.disc_track.is_some()) {
                    request = request.with_track_count(count);
                    for row in tracks {
                        super::bind_public_identity(&mut request, row, row.disc_track)?;
                    }
                    can_find = true;
                }
            }
            Some(request)
        });
        {
            let play = request
                .clone()
                .filter(|_| can_find && super::has_lookup_artist(hit))
                .map(|request| super::find_and_play("public-music-listen", hit, request, cx));
            let unavailable =
                hit.link.kind == ObjectKind::Track && detail.is_some() && play.is_none();
            let download = request.filter(|_| self.music.native_page.details_open);
            let download = download.map(|request| {
                let glass = self.glass_controls(cx);
                let download_button = ControlVariant::SecondaryButton.text_button(
                    Button::new("public-music-download", crate::tr!("acq.public-download"))
                        .accessible_name(crate::trf!(
                            "acq.download-named",
                            name = hit.title.clone()
                        ))
                        .variant(Variant::Default)
                        .size(Size::Xs),
                    glass,
                );
                download_button
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if request.is_artist() {
                            let albums: Vec<CatalogHit> = view
                                .music
                                .public_detail
                                .as_ref()
                                .and_then(|result| result.as_ref().ok())
                                .map(|detail| {
                                    detail
                                        .related
                                        .iter()
                                        .filter(|row| row.link.kind == ObjectKind::Album)
                                        .cloned()
                                        .collect()
                                })
                                .unwrap_or_default();
                            if !albums.is_empty() {
                                let artist = request.title().to_owned();
                                let targets = albums
                                    .iter()
                                    .filter_map(|album| {
                                        Some((album.link.url.clone(), super::original(album)?))
                                    })
                                    .collect();
                                let tracks: Vec<crate::playlist::PlaylistTrack> = albums
                                    .into_iter()
                                    .map(|album| crate::playlist::PlaylistTrack {
                                        id: album.link.url.clone(),
                                        title: album.title.clone(),
                                        artist: artist.clone(),
                                        artists: Vec::new(),
                                        artist_credits: Vec::new(),
                                        album: Some(album.title),
                                        album_ref: None,
                                        artwork: album.artwork,
                                        added: None,
                                        duration: None,
                                        media: None,
                                    })
                                    .collect();
                                view.open_album_bulk_acquisition(
                                    request.title().to_owned(),
                                    tracks,
                                    targets,
                                    window,
                                    cx,
                                );
                                return;
                            }
                        }
                        view.open_original_acquisition(request.clone(), window, cx);
                    }))
                    .into_any_element()
            });
            body = body.child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(tokens::space::SM))
                    .when(unavailable, |actions| {
                        actions.child(detail_style::catalog_fact(
                            "public-music-availability",
                            crate::tr!("catalog.audio-unavailable").to_owned(),
                            ink,
                            compact,
                        ))
                    })
                    .children(watch)
                    .children(play)
                    .children(download)
                    .child(
                        Button::new("public-music-details", crate::tr!("playlist.details"))
                            .variant(if self.music.native_page.details_open {
                                Variant::Default
                            } else {
                                Variant::Subtle
                            })
                            .size(Size::Xs)
                            .on_click(cx.listener(|view, _, _, cx| {
                                let state = &mut view.music.native_page;
                                state.details_open = !state.details_open;
                                cx.notify();
                            })),
                    ),
            );
        }
        let identity = hit
            .canonical
            .as_ref()
            .map_or(hit.link.url.as_str(), |id| id.as_str());
        hero.frame(
            HeroArtwork {
                image: hit.artwork.as_deref(),
                banner: (hit.link.kind == ObjectKind::Artist)
                    .then_some(hit.artwork.as_deref())
                    .flatten(),
                fallback: Seed::scene(hit.link.kind.path(), &[identity]),
                scale: 1.,
            },
            body,
            None,
            high_contrast,
            self.music_hero_motion(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{ReleaseKind, public_link},
        music::library::native_watch::WatchKind,
    };

    #[test]
    fn public_one_track_release_uses_only_declared_kind_and_date_precision() {
        let link = WatchKind::ReleaseGroup
            .link("c849e938-fd57-4f82-9140-56a611978792")
            .unwrap();
        let mut hit = CatalogHit::new(link.clone(), "Fixture".into());
        hit.tracklist.push("Only track".into());
        hit.year = Some(2021);
        hit.edition = Some("2021-08 · CD".into());
        hit.release_date = Some("2021-08".into());
        assert_eq!(
            public_kind_label(&link, Some(&hit)),
            crate::tr!("catalog.release")
        );
        assert_eq!(release_facts(&hit), "2021-08 · CD");
        hit.release_kind = Some(ReleaseKind::Single);
        assert_eq!(
            public_kind_label(&link, Some(&hit)),
            crate::tr!("catalog.single")
        );
        hit.edition = Some("single · 2021-08 · CD".into());
        assert_eq!(release_facts(&hit), "2021-08 · CD");
        hit.release_date = None;
        hit.edition = Some("2021 · SINGLE".into());
        assert_eq!(release_facts(&hit), "2021");
        let other = WatchKind::Edition.link(&link.id).unwrap();
        assert_eq!(
            public_kind_label(&other, Some(&hit)),
            crate::tr!("catalog.release")
        );
    }

    #[test]
    fn exact_audio_lookup_requires_a_named_lead_artist() {
        let link = public_link("https://www.deezer.com/track/1").unwrap();
        let mut hit = CatalogHit::new(link, "Fixture".into());
        assert!(!super::super::has_lookup_artist(&hit));
        hit.artists.push(" ".into());
        assert!(!super::super::has_lookup_artist(&hit));
        hit.artists[0] = "Artist".into();
        assert!(super::super::has_lookup_artist(&hit));
    }

    #[test]
    fn byline_navigates_only_unique_typed_edges_in_the_displayed_record() {
        let primary = WatchKind::Edition
            .link("c849e938-fd57-4f82-9140-56a611978792")
            .unwrap();
        let author = WatchKind::Artist
            .link("c849e938-fd57-4f82-9140-56a611978794")
            .unwrap();
        let other = WatchKind::Artist
            .link("c849e938-fd57-4f82-9140-56a611978796")
            .unwrap();
        let named = |link| CatalogHit::new(link, "Twin".into());
        let mut detail = CatalogDetail {
            item: CatalogHit::new(primary, "Release".into()),
            related: vec![
                named(author.clone()),
                named(public_link("https://www.deezer.com/artist/1").unwrap()),
            ],
            partial: false,
        };
        assert_eq!(
            credit_target(&detail, ObjectKind::Artist, "Twin")
                .unwrap()
                .link,
            author
        );
        detail.related.push(named(other));
        assert!(credit_target(&detail, ObjectKind::Artist, "Twin").is_none());
        assert!(credit_target(&detail, ObjectKind::Album, "Twin").is_none());
    }
}
