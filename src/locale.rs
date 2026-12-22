//! Localize public message keys at the presentation boundary.

use crate::{error::ErrorDetails, keys};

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
        let translated = keys::message(key)
            .filter(|message| message.arguments == args.len())
            .and_then(|message| interpolate(self.template(message), args));
        translated.unwrap_or_else(|| {
            keys::message(keys::UNKNOWN_ERROR)
                .map_or_else(String::new, |message| self.template(message).to_owned())
        })
    }

    fn template(self, message: &keys::Message) -> &'static str {
        match self {
            Self::English => message.en,
            Self::Russian => message.ru,
        }
    }
}

fn interpolate(mut template: &str, args: &[String]) -> Option<String> {
    let mut result = String::new();
    while let Some((before, rest)) = template.split_once('{') {
        let (index, after) = rest.split_once('}')?;
        let value = args.get(index.parse::<usize>().ok()?)?;
        result.push_str(before);
        result.push_str(value);
        template = after;
    }
    result.push_str(template);
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_message_has_valid_templates_in_both_languages() {
        for key in keys::ALL {
            let message = keys::message(key).unwrap();
            let args: Vec<_> = (0..message.arguments)
                .map(|i| format!("argument_{i}"))
                .collect();
            for locale in [Locale::English, Locale::Russian] {
                let translated = interpolate(locale.template(message), &args).unwrap();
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
            Locale::Russian.translate(keys::USAGE_MISSING_ARGUMENT, &args),
            "укажите DEVICE для команды probe{1}"
        );
        assert_eq!(
            Locale::English.translate(keys::USAGE_MISSING_ARGUMENT, &args),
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
            Locale::English.translate(keys::USAGE_MISSING_ARGUMENT, &[]),
            "An unknown error occurred"
        );
    }
}
