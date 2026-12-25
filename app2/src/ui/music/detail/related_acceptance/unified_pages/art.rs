use std::{
    fs,
    io::{self, Cursor},
    path::Path,
    time::{Duration, Instant},
};

use gpui::{AnyWindowHandle, AsyncApp, WindowHandle};
use image::{Rgb, RgbImage};

use super::super::unified_artist::snapshot;
use crate::ui::MainView;

pub(super) const COVER: &str = "https://i.scdn.co/image/unified-pages-geometry-fixture";
const INK: [u8; 3] = [11, 249, 91];

pub(super) fn seed(profile: &Path) -> gpui::Result<()> {
    let mut record = Cursor::new(vec![2]);
    record.set_position(1);
    RgbImage::from_pixel(320, 320, Rgb(INK)).write_to(&mut record, image::ImageFormat::Png)?;
    let path = profile.join("shape.cover");
    fs::write(&path, record.into_inner())?;
    MainView::seed_artist_artwork_for_capture(profile, COVER, &path)?;
    Ok(())
}

pub(super) async fn visible(window: WindowHandle<MainView>, cx: &mut AsyncApp) -> gpui::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        snapshot(window, cx)?;
        let decoded = window.update(cx, |v, _, cx| {
            v.artist_artwork_decoded_for_capture(COVER, cx)
        })?;
        if decoded {
            let found = AnyWindowHandle::from(window).update(
                cx,
                |_, win, cx| -> gpui::Result<bool> {
                    win.draw(cx).clear(cx);
                    let frame = win.render_to_image()?;
                    Ok(frame
                        .pixels()
                        .filter(|p| matches([p[0], p[1], p[2]]))
                        .take(1601)
                        .count()
                        == 1601)
                },
            )??;
            if found {
                return Ok(());
            }
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other("fixture sleeve not visible").into());
        }
        cx.background_executor()
            .timer(Duration::from_millis(32))
            .await;
    }
}

fn matches(color: [u8; 3]) -> bool {
    color
        .into_iter()
        .zip(INK)
        .all(|(value, target)| value.abs_diff(target) <= 7)
}

pub(super) fn check(frame: &Path, round: bool) -> gpui::Result<[u32; 2]> {
    let frame = image::open(frame)?.to_rgb8();
    super::mask::measure(frame.width(), frame.height(), round, |x, y| {
        matches(frame.get_pixel(x, y).0)
    })
    .map_err(|why| io::Error::other(why).into())
}
