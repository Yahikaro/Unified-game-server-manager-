//! The few strings the Rust shell shows itself (tray menu) come from the same
//! locale files as the UI, so there is one source of truth for translations.

use serde_json::Value;
use std::sync::OnceLock;
use ugsm_core::settings::Language;

fn locale(lang: Language) -> &'static Value {
    static RU: OnceLock<Value> = OnceLock::new();
    static EN: OnceLock<Value> = OnceLock::new();
    match lang {
        Language::Ru => RU.get_or_init(|| serde_json::from_str(include_str!("../../ui/src/locales/ru.json")).expect("ru.json")),
        Language::En => EN.get_or_init(|| serde_json::from_str(include_str!("../../ui/src/locales/en.json")).expect("en.json")),
    }
}

/// Look up a dotted key such as `tray.open`. Falls back to the key itself.
pub fn t(lang: Language, key: &str) -> String {
    let mut v = locale(lang);
    for part in key.split('.') {
        match v.get(part) {
            Some(next) => v = next,
            None => return key.to_owned(),
        }
    }
    v.as_str().map(str::to_owned).unwrap_or_else(|| key.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_strings_exist_in_both_languages() {
        for lang in [Language::Ru, Language::En] {
            for key in ["tray.open", "tray.quit", "tray.tooltip"] {
                assert_ne!(t(lang, key), key, "{key} missing for {lang:?}");
            }
        }
    }
}
