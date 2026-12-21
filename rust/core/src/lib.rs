pub mod catalog;
pub mod kana;

use serde::{Deserialize, Serialize};

pub const LICENSES: &str = include_str!("../../../assets/licenses.txt");

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snippet {
    pub title: String,
    pub category: String,
    pub text: String,
}

pub fn phrases(english: bool) -> Vec<Snippet> {
    let mut category = "";
    include_str!("../../../assets/phrases.txt")
        .lines()
        .filter_map(|line| {
            if let Some(value) = line.strip_prefix("@ ") {
                category = value;
            } else if !line.starts_with('#')
                && let Some((ja, en)) = line.split_once(" | ")
            {
                let body = if english { en } else { ja };
                let text = body.replace(r"\n", "\n");
                let first = text.lines().next().unwrap_or_default();
                let title = if first.chars().count() > 38 {
                    first.chars().take(37).collect::<String>() + "…"
                } else {
                    first.to_owned()
                };
                return Some(Snippet {
                    title,
                    category: category.to_owned(),
                    text,
                });
            }
            None
        })
        .collect()
}

pub fn words(query: &str) -> Vec<catalog::Entry> {
    let query = query
        .trim()
        .trim_matches(['.', ',', '?', '!', '"', '\''])
        .to_ascii_lowercase();
    let mut results: Vec<_> = include_str!("../../../assets/words.tsv")
        .lines()
        .filter_map(|line| {
            let [term, aliases, meaning, example] = line.split('\t').collect::<Vec<_>>()[..] else {
                return None;
            };
            let exact = term.eq_ignore_ascii_case(&query)
                || aliases
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .any(|alias| alias.eq_ignore_ascii_case(&query));
            (exact || term.starts_with(&query)).then(|| {
                (
                    !exact,
                    catalog::Entry::explanation(term, format!("{meaning}\n\n{example}")),
                )
            })
        })
        .collect();
    results.sort_by_key(|(inexact, _)| *inexact);
    results.into_iter().map(|(_, entry)| entry).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn bundled_reference_data() {
        assert_eq!(super::phrases(false).len(), 249);
        assert_eq!(super::phrases(true).len(), 249);
        assert_eq!(super::words("WRITTEN")[0].label, "write");
        assert_eq!(super::words("look up")[0].label, "lookup");
    }
}
