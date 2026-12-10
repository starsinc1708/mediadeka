use std::collections::BTreeSet;

use gpui::{Div, FontWeight, Role, Stateful, div, prelude::*, px};

use crate::{
    music::{
        CATALOG_PAGE_EVIDENCE, ConfirmedLink, ScopedPage,
        identity::{IdentityProvenance, IdentityScheme, page_identity_evidence},
        links::public_link,
    },
    tr, trf,
    ui::fluid_glass::tokens::{space, text},
};

use super::detail_style::Ink;

pub(super) fn section(
    data: &ScopedPage,
    links: &[ConfirmedLink],
    ink: Ink,
) -> Option<Stateful<Div>> {
    let evidence = page_identity_evidence(data.page.as_ref(), data.profile.as_deref());
    let mut rows = evidence
        .iter()
        .filter_map(|entry| {
            let label = match entry.scheme {
                IdentityScheme::ArtistMbid => tr!("catalog.identity-artist-mbid"),
                IdentityScheme::ReleaseMbid => tr!("catalog.identity-release-mbid"),
                IdentityScheme::Isrc => "ISRC",
                _ => return None,
            };
            let provider = data.page.reference.provider.display_name();
            let provenance = match entry.provenance {
                IdentityProvenance::ProviderField => {
                    trf!("catalog.identity-source-field", provider)
                }
                IdentityProvenance::ProviderLink => trf!("catalog.identity-source-link", provider),
                _ => return None,
            };
            Some((label, entry.value.clone(), provenance))
        })
        .peekable();
    let linked = confirmed_evidence(links, ink);
    if rows.peek().is_none() {
        return linked;
    }
    let multiple_artists = evidence
        .iter()
        .filter(|entry| entry.scheme == IdentityScheme::ArtistMbid)
        .map(|entry| entry.value.as_str())
        .collect::<BTreeSet<_>>()
        .len()
        > 1;
    let heading = tr!("catalog.identity-heading");
    Some(
        div()
            .id("music-object-identity")
            .role(Role::Group)
            .aria_label(heading)
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::XS))
            .child(
                div()
                    .text_size(px(text::SECTION_TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(heading),
            )
            .child(
                div()
                    .text_size(px(text::CAPTION))
                    .text_color(ink.secondary)
                    .child(tr!("catalog.identity-evidence-only")),
            )
            .when(multiple_artists, |section| {
                section.child(
                    div()
                        .id("music-object-identity-conflict")
                        .role(Role::Status)
                        .text_size(px(text::CAPTION))
                        .text_color(ink.secondary)
                        .child(tr!("catalog.identity-multiple-artist-ids")),
                )
            })
            .children(rows.enumerate().map(|(index, (label, value, provenance))| {
                let accessible = format!("{label}: {value}. {provenance}");
                div()
                    .id(("music-object-identity-row", index))
                    .role(Role::Group)
                    .aria_label(accessible.clone())
                    .tooltip(guise::tooltip(accessible))
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::XS))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(text::BODY))
                            .child(format!("{label}: {value}")),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(text::CAPTION))
                            .text_color(ink.secondary)
                            .child(provenance),
                    )
            }))
            .children(linked),
    )
}

fn confirmed_evidence(links: &[ConfirmedLink], ink: Ink) -> Option<Stateful<Div>> {
    let mut seen = BTreeSet::new();
    let mut rows = links
        .iter()
        .filter_map(|link| {
            let reason = link.evidence.trim();
            if reason.is_empty()
                || reason == CATALOG_PAGE_EVIDENCE
                || reason.chars().any(char::is_control)
            {
                return None;
            }
            let address = public_link(&link.url)?;
            let reason = evidence_label(reason);
            if address.platform != link.platform
                || address.id != link.id
                || !seen.insert((address.platform, address.id, reason.clone()))
            {
                return None;
            }
            let provider = super::super::source_links::platform_name(&link.platform);
            Some((provider.to_owned(), reason))
        })
        .peekable();
    rows.peek()?;
    let heading = tr!("catalog.identity-confirmed-heading");
    Some(
        div()
            .id("music-object-confirmed-evidence")
            .role(Role::Group)
            .aria_label(heading)
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::XS))
            .child(
                div()
                    .text_size(px(text::SECTION_TITLE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(heading),
            )
            .children(rows.enumerate().map(|(index, (provider, reason))| {
                let description = format!("{provider}: {reason}");
                div()
                    .id(("music-object-confirmed-evidence-row", index))
                    .role(Role::Group)
                    .aria_label(description.clone())
                    .tooltip(guise::tooltip(description))
                    .flex()
                    .min_w_0()
                    .flex_col()
                    .gap(px(space::XS))
                    .child(div().truncate().text_size(px(text::BODY)).child(provider))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(text::CAPTION))
                            .text_color(ink.secondary)
                            .child(reason),
                    )
            })),
    )
}

fn evidence_label(reason: &str) -> String {
    match reason {
        "MusicBrainz Artist ID" => tr!("catalog.identity-artist-mbid").to_owned(),
        "MusicBrainz Release ID" => tr!("catalog.identity-release-mbid").to_owned(),
        "Подтверждённая привязка Mediadeka" => {
            tr!("catalog.identity-confirmed-binding").to_owned()
        }
        "Ссылка в профиле артиста" | "Точная ссылка издания в каталоге" => {
            tr!("catalog.identity-confirmed-link").to_owned()
        }
        "Подтверждённые издания и ID артиста в кредитах" => {
            tr!("catalog.identity-confirmed-credits").to_owned()
        }
        "UPC/EAN и совместимое издание" | "UPC/EAN и треклист" => {
            tr!("catalog.identity-confirmed-barcode").to_owned()
        }
        _ => reason.to_owned(),
    }
}
