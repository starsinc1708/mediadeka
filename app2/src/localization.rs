use std::{
    collections::BTreeMap,
    fmt::{self, Display, Write},
    sync::OnceLock,
};

#[cfg(not(test))]
use std::sync::atomic::{AtomicU8, Ordering};

use serde::{
    Deserialize,
    de::{self, MapAccess, Visitor},
};

mod names;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, serde::Serialize)]
#[repr(u8)]
pub(crate) enum Locale {
    #[default]
    #[serde(rename = "ru")]
    Russian,
    #[serde(rename = "en")]
    English,
}

impl Locale {
    pub(crate) const ALL: [Self; 2] = [Self::Russian, Self::English];

    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::Russian => "ru",
            Self::English => "en",
        }
    }

    pub(crate) fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|locale| locale.code() == code)
    }

    pub(crate) fn cardinal(self, count: u64) -> &'static str {
        match self {
            Self::Russian => match (count % 100, count % 10) {
                (11..=14, _) => "many",
                (_, 1) => "one",
                (_, 2..=4) => "few",
                _ => "many",
            },
            Self::English if count == 1 => "one",
            Self::English => "other",
        }
    }

    pub(crate) fn integer(self, value: u64) -> String {
        self.group_digits(&value.to_string())
    }

    pub(crate) fn decimal(self, value: f64, precision: usize) -> String {
        let rendered = format!("{value:.precision$}");
        if !value.is_finite() {
            return rendered;
        }
        let (integral, fractional) = rendered.split_once('.').unwrap_or((&rendered, ""));
        let (sign, digits) = integral
            .strip_prefix('-')
            .map_or(("", integral), |digits| ("-", digits));
        let mut number = sign.to_owned();
        number.push_str(&self.group_digits(digits));
        if !fractional.is_empty() {
            number.push(match self {
                Self::Russian => ',',
                Self::English => '.',
            });
            number.push_str(fractional);
        }
        number
    }

    fn group_digits(self, digits: &str) -> String {
        let separator = match self {
            Self::Russian => '\u{202f}',
            Self::English => ',',
        };
        let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
        for (index, digit) in digits.bytes().enumerate() {
            if index != 0 && (digits.len() - index).is_multiple_of(3) {
                grouped.push(separator);
            }
            grouped.push(char::from(digit));
        }
        grouped
    }

    fn catalog(self) -> &'static Catalog {
        static RU: OnceLock<Catalog> = OnceLock::new();
        static EN: OnceLock<Catalog> = OnceLock::new();
        let (catalog, json) = match self {
            Self::Russian => (&RU, include_str!("localization/ru.json")),
            Self::English => (&EN, include_str!("localization/en.json")),
        };
        catalog.get_or_init(|| {
            serde_json::from_str(json).expect("invalid embedded translation catalog")
        })
    }
}

struct Catalog(BTreeMap<String, String>);

impl<'de> Deserialize<'de> for Catalog {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct CatalogVisitor;

        impl<'de> Visitor<'de> for CatalogVisitor {
            type Value = Catalog;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("translation keys and messages")
            }

            fn visit_map<M: MapAccess<'de>>(self, mut source: M) -> Result<Catalog, M::Error> {
                let mut messages = BTreeMap::new();
                while let Some((key, message)) = source.next_entry::<String, String>()? {
                    if messages.contains_key(&key) {
                        return Err(de::Error::custom(format_args!(
                            "duplicate translation key: {key}"
                        )));
                    }
                    messages.insert(key, message);
                }
                Ok(Catalog(messages))
            }
        }

        deserializer.deserialize_map(CatalogVisitor)
    }
}

#[cfg(not(test))]
static ACTIVE: AtomicU8 = AtomicU8::new(Locale::Russian as u8);

#[cfg(test)]
thread_local! {
    static ACTIVE: std::cell::Cell<Locale> = const { std::cell::Cell::new(Locale::Russian) };
}

pub(crate) fn active() -> Locale {
    #[cfg(test)]
    {
        ACTIVE.get()
    }
    #[cfg(not(test))]
    {
        Locale::ALL
            .get(usize::from(ACTIVE.load(Ordering::Relaxed)))
            .copied()
            .unwrap_or_default()
    }
}

