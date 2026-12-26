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
        .filter(|value| !value.is_empty() && Some(*value) != repeated)
        .into_iter()
        .flat_map(|value| value.split(" · "))
        .filter(|value| Some(*value) != date)
        .map(str::to_owned);
    shown_date
        .into_iter()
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
        let facts = release_facts(hit);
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
            })
            .child(self.public_origins(hit, usize::MAX, cx));
        let watch = self.watch_card_controls(&hit.link, &hit.title, cx);
        let request = original(hit);
        if watch.is_some() || request.is_some() {
            let play = request.clone().and_then(|request| {
                let request = match hit.link.kind {
                    ObjectKind::Track => request,
                    ObjectKind::Album => {
                        let page = detail.filter(|page| !page.partial)?;
                        let count = page
                            .related
                            .iter()
                            .filter(|row| {
                                row.link.kind == ObjectKind::Track && row.disc_track.is_some()
                            })
                            .count();
                        if count == 0
                            || page.related.iter().any(|row| {
                                row.link.kind == ObjectKind::Track && row.disc_track.is_none()
                            })
                        {
                            return None;
                        }
                        let mut request = request.with_track_count(count);
                        for row in page
                            .related
                            .iter()
                            .filter(|row| row.link.kind == ObjectKind::Track)
                        {
                            super::bind_public_identity(&mut request, row, row.disc_track)?;
                        }
                        request
                    }
                    _ => return None,
                };
                Some(
                    Button::new("public-music-listen", crate::tr!("action.listen"))
                        .accessible_name(crate::trf!("acq.listen-named", name = hit.title.clone()))
                        .variant(Variant::Default)
                        .size(Size::Xs)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.listen_original(request.clone(), window, cx)
                        })),
                )
            });
            let download = request.map(|request| {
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
                    .children(watch)
                    .children(play)
                    .children(download),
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
        let other = WatchKind::Edition.link(&link.id).unwrap();
        assert_eq!(
            public_kind_label(&other, Some(&hit)),
            crate::tr!("catalog.release")
        );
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
