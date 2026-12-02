use std::{fs, io, path::PathBuf};

use gpui::{
    AnyWindowHandle, Bounds, Context, IntoElement, Render, Role, Window, WindowBounds,
    WindowOptions, div, prelude::*, px, rgb, size,
};
use serde_json::json;

use super::sound::{accessibility, activate_accessibility};

const IDS: [&str; 2] = ["capture-first", "capture-second"];
const LABEL: &str = "Play";

struct Provenance;

impl Render for Provenance {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .gap(px(16.))
            .p(px(16.))
            .children(IDS.into_iter().map(|id| {
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(LABEL)
                    .size(px(64.))
                    .bg(rgb(0x356234))
            }))
    }
}

pub(super) fn run(output: PathBuf) -> gpui::Result<()> {
    if cfg!(debug_assertions) {
        return Err(io::Error::other("Для проверки требуется сборка release.").into());
    }
    fs::create_dir_all(&output)?;
    mediadeka::application().run(move |cx| {
        let bounds = Bounds::centered(None, size(px(400.), px(240.)), cx);
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    show: true,
                    focus: true,
                    ..Default::default()
                },
                |_, cx| cx.new(|_| Provenance),
            )
            .unwrap_or_else(|error| super::fail(error));
        cx.activate(true);
        cx.spawn(async move |cx| {
            let raw = AnyWindowHandle::from(window);
            let result = (|| -> gpui::Result<()> {
                activate_accessibility(raw, cx)?;
                raw.update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
                let tree = accessibility(raw, &output.join("tree.json"), cx)?;
                let nodes = tree["nodes"]
                    .as_object()
                    .ok_or_else(|| io::Error::other("Нет узлов в дереве UIA."))?;
                let mut ids = nodes
                    .values()
                    .filter(|node| node["aria"]["label"] == LABEL)
                    .map(|node| {
                        if node.get("view").is_some() || node.get("source_location").is_some() {
                            return Err(io::Error::other("Release добавил debug-provenance узла."));
                        }
                        node["element_id"].as_str().ok_or_else(|| {
                            io::Error::other("Нет element_id у одноимённых элементов.")
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                ids.sort_unstable();
                let expected = IDS.map(|id| format!("Name({id:?})"));
                if !ids.iter().copied().eq(expected.iter().map(String::as_str)) {
                    return Err(io::Error::other("Идентификаторы кнопок не различаются.").into());
                }
                let evidence = json!({"pid": std::process::id(), "ids": ids, "label": LABEL});
                fs::write(
                    output.join("release-a11y-provenance.json"),
                    serde_json::to_vec_pretty(&evidence)?,
                )?;
                println!("{evidence}");
                Ok(())
            })();
            let _ = raw.update(cx, |_, window, _| window.remove_window());
            if let Err(error) = result {
                super::fail(error);
            }
        })
        .detach();
    });
    Ok(())
}
