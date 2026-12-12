use gpui::{Context, Div, Role, Toggled, div, prelude::*, px};
use guise::{Size, Switch};

use crate::{
    playback::{AudioSource, SoundPreferences},
    ui::{
        MainView,
        components::{
            Activate, button,
            glass_control::{Material, Tone},
            heading,
        },
        design_system::controls::switch_color,
        fluid_glass::tokens::{radius, size, space, text},
    },
};

use super::{option, presentation};

impl MainView {
    pub(super) fn playback_policy_settings(
        &self,
        preferences: &SoundPreferences,
        enabled: bool,
        glass: Material,
        cx: &Context<Self>,
    ) -> Div {
        let options = &preferences.playback;
        let prefetch_label = crate::tr!("settings.playback-prefetch");
        let order_label = crate::tr!("settings.playback-source-order");
        let fallback_label = crate::tr!("settings.playback-fallback");
        let fallback_description = crate::tr!("settings.playback-fallback-description");
        let fallback = button("settings-playback-fallback", fallback_label, 1_105)
            .role(Role::Switch)
            .tab_stop(enabled)
            .aria_toggled(Toggled::from(options.fallback))
            .aria_description(fallback_description)
            .min_h(px(size::SM))
            .gap(px(space::SM))
            .px(px(space::XS))
            .rounded(px(radius::CONTROL))
            .text_size(px(text::METADATA))
            .child(fallback_label)
            .child(
                Switch::new("settings-playback-fallback-switch")
                    .size(Size::Sm)
                    .color(switch_color(glass))
                    .checked(options.fallback)
                    .disabled(!enabled),
            )
            .when(enabled, |switch| {
                switch.on_activate(cx.listener(|view, _, _, cx| {
                    if let Some(mut preferences) = view.sound_settings.preferences.clone() {
                        preferences.playback.fallback = !preferences.playback.fallback;
                        view.save_sound_settings(preferences, cx);
                    }
                }))
            });
        presentation::stack()
            .child(heading(prefetch_label, 18.))
            .child(
                div()
                    .id("sound-playback-prefetch")
                    .accessibility_id("sound-playback-prefetch")
                    .role(Role::Group)
                    .aria_label(prefetch_label)
                    .flex()
                    .flex_wrap()
                    .gap(px(space::XS))
                    .children([0_u8, 1, 2].into_iter().map(|count| {
                        let label = match count {
                            0 => crate::tr!("settings.off-short"),
                            1 => crate::tr!("settings.playback-prefetch-one"),
                            _ => crate::tr!("settings.playback-prefetch-two"),
                        };
                        option(
                            glass,
                            format!("settings-playback-prefetch-{count}"),
                            label,
                            1_105,
                            Some(options.prefetch_count == count),
                            enabled,
                        )
                        .when(enabled, |item| {
                            item.on_activate(cx.listener(move |view, _, _, cx| {
                                if let Some(mut preferences) =
                                    view.sound_settings.preferences.clone()
                                {
                                    preferences.playback.prefetch_count = count;
                                    view.save_sound_settings(preferences, cx);
                                }
                            }))
                        })
                    })),
            )
            .child(heading(order_label, 18.))
            .child(
                div()
                    .id("sound-playback-source-order")
                    .accessibility_id("sound-playback-source-order")
                    .role(Role::Group)
                    .aria_label(order_label)
                    .flex()
                    .flex_col()
                    .gap(px(space::XS))
                    .children(
                        options
                            .order
                            .iter()
                            .copied()
                            .enumerate()
                            .map(|(index, source)| {
                                let (id, label) = match source {
                                    AudioSource::Local => ("local", crate::tr!("sound.local-file")),
                                    AudioSource::Torrent => {
                                        ("torrent", crate::tr!("settings.playback-source-torrent"))
                                    }
                                    AudioSource::Provider(provider) => {
                                        (provider.as_str(), provider.display_name())
                                    }
                                };
                                presentation::control_row()
                                    .child(
                                        div().min_w_0().text_size(px(text::METADATA)).child(label),
                                    )
                                    .child(presentation::row_actions().children(
                                        [(-1, "up"), (1, "down")].map(|(step, direction)| {
                                            let enabled = enabled
                                                && index.checked_add_signed(step).is_some_and(
                                                    |target| target < options.order.len(),
                                                );
                                            let (text, accessible) = if step < 0 {
                                                (
                                                    crate::tr!("settings.playback-move-up"),
                                                    crate::trf!(
                                                        "settings.playback-move-source-up",
                                                        source = label
                                                    ),
                                                )
                                            } else {
                                                (
                                                    crate::tr!("settings.playback-move-down"),
                                                    crate::trf!(
                                                        "settings.playback-move-source-down",
                                                        source = label
                                                    ),
                                                )
                                            };
                                            let id =
                                                format!("settings-playback-order-{id}-{direction}");
                                            option(glass, id, text, 1_105, None, enabled)
                                                .aria_label(accessible.clone())
                                                .tooltip(guise::tooltip(accessible))
                                                .when(enabled, |item| {
                                                    item.on_activate(cx.listener(
                                                        move |view, _, _, cx| {
                                                            view.move_playback_source(
                                                                source, step, cx,
                                                            );
                                                        },
                                                    ))
                                                })
                                        }),
                                    ))
                            }),
                    ),
            )
            .child(div().child(glass.paint_enabled(fallback, Tone::Quiet, enabled)))
            .child(presentation::note(fallback_description, cx))
    }
    fn move_playback_source(&mut self, source: AudioSource, step: isize, cx: &mut Context<Self>) {
        if let Some(mut preferences) = self.sound_settings.preferences.clone()
            && move_source(&mut preferences.playback.order, source, step)
        {
            self.save_sound_settings(preferences, cx);
        }
    }
}

fn move_source(order: &mut [AudioSource], source: AudioSource, step: isize) -> bool {
    let Some(index) = order.iter().position(|candidate| *candidate == source) else {
        return false;
    };
    let Some(target) = index
        .checked_add_signed(step)
        .filter(|target| *target < order.len())
    else {
        return false;
    };
    order.swap(index, target);
    true
}

#[cfg(test)]
mod tests {
    use crate::providers::ProviderId;

    use super::{AudioSource, move_source};

    #[test]
    fn move_source_keeps_each_source_once_and_checks_boundaries() {
        let spotify = AudioSource::Provider(ProviderId::Spotify);
        let mut order = [AudioSource::Local, AudioSource::Torrent, spotify];

        assert!(!move_source(&mut order, AudioSource::Local, -1));
        assert!(!move_source(&mut order, spotify, 1));
        assert!(!move_source(
            &mut order,
            AudioSource::Provider(ProviderId::Jellyfin),
            1,
        ));
        assert!(move_source(&mut order, spotify, -1));
        assert_eq!(order, [AudioSource::Local, spotify, AudioSource::Torrent]);
        assert!(move_source(&mut order, spotify, 1));
        assert_eq!(order, [AudioSource::Local, AudioSource::Torrent, spotify]);
    }
}
