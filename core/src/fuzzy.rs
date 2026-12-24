//! Fuzzy matching for the command palette.

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use crate::js;
use crate::registry::Tool;

pub fn normalize(text: &str) -> String {
    text.nfd().filter(|&c| !is_combining_mark(c)).flat_map(char::to_lowercase).collect()
}

fn starts_word(field: &str, at: usize) -> bool {
    field[..at].chars().next_back().is_none_or(|c| js::is_space(c) || c == '-' || c == '/')
}

/// Score of `query` against one field, or 0 if it does not match. Both must be normalized.
fn score(query: &str, field: &str) -> i32 {
    if field == query {
        return 100;
    }
    match field.find(query) {
        Some(0) => return 80,
        Some(at) => return if starts_word(field, at) { 70 } else { 50 },
        None => {}
    }
    // Subsequence match: penalize gaps, and require it to start on a word.
    let mut end = 0;
    let mut gaps = 0;
    for (i, c) in query.chars().enumerate() {
        let Some(gap) = field[end..].find(c) else { return 0 };
        if i > 0 {
            gaps += field[end..end + gap].chars().count() as i32;
        } else if !starts_word(field, gap) {
            return 0;
        }
        end += gap + c.len_utf8();
    }
    (40 - gaps * 4).max(0)
}

/// Every word of the query must match the name or some keyword.
pub fn search(tools: &'static [Tool], query: &str) -> Vec<&'static Tool> {
    let query = normalize(query);
    let words: Vec<&str> = query.split(js::is_space).filter(|word| !word.is_empty()).collect();
    if words.is_empty() {
        return tools.iter().collect();
    }
    let phrase = words.join(" ");
    let mut found: Vec<(i32, &Tool)> = tools
        .iter()
        .filter_map(|tool| {
            let name = normalize(tool.name);
            let keywords: Vec<String> = tool.keywords.iter().map(|keyword| normalize(keyword)).collect();
            let mut total = 0;
            for word in &words {
                let from_name = match score(word, &name) {
                    0 => 0,
                    points => points + 10,
                };
                match keywords.iter().map(|keyword| score(word, keyword)).max().unwrap_or(0).max(from_name) {
                    0 => return None,
                    best => total += best,
                }
            }
            // "yaml a json" as a phrase beats the same words spread over several keywords.
            if words.len() > 1 && (name.contains(&phrase) || keywords.iter().any(|keyword| keyword.contains(&phrase))) {
                total += 100;
            }
            Some((total, tool))
        })
        .collect();
    found.sort_by_key(|&(total, _)| -total);
    found.into_iter().map(|(_, tool)| tool).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::TOOLS;

    fn ids(query: &str) -> Vec<&str> {
        search(TOOLS, query).iter().map(|tool| tool.id).collect()
    }

    #[test]
    fn returns_everything_for_an_empty_query() {
        assert_eq!(ids("  ").len(), TOOLS.len());
    }

    #[test]
    fn finds_tools_by_name_keyword_and_abbreviation() {
        for (query, id) in [
            ("json", "json-pretty"),
            ("jsn", "json-pretty"),
            ("b64", "base64"),
            ("kubernetes", "k8s-secret"),
            ("permisos", "chmod"),
            ("hexadecimal", "number-base"),
            ("código", "unicode-escape"),
            ("codigo", "unicode-escape"),
            ("reloj mundial", "world-clock"),
        ] {
            assert!(ids(query).contains(&id), "{query}");
        }
    }

    #[test]
    fn ranks_a_name_match_first_and_drops_the_rest() {
        assert_eq!(ids("base64")[0], "base64");
        assert_eq!(ids("chmod")[0], "chmod");
        assert_eq!(ids("yaml a json")[0], "data-convert");
        assert!(ids("zzzz").is_empty());
        assert!(ids("json zzzz").is_empty());
    }
}