pub(crate) fn activate(locale: Locale) {
    locale.catalog();
    Locale::Russian.catalog();
    #[cfg(test)]
    ACTIVE.set(locale);
    #[cfg(not(test))]
    ACTIVE.store(locale as u8, Ordering::Relaxed);
}

pub(crate) fn text(key: &'static str) -> &'static str {
    text_for(active(), key)
}

pub(crate) fn base_text(key: &'static str) -> &'static str {
    text_for(Locale::Russian, key)
}

pub(crate) fn text_for(locale: Locale, key: &'static str) -> &'static str {
    lookup(locale, key).unwrap_or(key)
}

fn lookup(locale: Locale, key: &str) -> Option<&'static str> {
    lookup_catalogs(locale.catalog(), Locale::Russian.catalog(), key)
}

fn lookup_catalogs<'a>(selected: &'a Catalog, base: &'a Catalog, key: &str) -> Option<&'a str> {
    selected
        .0
        .get(key)
        .or_else(|| base.0.get(key))
        .map(String::as_str)
}

pub(crate) fn format_for(locale: Locale, key: &str, arguments: &[(&str, &dyn Display)]) -> String {
    let Some(source) = lookup(locale, key) else {
        return key.to_owned();
    };
    format_message(source, arguments)
}

pub(crate) fn format_count(locale: Locale, count: u64, stem: &str) -> String {
    format_count_from_catalogs(
        locale,
        locale.catalog(),
        Locale::Russian.catalog(),
        count,
        stem,
    )
}

fn format_count_from_catalogs(
    locale: Locale,
    selected: &Catalog,
    base: &Catalog,
    count: u64,
    stem: &str,
) -> String {
    let key = format!("{stem}.{}", locale.cardinal(count));
    let source = selected.0.get(&key).or_else(|| {
        let base_key = format!("{stem}.{}", Locale::Russian.cardinal(count));
        base.0.get(&base_key)
    });
    let number = locale.integer(count);
    source.map_or_else(
        || key,
        |source| format_message(source, &[("number", &number)]),
    )
}

fn format_message(source: &str, arguments: &[(&str, &dyn Display)]) -> String {
    let mut output = String::with_capacity(source.len());
    let result = visit_template(source, |part| match part {
        Part::Text(text) => {
            output.push_str(text);
            Ok(())
        }
        Part::Argument(name) => {
            let (_, value) = arguments
                .iter()
                .find(|(argument, _)| *argument == name)
                .ok_or(())?;
            write!(output, "{value}").map_err(|_| ())
        }
    });
    if result.is_ok() {
        output
    } else {
        source.to_owned()
    }
}

enum Part<'a> {
    Text(&'a str),
    Argument(&'a str),
}

fn visit_template<'a>(
    mut source: &'a str,
    mut emit: impl FnMut(Part<'a>) -> Result<(), ()>,
) -> Result<(), ()> {
    while let Some(start) = source.find(['{', '}']) {
        emit(Part::Text(&source[..start]))?;
        source = &source[start..];
        if source.starts_with("{{") || source.starts_with("}}") {
            emit(Part::Text(&source[..1]))?;
            source = &source[2..];
            continue;
        }
        let argument = source
            .strip_prefix('{')
            .and_then(|part| part.split_once('}'))
            .ok_or(())?;
        let (name, rest) = argument;
        if name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return Err(());
        }
        emit(Part::Argument(name))?;
        source = rest;
    }
    emit(Part::Text(source))
}

#[macro_export]
macro_rules! tr {
    ($key:literal) => {
        $crate::localization::text($key)
    };
}

#[macro_export]
macro_rules! trf {
    ($key:literal $(, $name:ident $(= $argument:expr)? )* $(,)?) => {
        $crate::localization::format_for(
            $crate::localization::active(),
            $key,
            &[$((stringify!($name), &$crate::trf!(@value $name $(= $argument)?))),*],
        )
    };
    (@value $name:ident) => { $name };
    (@value $name:ident = $argument:expr) => { $argument };
}

#[cfg(test)]
mod tests;
