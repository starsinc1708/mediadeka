use std::collections::BTreeSet;

use super::*;

fn arguments(message: &str) -> BTreeSet<&str> {
    let mut arguments = BTreeSet::new();
    visit_template(message, |part| {
        if let Part::Argument(name) = part {
            arguments.insert(name);
        }
        Ok(())
    })
    .unwrap_or_else(|()| panic!("malformed translation template: {message}"));
    arguments
}

#[test]
fn catalogs_have_matching_keys_and_template_arguments() {
    let ru = &Locale::Russian.catalog().0;
    let en = &Locale::English.catalog().0;
    let mut differences = Vec::new();
    for (key, message) in ru {
        assert!(!message.trim().is_empty(), "empty Russian message: {key}");
        if let Some(translation) = en.get(key) {
            assert!(
                !translation.trim().is_empty(),
                "empty English message: {key}"
            );
            assert_eq!(arguments(message), arguments(translation), "{key}");
        } else {
            differences.push(format!("missing English key: {key}"));
        }
    }
    differences.extend(
        en.keys()
            .filter(|key| !ru.contains_key(*key))
            .map(|key| format!("missing Russian key: {key}")),
    );
    assert!(differences.is_empty(), "{}", differences.join("\n"));
    assert!(!ru.is_empty());
}

#[test]
fn catalog_rejects_duplicate_keys() {
    assert!(serde_json::from_str::<Catalog>(r#"{"key":"a","key":"b"}"#).is_err());
}

#[test]
fn fallback_uses_base_message_if_locale_lacks_key() {
    let base = Catalog(BTreeMap::from([(
        "known".to_owned(),
        "базовый текст".to_owned(),
    )]));
    let selected = Catalog(BTreeMap::new());
    assert_eq!(
        lookup_catalogs(&selected, &base, "known"),
        Some("базовый текст")
    );
    assert_eq!(text_for(Locale::English, "unknown.test"), "unknown.test");
}

#[test]
fn template_parts_can_be_reordered_and_braces_can_be_escaped() {
    let mut result = Vec::new();
    visit_template("{{{second}}} {first}", |part| {
        result.push(match part {
            Part::Text(value) => value.to_owned(),
            Part::Argument(name) => format!("[{name}]"),
        });
        Ok(())
    })
    .unwrap();
    assert_eq!(result.concat(), "{[second]} [first]");
}

#[test]
fn cardinal_categories_and_grouping_follow_the_selected_language() {
    for (count, ru, en) in [
        (0, "many", "other"),
        (1, "one", "one"),
        (2, "few", "other"),
        (5, "many", "other"),
        (11, "many", "other"),
        (14, "many", "other"),
        (21, "one", "other"),
        (24, "few", "other"),
        (111, "many", "other"),
    ] {
        assert_eq!(Locale::Russian.cardinal(count), ru);
        assert_eq!(Locale::English.cardinal(count), en);
    }
    assert_eq!(
        Locale::Russian.integer(1_234_567),
        "1\u{202f}234\u{202f}567"
    );
    assert_eq!(Locale::English.integer(1_234_567), "1,234,567");
    assert_eq!(Locale::Russian.decimal(-1234.5, 2), "-1\u{202f}234,50");
    assert_eq!(Locale::English.decimal(999.99, 0), "1,000");
    assert_eq!(Locale::English.decimal(-1.25, 2), "-1.25");
}

#[test]
fn fallback_reselects_the_base_plural_form() {
    let base = Catalog(BTreeMap::from([
        ("count.example.one".to_owned(), "{number} трек".to_owned()),
        (
            "count.example.other".to_owned(),
            "{number} треков".to_owned(),
        ),
    ]));
    let selected = Catalog(BTreeMap::new());
    assert_eq!(
        format_count_from_catalogs(Locale::English, &selected, &base, 21, "count.example"),
        "21 трек"
    );
}

#[test]
fn format_macro_accepts_shorthand_named_and_display_values() {
    let number = 42;
    let message = crate::trf!("settings.primary-detail", name = number);
    assert_eq!(message, "42 · основной");
    let title = "Звук";
    let message = crate::trf!("settings.jump-to", title);
    assert_eq!(message, "Перейти к разделу «Звук»");
}

#[test]
fn preexisting_ui_messages_use_the_language_at_render_time() {
    let mut track: crate::model::PlaylistTrack =
        serde_json::from_str(r#"{"id":"placeholder","title":"Трек недоступен","artist":""}"#)
            .unwrap();
    let mut preferences = crate::integrations::Preferences {
        discord_application_id: "abc".into(),
        ..Default::default()
    };
    let validation = preferences.validate().unwrap_err();
    assert_eq!(track.localized_title(), "Трек недоступен");
    assert_eq!(
        validation.message(),
        "Укажите числовой ID приложения Discord."
    );

    activate(Locale::English);
    assert_eq!(track.localized_title(), "Track unavailable");
    assert_eq!(
        validation.message(),
        "Enter a numeric Discord application ID."
    );
    track.artist = "Original artist".into();
    assert_eq!(track.localized_title(), "Трек недоступен");
    activate(Locale::Russian);
}

#[test]
fn literal_translation_calls_resolve_to_base_messages() {
    use std::{fs, path::Path};

    fn untranslated(directory: &Path, base: &Catalog, failures: &mut Vec<String>) {
        for entry in fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                untranslated(&path, base, failures);
                continue;
            }
            if path.extension().and_then(|extension| extension.to_str()) != Some("rs") {
                continue;
            }
            let source = fs::read_to_string(&path).unwrap();
            for name in ["tr!", "trf!", "base_text"] {
                for (offset, _) in source.match_indices(name) {
                    if source[..offset]
                        .chars()
                        .next_back()
                        .is_some_and(|character| character.is_alphanumeric() || character == '_')
                    {
                        continue;
                    }
                    let call = &source[offset + name.len()..];
                    let Some(call) = call.trim_start().strip_prefix('(') else {
                        continue;
                    };
                    let Some((key, _)) = call
                        .trim_start()
                        .strip_prefix('"')
                        .and_then(|rest| rest.split_once('"'))
                    else {
                        continue;
                    };
                    match base.0.get(key) {
                        None => failures.push(format!("{}: missing {key}", path.display())),
                        Some(message) if name != "trf!" && !arguments(message).is_empty() => {
                            failures.push(format!(
                                "{}: {key} takes arguments, use trf!",
                                path.display()
                            ));
                        }
                        Some(_) => (),
                    }
                }
            }
        }
    }

    let mut failures = Vec::new();
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    untranslated(&app, Locale::Russian.catalog(), &mut failures);
    failures.sort();
    failures.dedup();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
