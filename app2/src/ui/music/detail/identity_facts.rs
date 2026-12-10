use gpui::{Div, FontWeight, Role, div, prelude::*, px};

use crate::{
    music::{ScopedPage, identity::{IdentityProvenance, IdentityScheme, page_identity_evidence}},
    tr, trf,
    ui::fluid_glass::tokens::{space, text},
};

use super::detail_style::Ink;

pub(super) fn section(data: &ScopedPage, ink: Ink) -> Option<Div> {
    let evidence = page_identity_evidence(data.page.as_ref(), data.profile.as_deref());
    let mut rows = evidence.iter().filter_map(|entry| {
        let label = match entry.scheme {
            IdentityScheme::ArtistMbid => tr!("catalog.identity-artist-mbid"),
            IdentityScheme::ReleaseMbid => tr!("catalog.identity-release-mbid"),
            IdentityScheme::Isrc => "ISRC",
            _ => return None,
        };
        let provider = data.page.reference.provider.display_name();
        let provenance = match entry.provenance {
            IdentityProvenance::ProviderField => trf!("catalog.identity-source-field", provider),
            IdentityProvenance::ProviderLink => trf!("catalog.identity-source-link", provider),
            _ => return None,
        };
        Some((label, entry.value.clone(), provenance))
    }).peekable();
    rows.peek()?;
    let multiple_artists = evidence.iter().filter(|entry| entry.scheme == IdentityScheme::ArtistMbid)
        .map(|entry| entry.value.as_str()).collect::<std::collections::BTreeSet<_>>().len() > 1;
    let heading = tr!("catalog.identity-heading");
    Some(div()
        .id("music-object-identity")
        .role(Role::Group)
        .aria_label(heading)
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(space::XS))
        .child(div().text_size(px(text::SECTION_TITLE)).font_weight(FontWeight::SEMIBOLD).child(heading))
        .child(div().text_size(px(text::CAPTION)).text_color(ink.secondary).child(tr!("catalog.identity-evidence-only")))
        .when(multiple_artists, |section| section.child(
            div().id("music-object-identity-conflict").role(Role::Status)
                .text_size(px(text::CAPTION)).text_color(ink.secondary)
                .child(tr!("catalog.identity-multiple-artist-ids")),
        ))
        .children(rows.enumerate().map(|(index, (label, value, provenance))| {
            let accessible = format!("{label}: {value}. {provenance}");
            div().id(("music-object-identity-row", index))
                .role(Role::Group).aria_label(accessible.clone()).tooltip(guise::tooltip(accessible))
                .min_w_0().flex().flex_col().gap(px(space::XS))
                .child(div().min_w_0().truncate().text_size(px(text::BODY)).child(format!("{label}: {value}")))
                .child(div().min_w_0().truncate().text_size(px(text::CAPTION)).text_color(ink.secondary).child(provenance))
        })))
}
