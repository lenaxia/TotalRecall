//! Tokens and stems (`tks/search.py` module docstring 1).

use tks_candidates::pychars::{clen, is_digit, str_isdigit};

/// The stop words of the reference (a closed list, sorted here for the binary search).
pub const STOPWORDS: [&str; 99] = [
    "a", "about", "after", "all", "also", "am", "an", "and", "any", "are", "as", "at", "be", "because",
    "been", "before", "being", "both", "but", "by", "can", "could", "did", "do", "does", "for", "from",
    "had", "has", "have", "he", "her", "hers", "him", "his", "how", "i", "if", "in", "into", "is", "it",
    "its", "just", "may", "me", "might", "more", "most", "my", "no", "nor", "not", "of", "on", "or", "other",
    "our", "out", "over", "she", "should", "so", "some", "such", "than", "that", "the", "their", "theirs",
    "them", "then", "there", "these", "they", "this", "those", "through", "to", "too", "up", "us", "was",
    "we", "were", "what", "when", "where", "which", "while", "who", "whom", "why", "will", "with", "would",
    "you", "your", "yours",
];

#[must_use]
pub fn is_stopword(t: &str) -> bool {
    STOPWORDS.binary_search(&t).is_ok()
}

/// Casefolded, accent-folded alphanumeric tokens without stop words and single letters (digits are kept).
#[must_use]
pub fn tokenize(text: &str) -> Vec<String> {
    tks_textnorm::loose_key(text, false)
        .split(' ')
        .filter(|t| {
            if t.is_empty() || is_stopword(t) {
                return false;
            }
            let mut chars = t.chars();
            let single = chars
                .next()
                .is_some_and(|c| chars.next().is_none() && !is_digit(c));
            !single
        })
        .map(str::to_string)
        .collect()
}

/// Plural `-s` / `-ies` / `-sses`, then one of `-ing -ion -ed` (>= 3 characters must remain), then a final `-e` (> 3 remain).
#[must_use]
pub fn stem(token: &str) -> String {
    let mut t = token.to_string();
    if clen(&t) <= 3 || str_isdigit(&t) {
        return t;
    }
    if t.ends_with("ies") && clen(&t) > 4 {
        t.truncate(t.len() - 3);
        t.push('y');
    } else if t.ends_with("sses") {
        t.truncate(t.len() - 2);
    } else if t.ends_with('s') && !(t.ends_with("ss") || t.ends_with("us") || t.ends_with("is")) {
        t.truncate(t.len() - 1);
    }
    for suf in ["ing", "ion", "ed"] {
        if t.ends_with(suf) && clen(&t) - suf.len() >= 3 {
            t.truncate(t.len() - suf.len());
            break;
        }
    }
    if t.ends_with('e') && clen(&t) > 3 {
        t.truncate(t.len() - 1);
    }
    t
}

/// `[stem(t) for t in tokenize(text)]`.
#[must_use]
pub fn stems(text: &str) -> Vec<String> {
    tokenize(text).iter().map(|t| stem(t)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_words_are_sorted_and_complete() {
        let mut sorted = STOPWORDS;
        sorted.sort_unstable();
        assert_eq!(sorted, STOPWORDS);
        assert!(is_stopword("the") && is_stopword("yours") && !is_stopword("engine"));
    }

    #[test]
    fn tokenize_drops_stop_words_and_single_letters_but_keeps_digits() {
        assert_eq!(tokenize("The Sync-Engine, a 2 b"), ["sync", "engine", "2"]);
        assert_eq!(tokenize(""), Vec::<String>::new());
        assert_eq!(tokenize("Café ÉCOLE"), ["cafe", "ecole"]);
    }

    #[test]
    fn stem_rules() {
        assert_eq!(stem("engines"), "engin");
        assert_eq!(stem("policies"), "policy");
        assert_eq!(stem("classes"), "class");
        assert_eq!(stem("status"), "status");
        assert_eq!(stem("running"), "runn");
        assert_eq!(stem("sing"), "sing");
        assert_eq!(stem("2026"), "2026");
        assert_eq!(stem("xies"), "xie");
    }
}
