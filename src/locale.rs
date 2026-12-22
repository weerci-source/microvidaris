//! Localize public message keys at the presentation boundary.

use crate::error::ErrorDetails;
use std::{collections::BTreeMap, sync::LazyLock};

type Dictionary = BTreeMap<String, String>;

static ENGLISH: LazyLock<Dictionary> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../locales/en.json")).expect("valid English language file")
});
static RUSSIAN: LazyLock<Dictionary> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../locales/ru.json")).expect("valid Russian language file")
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locale {
    English,
    Russian,
}

impl Locale {
    pub fn from_env() -> Self {
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .filter_map(std::env::var_os)
            .find(|value| !value.is_empty())
            .map_or(Self::English, |value| {
                Self::from_name(&value.to_string_lossy())
            })
    }

    pub fn from_name(name: &str) -> Self {
        let language = name.split(['_', '-', '.', '@']).next().unwrap_or_default();
        if language.eq_ignore_ascii_case("ru") {
            Self::Russian
        } else {
            Self::English
        }
    }

    pub fn translate_error(self, details: &ErrorDetails) -> String {
        self.translate(details.key, &details.args)
    }

    pub fn translate(self, key: &str, args: &[String]) -> String {
        let dictionary = self.dictionary();
        dictionary
            .get(key)
            .and_then(|template| interpolate(template, args))
            .unwrap_or_else(|| {
                dictionary
                    .get("unknown_error")
                    .cloned()
                    .unwrap_or_else(|| "unknown_error".to_owned())
            })
    }

    fn dictionary(self) -> &'static Dictionary {
        match self {
            Self::English => &ENGLISH,
            Self::Russian => &RUSSIAN,
        }
    }
}

fn interpolate(mut template: &str, args: &[String]) -> Option<String> {
    let mut result = String::new();
    let mut required = 0;
    while let Some((before, rest)) = template.split_once('{') {
        let (index, after) = rest.split_once('}')?;
        let index = index.parse::<usize>().ok()?;
        let value = args.get(index)?;
        required = required.max(index + 1);
        result.push_str(before);
        result.push_str(value);
        template = after;
    }
    result.push_str(template);
    (args.len() == required).then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn language_files_have_matching_keys_and_positioned_arguments() {
        assert!(ENGLISH.keys().eq(RUSSIAN.keys()));
        assert!(ENGLISH.contains_key("unknown_error"));
        for (key, english) in ENGLISH.iter() {
            let russian = &RUSSIAN[key];
            let positions = |template: &str| {
                template
                    .split('{')
                    .skip(1)
                    .map(|part| part.split_once('}').unwrap().0.parse::<usize>().unwrap())
                    .collect::<BTreeSet<_>>()
            };
            let indices = positions(english);
            assert_eq!(indices, positions(russian), "{key}");
            let args: Vec<_> = (0..indices.len())
                .map(|i| format!("argument_{i}"))
                .collect();
            for template in [english, russian] {
                let translated = interpolate(template, &args).unwrap();
                assert!(!translated.is_empty(), "{key}");
                assert!(!translated.contains(['{', '}']), "{key}: {translated}");
                for arg in &args {
                    assert!(translated.contains(arg), "{key} omitted {arg}");
                }
            }
        }
    }

    #[test]
    fn positional_arguments_can_change_order_and_are_interpolated_once() {
        let args = ["probe{1}".into(), "DEVICE".into()];
        assert_eq!(
            Locale::Russian.translate("usage_missing_argument", &args),
            "укажите DEVICE для команды probe{1}"
        );
        assert_eq!(
            Locale::English.translate("usage_missing_argument", &args),
            "probe{1} requires DEVICE"
        );
    }

    #[test]
    fn unknown_keys_and_incomplete_arguments_use_the_localized_fallback() {
        assert_eq!(
            Locale::Russian.translate("unknown_test_key", &[]),
            "Произошла неизвестная ошибка"
        );
        assert_eq!(
            Locale::English.translate("usage_missing_argument", &[]),
            "An unknown error occurred"
        );
        assert_eq!(
            Locale::English.translate(
                "usage_missing_argument",
                &["probe".into(), "DEVICE".into(), "extra".into()]
            ),
            "An unknown error occurred"
        );
    }
}
