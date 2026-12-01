//! The Rust port of `title_score` (`bonfire_ref/sgdb_match/matching.py:88`), the hot spot
//! `rust-anything go` found in the old Bonfire's workload (47% of the run). Same logic as the
//! gated `sgdb-match` unit: Python's `isspace`, `re` Unicode `\w`, `casefold` and NFKD/NFKC.

#![forbid(unsafe_code)]

use unicode_general_category::{GeneralCategory as G, get_general_category};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::canonical_combining_class;

/// Trailing edition/re-release markers, removed only from the end of a normalized title.
const EDITION_SUFFIXES: [&str; 15] = [
    "definitive edition",
    "enhanced edition",
    "ultimate edition",
    "deluxe edition",
    "standard edition",
    "complete edition",
    "collector s edition",
    "digital edition",
    "game of the year edition",
    "game of the year",
    "goty",
    "remastered",
    "remake",
    "director s cut",
    "special edition",
];

/// Python's `str.isspace` (and so `strip()`, `split()` and `re`'s `\s`).
fn py_isspace(c: char) -> bool {
    matches!(
        c,
        '\t'..='\r'
            | '\u{1c}'..='\u{1f}'
            | ' '
            | '\u{85}'
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
    )
}

/// `re`'s Unicode `\w`: `str.isalnum()` (letters and numbers) or `_`.
fn py_word(c: char) -> bool {
    c == '_'
        || matches!(
            get_general_category(c),
            G::UppercaseLetter
                | G::LowercaseLetter
                | G::TitlecaseLetter
                | G::ModifierLetter
                | G::OtherLetter
                | G::DecimalNumber
                | G::LetterNumber
                | G::OtherNumber
        )
}

/// Python's `str.strip()` with no arguments.
fn py_strip(s: &str) -> &str {
    s.trim_matches(py_isspace)
}

/// Unicode-fold, downcase, de-punctuate and collapse whitespace.
fn normalize_title(title: String) -> Result<String, String> {
    let cleaned = title.replace(['™', '©', '®'], " ");
    let without_marks: String = cleaned
        .nfkd()
        .filter(|c| canonical_combining_class(*c) == 0)
        .collect();
    let folded = caseless::default_case_fold_str(&without_marks.nfkc().collect::<String>());
    // `[^\w\s]` -> " ", then `\s+` -> " ", then strip.
    let mut out = String::with_capacity(folded.len());
    let mut in_space = false;
    for c in folded.chars() {
        let c = if py_word(c) || py_isspace(c) { c } else { ' ' };
        if py_isspace(c) {
            if !in_space {
                out.push(' ');
            }
            in_space = true;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    Ok(py_strip(&out).to_string())
}

/// Remove one trailing edition marker from an already-normalized title.
fn strip_edition_suffix(normalized: String) -> Result<String, String> {
    for suffix in EDITION_SUFFIXES {
        if normalized == suffix {
            break;
        }
        if normalized.len() > suffix.len()
            && normalized.ends_with(suffix)
            && normalized[..normalized.len() - suffix.len()].ends_with(' ')
        {
            return Ok(py_strip(&normalized[..normalized.len() - suffix.len()]).to_string());
        }
    }
    Ok(normalized)
}

fn token_overlap(candidate: &str, target: &str) -> f64 {
    use std::collections::HashSet;
    let words = |s: &str| -> HashSet<String> {
        s.split(py_isspace)
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect()
    };
    let (cand, targ) = (words(candidate), words(target));
    if cand.is_empty() || targ.is_empty() {
        return 0.0;
    }
    cand.intersection(&targ).count() as f64 / cand.union(&targ).count() as f64
}

/// Similarity in [0, 1]: exact > normalized > edition-stripped > tokens.
pub fn title_score(candidate_name: String, target_title: String) -> Result<f64, String> {
    if py_strip(&candidate_name) == py_strip(&target_title) {
        return Ok(1.0);
    }
    let cand_norm = normalize_title(candidate_name)?;
    let target_norm = normalize_title(target_title)?;
    if !cand_norm.is_empty() && cand_norm == target_norm {
        return Ok(0.95);
    }
    let cand_stripped = strip_edition_suffix(cand_norm.clone())?;
    let target_stripped = strip_edition_suffix(target_norm.clone())?;
    if !cand_stripped.is_empty() && cand_stripped == target_stripped {
        return Ok(0.9);
    }
    Ok(
        token_overlap(&cand_norm, &target_norm)
            .max(token_overlap(&cand_stripped, &target_stripped)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_in_order() {
        assert_eq!(
            title_score("Elden Ring".into(), "Elden Ring".into()).unwrap(),
            1.0
        );
        assert_eq!(
            title_score("ELDEN RING".into(), "Elden Ring".into()).unwrap(),
            0.95
        );
        assert_eq!(
            title_score("Skyrim Special Edition".into(), "Skyrim".into()).unwrap(),
            0.9
        );
        assert_eq!(normalize_title("ΣΊΣΥΦΟΣ".into()).unwrap(), "σισυφοσ");
    }
}
