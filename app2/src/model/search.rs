use icu_normalizer::{ComposingNormalizer, DecomposingNormalizer};

const MAX_TERMS: usize = 8;
const MAX_TERM_CHARS: usize = 64;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SearchTerm {
    normalized: String,
    variants: Vec<String>,
}

impl SearchTerm {
    pub(crate) fn variants(&self) -> impl Iterator<Item = &str> {
        self.variants.iter().map(String::as_str)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SearchQuery {
    key: String,
    terms: Vec<SearchTerm>,
}

impl SearchQuery {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let words = folded_words(value);
        if words.is_empty() {
            return None;
        }
        let mut terms = Vec::new();
        for word in words.into_iter().take(MAX_TERMS) {
            let word: String = word.chars().take(MAX_TERM_CHARS).collect();
            if word.is_empty() {
                continue;
            }
            let latin = transliterate(&word);
            let mut variants = vec![word.clone()];
            if latin != word && !latin.is_empty() {
                variants.push(latin);
            }
            terms.push(SearchTerm {
                normalized: word,
                variants,
            });
        }
        (!terms.is_empty()).then(|| Self {
            key: terms
                .iter()
                .map(|term| transliterate(&term.normalized))
                .collect::<Vec<_>>()
                .join(" "),
            terms,
        })
    }

    pub(crate) fn key(&self) -> &str {
        &self.key
    }

    pub(crate) fn terms(&self) -> impl Iterator<Item = &SearchTerm> {
        self.terms.iter()
    }

    pub(crate) fn matches_index(&self, index: &str) -> bool {
        let tokens: Vec<&str> = index.split_whitespace().collect();
        self.terms.iter().all(|term| {
            term.variants
                .iter()
                .any(|variant| tokens.iter().any(|token| token.starts_with(variant)))
        })
    }

    pub(crate) fn fts_expression(&self) -> String {
        self.terms
            .iter()
            .map(|term| {
                let variants = term
                    .variants
                    .iter()
                    .map(|variant| format!("\"{variant}\"*"))
                    .collect::<Vec<_>>()
                    .join(" OR ");
                format!("({variants})")
            })
            .collect::<Vec<_>>()
            .join(" AND ")
    }

    pub(crate) fn fuzzy_score(&self, value: &str) -> Option<usize> {
        let index = index_text(value);
        let tokens: Vec<&str> = index.split_whitespace().collect();
        if tokens.is_empty() {
            return None;
        }
        let mut total = 0_usize;
        for term in &self.terms {
            let length = term.normalized.chars().count();
            if length < 4 {
                return None;
            }
            let limit = if length < 7 { 1 } else { 2 };
            let latin = transliterate(&term.normalized);
            let best = tokens
                .iter()
                .map(|token| {
                    let direct = if token.starts_with(&term.normalized) {
                        0
                    } else {
                        damerau_levenshtein(&term.normalized, token)
                    };
                    if latin == term.normalized {
                        direct
                    } else {
                        let cross = if token.starts_with(&latin) {
                            0
                        } else {
                            damerau_levenshtein(&latin, token)
                        };
                        direct.min(cross)
                    }
                })
                .min()?;
            if best > limit {
                return None;
            }
            total = total.saturating_add(best);
        }
        Some(total)
    }
}

pub(crate) fn normalized_search(value: &str) -> String {
    index_text(value)
}

pub(crate) fn index_text(value: &str) -> String {
    let mut result = String::new();
    for word in folded_words(value) {
        if !result.is_empty() {
            result.push(' ');
        }
        result.push_str(&word);
        let latin = transliterate(&word);
        if latin != word && !latin.is_empty() {
            result.push(' ');
            result.push_str(&latin);
        }
    }
    result
}

pub(crate) fn transliterate(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    for character in value.chars() {
        match character.to_ascii_lowercase() {
            'а' => result.push('a'),
            'б' => result.push('b'),
            'в' => result.push('v'),
            'г' => result.push('g'),
            'д' => result.push('d'),
            'е' | 'ё' | 'э' => result.push('e'),
            'ж' => result.push_str("zh"),
            'з' => result.push('z'),
            'и' | 'і' | 'ї' | 'й' => result.push('i'),
            'к' => result.push('k'),
            'л' => result.push('l'),
            'м' => result.push('m'),
            'н' => result.push('n'),
            'о' => result.push('o'),
            'п' => result.push('p'),
            'р' => result.push('r'),
            'с' => result.push('s'),
            'т' => result.push('t'),
            'у' => result.push('u'),
            'ф' => result.push('f'),
            'х' => result.push_str("kh"),
            'ц' => result.push_str("ts"),
            'ч' => result.push_str("ch"),
            'ш' => result.push_str("sh"),
            'щ' => result.push_str("shch"),
            'ъ' | 'ь' => {}
            'ы' => result.push('y'),
            'ю' => result.push_str("yu"),
            'я' => result.push_str("ya"),
            'є' => result.push_str("ye"),
            'ґ' => result.push('g'),
            'ђ' => result.push_str("dj"),
            'ј' => result.push('j'),
            'љ' => result.push_str("lj"),
            'њ' => result.push_str("nj"),
            'ћ' => result.push('c'),
            'џ' => result.push_str("dz"),
            character => result.push(character),
        }
    }
    result
}

pub(crate) fn damerau_levenshtein(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    if left.is_empty() {
        return right.len();
    }
    if right.is_empty() {
        return left.len();
    }
    let mut rows = vec![vec![0_usize; right.len() + 1]; left.len() + 1];
    for (index, row) in rows.iter_mut().enumerate() {
        row[0] = index;
    }
    for (index, cell) in rows[0].iter_mut().enumerate() {
        *cell = index;
    }
    for i in 1..=left.len() {
        for j in 1..=right.len() {
            let cost = usize::from(left[i - 1] != right[j - 1]);
            let mut distance = (rows[i - 1][j] + 1)
                .min(rows[i][j - 1] + 1)
                .min(rows[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && left[i - 1] == right[j - 2] && left[i - 2] == right[j - 1] {
                distance = distance.min(rows[i - 2][j - 2] + 1);
            }
            rows[i][j] = distance;
        }
    }
    rows[left.len()][right.len()]
}

fn folded_words(value: &str) -> Vec<String> {
    let composed = ComposingNormalizer::new_nfkc().normalize(value);
    let decomposed = DecomposingNormalizer::new_nfd().normalize(&composed);
    let mut words = Vec::new();
    let mut current = String::new();
    for character in decomposed.chars() {
        if is_combining(character) {
            continue;
        }
        for character in character.to_lowercase() {
            let character = fold_character(character);
            if character.is_alphanumeric() {
                current.push(character);
            } else if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

fn is_combining(character: char) -> bool {
    matches!(
        character as u32,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F
    )
}

fn fold_character(character: char) -> char {
    match character {
        'ё' => 'е',
        'ї' => 'і',
        'ø' => 'o',
        'ł' => 'l',
        'đ' | 'ð' => 'd',
        'þ' => 't',
        'æ' => 'a',
        'œ' => 'o',
        'ß' => 's',
        'ı' => 'i',
        'ħ' => 'h',
        'ŋ' => 'n',
        'ŧ' => 't',
        character => character,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_case_diacritics_width_and_russian_yo() {
        assert_eq!(index_text("Ёлка"), "елка elka");
        assert_eq!(index_text("Ｔｈｅ　Ｐｈｏｅｎｉｘ"), "the phoenix");
        assert_eq!(index_text("Cafe\u{0301}"), "cafe");
        assert_eq!(index_text("Motörhead"), "motorhead");
    }

    #[test]
    fn matches_across_cyrillic_and_latin_spelling() {
        let query = SearchQuery::parse("радио").unwrap();
        assert!(query.matches_index(&index_text("Radio")));
        let query = SearchQuery::parse("radio").unwrap();
        assert!(query.matches_index(&index_text("Радио")));
        let query = SearchQuery::parse("елка").unwrap();
        assert!(query.matches_index(&index_text("Ёлка")));
    }

    #[test]
    fn fts_expression_keeps_every_transliteration_variant() {
        let query = SearchQuery::parse("Ёлка").unwrap();
        assert_eq!(query.fts_expression(), "(\"елка\"* OR \"elka\"*)");
    }

    #[test]
    fn fuzzy_matching_accepts_one_transposition_and_rejects_distant_words() {
        let query = SearchQuery::parse("radoi").unwrap();
        assert_eq!(query.fuzzy_score("radio head"), Some(1));
        assert_eq!(query.fuzzy_score("remix"), None);
        assert_eq!(damerau_levenshtein("радио", "радио"), 0);
        assert_eq!(damerau_levenshtein("радио", "радиоо"), 1);
    }

    #[test]
    fn cache_key_is_stable_for_equivalent_spelling() {
        assert_eq!(
            SearchQuery::parse("Ёлка").unwrap().key(),
            SearchQuery::parse("елка").unwrap().key()
        );
        assert_eq!(
            SearchQuery::parse("Ёлка").unwrap().key(),
            SearchQuery::parse("elka").unwrap().key()
        );
    }

    #[test]
    fn ukrainian_i_and_query_limits_are_applied() {
        assert_eq!(index_text("Їжак"), "іжак izhak");
        let query = SearchQuery::parse("a b c d e f g h i j").unwrap();
        assert_eq!(query.terms().count(), 8);
        let long = SearchQuery::parse(&"x".repeat(80)).unwrap();
        assert_eq!(
            long.terms()
                .next()
                .unwrap()
                .variants()
                .next()
                .unwrap()
                .chars()
                .count(),
            64
        );
    }

    #[test]
    fn fuzzy_matching_accepts_latin_transliteration_of_cyrillic_text() {
        let query = SearchQuery::parse("elkaa").unwrap();
        assert_eq!(query.fuzzy_score("Ёлка"), Some(1));
        let query = SearchQuery::parse("елкаа").unwrap();
        assert_eq!(query.fuzzy_score("elka"), Some(1));
    }
}
