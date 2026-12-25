//! What the phone app says about casting, on-device models, the web remote and its own
//! updates. One line per text with every language in the order of [`Lang::all`], unlike the
//! other tables: there is one accessor here and nothing to pick a table for.

use super::{active, fill};

/// The number of languages, which the compiler holds every line to.
const ALL: usize = 20;

macro_rules! phone {
    ($($key:ident: [$($text:literal),* $(,)?]),* $(,)?) => {
        #[allow(non_upper_case_globals)]
        mod texts {
            $(pub static $key: [&str; super::ALL] = [$($text),*];)*
        }

        pub(crate) fn get(key: &str) -> Option<&'static str> {
            let texts = match key {
                $(stringify!($key) => &texts::$key,)*
                _ => return None,
            };
            texts.get(active().index()).copied()
        }

        #[cfg(test)]
        const TEXTS: &[(&str, &[&str; ALL])] = &[$((stringify!($key), &texts::$key)),*];
    };
}

/// Fill in a text that the code names.
pub fn phone_text(key: &str, values: &[&str]) -> String {
    fill(get(key).unwrap_or(key), values)
}

include!("phone_texts.rs");

#[cfg(test)]
mod tests {
    use super::TEXTS;

    #[test]
    fn every_language_has_the_same_places_to_fill_in() {
        for (key, texts) in TEXTS {
            let places = texts[0].matches("{}").count();
            assert_eq!(places > 0, key.ends_with("_t"), "{key}");
            for text in *texts {
                assert_eq!(text.matches("{}").count(), places, "{key}: {text}");
                assert!(!text.trim().is_empty(), "{key}");
            }
        }
    }
}
