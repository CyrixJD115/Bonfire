//! The Rust port of `bonfire_ref/sgdb_match/` (SteamGridDB title matching).
//!
//! Python's `str` semantics are reproduced exactly where they reach the output:
//! `str.isspace` (also `strip`/`split`), the Unicode `\w` class of `re`,
//! `unicodedata.combining` (canonical combining class) and `str.casefold`.

#![forbid(unsafe_code)]

use serde_json::Value;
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

/// `MIN_MATCH_SCORE` in the source.
pub const MIN_MATCH_SCORE: f64 = 0.5;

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
pub fn normalize_title(title: String) -> Result<String, String> {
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
pub fn strip_edition_suffix(normalized: String) -> Result<String, String> {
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

/// A cleaned-up search term used only when the raw title found nothing.
pub fn fallback_search_term(title: String) -> Result<String, String> {
    let stripped = strip_edition_suffix(normalize_title(title.clone())?)?;
    Ok(if stripped.is_empty() { title } else { stripped })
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

/// Python's `type(value).__name__` for a recorded value.
fn py_type_name(v: &Value) -> String {
    match v {
        Value::Null => "NoneType".into(),
        Value::Bool(_) => "bool".into(),
        Value::Number(n) if n.is_f64() => "float".into(),
        Value::Number(_) => "int".into(),
        Value::String(_) => "str".into(),
        Value::Array(_) => "list".into(),
        Value::Object(o) => match o.get("$object").and_then(Value::as_str) {
            Some(name) => name.to_string(),
            None if o.contains_key("$num") || o.contains_key("$float") => "float".into(),
            None if o.contains_key("$int") => "int".into(),
            None if o.contains_key("$tuple") => "tuple".into(),
            None => "dict".into(),
        },
    }
}

/// `candidate.<attr>` on an `SgdbGame` (`{"$object": "SgdbGame", "attrs": {...}}`).
fn attr<'a>(candidate: &'a Value, name: &str) -> Result<&'a Value, String> {
    candidate
        .get("attrs")
        .and_then(|a| a.get(name))
        .ok_or_else(|| {
            format!(
                "AttributeError: '{}' object has no attribute '{name}'",
                py_type_name(candidate)
            )
        })
}

/// `for x in value`: lists iterate items, strings characters, dicts keys.
fn py_iter(value: Value) -> Result<Vec<Value>, String> {
    match value {
        Value::Array(items) => Ok(items),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        Value::Object(o) if !o.contains_key("$object") && !o.contains_key("$num") => {
            match o.get("$tuple").or_else(|| o.get("$set")) {
                Some(Value::Array(items)) if o.len() == 1 => Ok(items.clone()),
                _ => Ok(o.keys().map(|k| Value::String(k.clone())).collect()),
            }
        }
        other => Err(format!(
            "TypeError: '{}' object is not iterable",
            py_type_name(&other)
        )),
    }
}

/// Pick the best-matching game, or `None` if nothing clears `min_score`.
/// Ties break on the lower provider id.
pub fn select_best_candidate(
    candidates: serde_json::Value,
    target_title: String,
    min_score: Option<f64>,
) -> Result<Option<serde_json::Value>, String> {
    let candidates = py_iter(candidates)?;
    let min_score = min_score.unwrap_or(MIN_MATCH_SCORE);
    let mut best: Option<(f64, f64, &Value)> = None;
    for candidate in &candidates {
        let name = attr(candidate, "name")?
            .as_str()
            .ok_or("AttributeError: object has no attribute 'strip'")?;
        let score = title_score(name.to_string(), target_title.clone())?;
        if score < min_score {
            continue;
        }
        let id = attr(candidate, "id")?.as_f64().unwrap_or(f64::NAN);
        let better = match best {
            None => true,
            Some((best_score, best_id, _)) => {
                score > best_score || (score == best_score && id < best_id)
            }
        };
        if better {
            best = Some((score, id, candidate));
        }
    }
    Ok(best.map(|(_, _, c)| c.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_marks_and_trademarks() {
        assert_eq!(
            normalize_title("DARK SOULS™ III".into()).unwrap(),
            "dark souls iii"
        );
        assert_eq!(normalize_title("Pokémon".into()).unwrap(), "pokemon");
        assert_eq!(normalize_title("ΣΊΣΥΦΟΣ".into()).unwrap(), "σισυφοσ");
    }

    #[test]
    fn strips_one_edition_suffix() {
        assert_eq!(
            strip_edition_suffix("tomb raider definitive edition".into()).unwrap(),
            "tomb raider"
        );
        assert_eq!(strip_edition_suffix("goty".into()).unwrap(), "goty");
    }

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
    }
}
