use gpui::{Context, Render, TestAppContext};

use super::*;

#[cfg(all(windows, feature = "capture"))]
mod native;

const LOGO: &str = "mediadeka.svg";

struct SizedMark(f32);

impl Render for SizedMark {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        mark(LOGO, px(self.0))
    }
}

#[test]
fn retains_the_rounded_physical_size_until_the_raster_limit() {
    for (scale, expected) in [(1., 55), (1.5, 83), (2., 110), (2.25, 124), (5., 275)] {
        assert_eq!(mark_raster_side(px(55.), scale), expected);
    }
    assert_eq!(mark_raster_side(px(180.), 2.), MAX_MARK_RASTER_EDGE);
    assert_eq!(mark_raster_side(px(0.), 1.), 1);
}

#[test]
fn evicting_resized_marks_repaints_other_windows_with_fresh_atlas_tiles() {
    let mut cx = TestAppContext::single();
    let unchanged = cx.add_window(|_, _| SizedMark(16.));
    let resizing = cx.add_window(|_, _| SizedMark(16.));
    cx.run_until_parked();
    let first = unchanged
        .update(&mut cx, |view, window, cx| {
            let key = (LOGO, mark_raster_side(px(view.0), window.scale_factor()));
            let image = cx.global::<MarkCache>().0[&key].clone();
            assert!(window.has_image_atlas_entry(&image));
            image
        })
        .unwrap();

    for offset in 1..=MARK_CACHE_ENTRIES {
        resizing
            .update(&mut cx, |view, _, cx| {
                view.0 = 16. + offset as f32;
                cx.notify();
            })
            .unwrap();
        cx.run_until_parked();
    }
    unchanged
        .update(&mut cx, |view, window, cx| {
            let key = (LOGO, mark_raster_side(px(view.0), window.scale_factor()));
            let cache = &cx.global::<MarkCache>().0;
            let reloaded = cache.get(&key).expect("the unchanged window repainted");
            assert!(cache.len() <= MARK_CACHE_ENTRIES);
            assert!(!Arc::ptr_eq(&first, reloaded));
            assert!(!window.has_image_atlas_entry(&first));
            assert!(window.has_image_atlas_entry(reloaded));
        })
        .unwrap();
}
