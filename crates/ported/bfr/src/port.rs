//! The Rust port of `bonfire_ref/bfr/` — the Bonfire backup archive format (BFR2).
//!
//! ```text
//! 0   4  "BFR2"            8   8  metadata JSON length (u64 BE)
//! 4   1  format version 2  16  N  metadata JSON (UTF-8, never compressed)
//! 5   1  compression code  16+N   compressed payload: a tar of the backup root
//! 6   2  reserved (0)
//! ```
//!
//! Faithful to the original where it reaches output (ADR-008): the tar payload is written
//! exactly like CPython's `tarfile` (PAX format: float mtimes in pax records, `uname`/`gname`,
//! hardlink detection, 10240-byte records) so `original_size` and `content_hash` match; tar
//! reading mirrors `tarfile`'s header parsing and error rules; metadata JSON is `json.dumps`
//! (`ensure_ascii`, compact) and is read with `json.loads` semantics and messages; include/
//! exclude globs are `fnmatch`; codec errors carry the Python libraries' class and text.

#![forbid(unsafe_code)]

mod pinned;

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde_json::{Map, Number, Value, json};
use sha2::{Digest, Sha256};
use unicode_general_category::{GeneralCategory as G, get_general_category};

const MAGIC: &[u8; 4] = b"BFR2";
const FORMAT_VERSION: i64 = 2;
const HEADER_SIZE: u64 = 16;
const CHUNK_SIZE: usize = 256 * 1024;
const ALGORITHMS: [&str; 4] = ["none", "zstd", "brotli", "gzip"];
const BLOCK: usize = 512;
const RECORD: usize = 20 * BLOCK;

// ===========================================================================
// Errors
// ===========================================================================

#[derive(Debug)]
enum Error {
    /// `FormatError(msg)`.
    Format(String),
    /// Any other Python exception, as `"<class>: <message>"`.
    Py(&'static str, String),
}

type R<T> = Result<T, Error>;

impl Error {
    fn message(&self) -> &str {
        match self {
            Error::Format(m) | Error::Py(_, m) => m,
        }
    }

    fn into_string(self) -> String {
        match self {
            Error::Format(m) => format!("bonfire_ref.bfr.backup_format.FormatError: {m}"),
            Error::Py(class, m) => format!("{class}: {m}"),
        }
    }
}

fn fmt_err(msg: impl Into<String>) -> Error {
    Error::Format(msg.into())
}

/// An `OSError` as CPython raises it: `[Errno N] strerror: 'filename'`.
fn os_error(e: &std::io::Error, path: &Path) -> Error {
    use std::io::ErrorKind as K;
    let class = match e.kind() {
        K::NotFound => "FileNotFoundError",
        K::PermissionDenied => "PermissionError",
        K::AlreadyExists => "FileExistsError",
        K::IsADirectory => "IsADirectoryError",
        K::NotADirectory => "NotADirectoryError",
        _ => "OSError",
    };
    let text = e.to_string();
    let strerror = text.split(" (os error").next().unwrap_or(&text);
    let errno = e.raw_os_error().unwrap_or(0);
    Error::Py(class, format!("[Errno {errno}] {strerror}: {}", py_repr(&path_str(path))))
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

// ===========================================================================
// Python value helpers
// ===========================================================================

/// `str.isprintable` for one character.
fn py_printable(c: char) -> bool {
    c == ' '
        || !matches!(
            get_general_category(c),
            G::Control
                | G::Format
                | G::Surrogate
                | G::PrivateUse
                | G::Unassigned
                | G::LineSeparator
                | G::ParagraphSeparator
                | G::SpaceSeparator
        )
}

/// `repr(str)`.
fn py_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\x{:02x}", c as u32)),
            c if c.is_ascii() || py_printable(c) => out.push(c),
            c if (c as u32) <= 0xff => out.push_str(&format!("\\x{:02x}", c as u32)),
            c if (c as u32) <= 0xffff => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push_str(&format!("\\U{:08x}", c as u32)),
        }
    }
    out.push(quote);
    out
}

/// `repr(bytes)`.
fn py_bytes_repr(b: &[u8]) -> String {
    let quote = if b.contains(&b'\'') && !b.contains(&b'"') { b'"' } else { b'\'' };
    let mut out = String::from("b");
    out.push(quote as char);
    for &x in b {
        match x {
            b'\\' => out.push_str("\\\\"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            x if x == quote => {
                out.push('\\');
                out.push(x as char);
            }
            0x20..=0x7e => out.push(x as char),
            x => out.push_str(&format!("\\x{x:02x}")),
        }
    }
    out.push(quote as char);
    out
}

fn py_type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn int_value(n: i64) -> Value {
    Value::Number(Number::from(n))
}

fn float_value(f: f64) -> Value {
    Number::from_f64(f).map_or(Value::Null, Value::Number)
}

/// `int(x)`.
fn py_int(v: &Value) -> R<i64> {
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => Ok(n.as_i64().unwrap_or_else(|| n.as_f64().map_or(0, |f| f.trunc() as i64))),
        Value::String(s) => {
            let t = s.trim_matches(py_isspace).replace('_', "");
            t.parse::<i64>()
                .map_err(|_| Error::Py("ValueError", format!("invalid literal for int() with base 10: {}", py_repr(s))))
        }
        other => Err(Error::Py(
            "TypeError",
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                py_type_name(other)
            ),
        )),
    }
}

/// `float(x)`.
fn py_float(v: &Value) -> R<f64> {
    match v {
        Value::Bool(b) => Ok(f64::from(u8::from(*b))),
        Value::Number(n) => Ok(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => {
            let t = s.trim_matches(py_isspace).to_ascii_lowercase();
            match t.as_str() {
                "nan" | "+nan" | "-nan" => Ok(f64::NAN),
                "inf" | "+inf" | "infinity" | "+infinity" => Ok(f64::INFINITY),
                "-inf" | "-infinity" => Ok(f64::NEG_INFINITY),
                _ => t
                    .parse::<f64>()
                    .map_err(|_| Error::Py("ValueError", format!("could not convert string to float: {}", py_repr(s)))),
            }
        }
        other => Err(Error::Py(
            "TypeError",
            format!("float() argument must be a string or a real number, not '{}'", py_type_name(other)),
        )),
    }
}

/// `str(x)` for JSON scalars (strings stay as they are).
fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) if n.is_f64() => py_float_repr(n.as_f64().unwrap_or(0.0)),
        other => other.to_string(),
    }
}

/// `dict(x)` (as `dict(x or {})` callers use it).
fn py_dict(v: &Value) -> R<Map<String, Value>> {
    if !truthy(v) {
        return Ok(Map::new());
    }
    let items: Vec<Value> = match v {
        Value::Object(o) => return Ok(o.clone()),
        Value::Array(a) => a.clone(),
        Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
        other => {
            return Err(Error::Py("TypeError", format!("'{}' object is not iterable", py_type_name(other))));
        }
    };
    let mut out = Map::new();
    for (i, item) in items.iter().enumerate() {
        let pair: Vec<Value> = match item {
            Value::Array(a) => a.clone(),
            Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
            Value::Object(o) => o.keys().map(|k| Value::String(k.clone())).collect(),
            _ => {
                return Err(Error::Py(
                    "TypeError",
                    format!("cannot convert dictionary update sequence element #{i} to a sequence"),
                ));
            }
        };
        if pair.len() != 2 {
            return Err(Error::Py(
                "ValueError",
                format!("dictionary update sequence element #{i} has length {}; 2 is required", pair.len()),
            ));
        }
        let key = match &pair[0] {
            Value::String(s) => s.clone(),
            other => py_str(other),
        };
        out.insert(key, pair[1].clone());
    }
    Ok(out)
}

/// `str.isspace`.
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

/// `repr(float)` (shortest round-trip, Python's fixed/scientific switch).
fn py_float_repr(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf" } else { "-inf" }.into();
    }
    let sci = format!("{f:e}");
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let negative = mantissa.starts_with('-');
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let sign = if negative { "-" } else { "" };
    if (-4..16).contains(&exp) {
        let point = exp + 1;
        let body = if point <= 0 {
            format!("0.{}{digits}", "0".repeat((-point) as usize))
        } else if (point as usize) >= digits.len() {
            format!("{digits}{}.0", "0".repeat(point as usize - digits.len()))
        } else {
            format!("{}.{}", &digits[..point as usize], &digits[point as usize..])
        };
        format!("{sign}{body}")
    } else {
        let frac = if digits.len() > 1 { format!(".{}", &digits[1..]) } else { String::new() };
        let esign = if exp < 0 { '-' } else { '+' };
        format!("{sign}{}{frac}e{esign}{:02}", &digits[..1], exp.abs())
    }
}

// ===========================================================================
// JSON with Python's `json` semantics
// ===========================================================================

/// `json.dumps(v, separators=(",", ":"))` (ensure_ascii).
fn py_json_dumps(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) if n.is_f64() => {
            let f = n.as_f64().unwrap_or(0.0);
            out.push_str(&if f.is_nan() {
                "NaN".into()
            } else if f.is_infinite() {
                if f > 0.0 { "Infinity".into() } else { "-Infinity".into() }
            } else {
                py_float_repr(f)
            });
        }
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => py_json_str(s, out),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                py_json_dumps(x, out);
            }
            out.push(']');
        }
        Value::Object(o) => {
            out.push('{');
            for (i, (k, x)) in o.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                py_json_str(k, out);
                out.push(':');
                py_json_dumps(x, out);
            }
            out.push('}');
        }
    }
}

fn py_json_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            c => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
}

/// `json.loads` over a str, with its error messages (`JSONDecodeError` text).
struct JsonParser {
    s: Vec<char>,
}

impl JsonParser {
    fn err(&self, msg: &str, pos: usize) -> String {
        let line = self.s[..pos].iter().filter(|c| **c == '\n').count() + 1;
        let col = self.s[..pos].iter().rposition(|c| *c == '\n').map_or(pos + 1, |nl| pos - nl);
        format!("{msg}: line {line} column {col} (char {pos})")
    }

    fn ws(&self, mut i: usize) -> usize {
        while matches!(self.s.get(i), Some(' ' | '\t' | '\n' | '\r')) {
            i += 1;
        }
        i
    }

    fn at(&self, i: usize, lit: &str) -> bool {
        lit.chars().enumerate().all(|(k, c)| self.s.get(i + k) == Some(&c))
    }

    fn parse(text: &str) -> Result<Value, String> {
        let p = JsonParser { s: text.chars().collect() };
        if text.starts_with('\u{feff}') {
            return Err(p.err("Unexpected UTF-8 BOM (decode using utf-8-sig)", 0));
        }
        let start = p.ws(0);
        let (v, end) = p.value(start)?.ok_or_else(|| p.err("Expecting value", start))?;
        let end = p.ws(end);
        if end != p.s.len() {
            return Err(p.err("Extra data", end));
        }
        Ok(v)
    }

    /// `scan_once`: `None` is `StopIteration` (no value starts here).
    fn value(&self, i: usize) -> Result<Option<(Value, usize)>, String> {
        let lits: [(&str, Value); 6] = [
            ("null", Value::Null),
            ("true", Value::Bool(true)),
            ("false", Value::Bool(false)),
            ("NaN", float_value(f64::NAN)),
            ("Infinity", float_value(f64::INFINITY)),
            ("-Infinity", float_value(f64::NEG_INFINITY)),
        ];
        match self.s.get(i) {
            Some('"') => self.string(i + 1).map(|(s, end)| Some((Value::String(s), end))),
            Some('{') => self.container(i + 1, '}').map(Some),
            Some('[') => self.container(i + 1, ']').map(Some),
            Some(_) => Ok(lits
                .into_iter()
                .find(|(lit, _)| self.at(i, lit))
                .map(|(lit, v)| (v, i + lit.chars().count()))
                .or_else(|| self.number(i))),
            None => Ok(None),
        }
    }

    fn number(&self, i: usize) -> Option<(Value, usize)> {
        let digits = |mut k: usize| {
            while self.s.get(k).is_some_and(char::is_ascii_digit) {
                k += 1;
            }
            k
        };
        let mut j = i + usize::from(self.s.get(i) == Some(&'-'));
        j = match self.s.get(j) {
            Some('0') => j + 1,
            Some('1'..='9') => digits(j),
            _ => return None,
        };
        let mut is_float = false;
        if self.s.get(j) == Some(&'.') && self.s.get(j + 1).is_some_and(char::is_ascii_digit) {
            (j, is_float) = (digits(j + 1), true);
        }
        if matches!(self.s.get(j), Some('e' | 'E')) {
            let k = j + 1 + usize::from(matches!(self.s.get(j + 1), Some('+' | '-')));
            if self.s.get(k).is_some_and(char::is_ascii_digit) {
                (j, is_float) = (digits(k), true);
            }
        }
        let text: String = self.s[i..j].iter().collect();
        let as_float = || float_value(text.parse().unwrap_or(0.0));
        Some((if is_float { as_float() } else { text.parse::<i64>().map_or_else(|_| as_float(), int_value) }, j))
    }

    fn hex4(&self, k: usize) -> Option<u32> {
        let h: String = self.s.get(k..k + 4)?.iter().collect();
        h.chars().all(|c| c.is_ascii_hexdigit()).then(|| u32::from_str_radix(&h, 16).ok()).flatten()
    }

    fn string(&self, begin: usize) -> Result<(String, usize), String> {
        let unterminated = || self.err("Unterminated string starting at", begin - 1);
        let (mut out, mut i) = (String::new(), begin);
        loop {
            match *self.s.get(i).ok_or_else(unterminated)? {
                '"' => return Ok((out, i + 1)),
                '\\' => {
                    let e = *self.s.get(i + 1).ok_or_else(unterminated)?;
                    i += 2;
                    let simple = ['"', '\\', '/', 'b', 'f', 'n', 'r', 't'].iter().position(|x| *x == e);
                    if let Some(k) = simple {
                        out.push(['"', '\\', '/', '\u{8}', '\u{c}', '\n', '\r', '\t'][k]);
                    } else if e == 'u' {
                        let u = self.hex4(i).ok_or_else(|| self.err("Invalid \\uXXXX escape", i - 1))?;
                        i += 4;
                        let mut code = u;
                        if (0xd800..0xdc00).contains(&u)
                            && self.at(i, "\\u")
                            && let Some(low) = self.hex4(i + 2)
                            && (0xdc00..0xe000).contains(&low)
                        {
                            code = 0x10000 + ((u - 0xd800) << 10) + (low - 0xdc00);
                            i += 6;
                        }
                        out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                    } else {
                        return Err(self.err(&format!("Invalid \\escape: {}", py_repr(&e.to_string())), i - 2));
                    }
                }
                c if (c as u32) < 0x20 => return Err(self.err("Invalid control character at", i)),
                c => {
                    out.push(c);
                    i += 1;
                }
            }
        }
    }

    /// An object (`close == '}'`) or array (`']'`) after its opening bracket.
    fn container(&self, start: usize, close: char) -> Result<(Value, usize), String> {
        let (mut map, mut items) = (Map::new(), Vec::new());
        let what = if close == '}' { "object" } else { "array" };
        let finish = |map: Map<String, Value>, items: Vec<Value>| {
            if close == '}' { Value::Object(map) } else { Value::Array(items) }
        };
        let mut i = self.ws(start);
        if self.s.get(i) == Some(&close) {
            return Ok((finish(map, items), i + 1));
        }
        loop {
            let mut key = None;
            if close == '}' {
                if self.s.get(i) != Some(&'"') {
                    return Err(self.err("Expecting property name enclosed in double quotes", i));
                }
                let (k, end) = self.string(i + 1)?;
                i = self.ws(end);
                if self.s.get(i) != Some(&':') {
                    return Err(self.err("Expecting ':' delimiter", i));
                }
                (key, i) = (Some(k), self.ws(i + 1));
            }
            let (v, end) = self.value(i)?.ok_or_else(|| self.err("Expecting value", i))?;
            match key {
                Some(k) => drop(map.insert(k, v)),
                None => items.push(v),
            }
            i = self.ws(end);
            match self.s.get(i) {
                Some(c) if *c == close => return Ok((finish(map, items), i + 1)),
                Some(',') => {
                    let comma = i;
                    i = self.ws(i + 1);
                    if self.s.get(i) == Some(&close) {
                        return Err(self.err(&format!("Illegal trailing comma before end of {what}"), comma));
                    }
                }
                _ => return Err(self.err("Expecting ',' delimiter", i)),
            }
        }
    }
}

// ===========================================================================
// fnmatch
// ===========================================================================

enum Tok {
    Lit(char),
    Any,
    Star,
    Never,
    Class { negate: bool, singles: Vec<char>, ranges: Vec<(char, char)> },
}

/// `fnmatch.translate`, as tokens.
fn fn_translate(pat: &[char]) -> Vec<Tok> {
    let mut res = Vec::new();
    let (mut i, n) = (0, pat.len());
    while i < n {
        let c = pat[i];
        i += 1;
        if c == '*' && !matches!(res.last(), Some(Tok::Star)) {
            res.push(Tok::Star);
        } else if c == '?' {
            res.push(Tok::Any);
        } else if c == '[' {
            let mut j = i + usize::from(pat.get(i) == Some(&'!'));
            j += usize::from(pat.get(j) == Some(&']'));
            j += pat[j.min(n)..].iter().position(|c| *c == ']').unwrap_or(n);
            if j >= n {
                res.push(Tok::Lit('['));
                continue;
            }
            // Split on range dashes exactly like CPython, then drop empty ranges (z-a).
            let mut chunks: Vec<Vec<char>> = Vec::new();
            let (mut ci, mut k) = (i, if pat[i] == '!' { i + 2 } else { i + 1 });
            while let Some(off) = pat[k.min(j)..j].iter().position(|c| *c == '-') {
                chunks.push(pat[ci..k.min(j) + off].to_vec());
                (ci, k) = (k.min(j) + off + 1, k.min(j) + off + 3);
            }
            match (pat[ci..j].to_vec(), chunks.last_mut()) {
                (tail, Some(last)) if tail.is_empty() => last.push('-'),
                (tail, _) => chunks.push(tail),
            }
            for k in (1..chunks.len()).rev() {
                if chunks[k - 1].last() > chunks[k].first() && !chunks[k].is_empty() {
                    let next = chunks.remove(k);
                    chunks[k - 1].pop();
                    chunks[k - 1].extend_from_slice(&next[1..]);
                }
            }
            i = j + 1;
            let flat: Vec<char> = chunks.concat();
            if flat.is_empty() || flat == ['!'] && chunks.len() == 1 {
                res.push(if flat.is_empty() { Tok::Never } else { Tok::Any });
                continue;
            }
            let negate = chunks[0].first() == Some(&'!');
            if negate {
                chunks[0].remove(0);
            }
            let (mut singles, mut ranges) = (Vec::new(), Vec::new());
            for (idx, chunk) in chunks.iter().enumerate() {
                let hi = if idx + 1 < chunks.len() { chunk.len().saturating_sub(1) } else { chunk.len() };
                if idx > 0 {
                    ranges.extend(chunks[idx - 1].last().zip(chunk.first()).map(|(a, b)| (*a, *b)));
                }
                singles.extend_from_slice(chunk.get(usize::from(idx > 0)..hi).unwrap_or_default());
            }
            res.push(Tok::Class { negate, singles, ranges });
        } else if c != '*' {
            res.push(Tok::Lit(c));
        }
    }
    res
}

fn tok_matches(t: &Tok, c: char) -> bool {
    match t {
        Tok::Lit(l) => *l == c,
        Tok::Any => true,
        Tok::Never | Tok::Star => false,
        Tok::Class { negate, singles, ranges } => {
            let hit = singles.contains(&c) || ranges.iter().any(|(a, b)| *a <= c && c <= *b);
            hit != *negate
        }
    }
}

/// `fnmatch.fnmatch(name, pat)` (POSIX: case-sensitive).
fn fnmatch(name: &str, pat: &str) -> bool {
    let toks = fn_translate(&pat.chars().collect::<Vec<_>>());
    let s: Vec<char> = name.chars().collect();
    let (mut ti, mut si) = (0usize, 0usize);
    let mut back: Option<(usize, usize)> = None;
    loop {
        if ti < toks.len() && matches!(toks[ti], Tok::Star) {
            back = Some((ti, si));
            ti += 1;
            continue;
        }
        if si == s.len() && ti == toks.len() {
            return true;
        }
        if ti < toks.len() && si < s.len() && tok_matches(&toks[ti], s[si]) {
            ti += 1;
            si += 1;
            continue;
        }
        match back {
            Some((bt, bs)) if bs < s.len() => {
                back = Some((bt, bs + 1));
                ti = bt + 1;
                si = bs + 1;
            }
            _ => return false,
        }
    }
}

fn match_any(relpath: &str, patterns: &[String]) -> bool {
    let relpath = relpath.replace('\\', "/");
    for pat in patterns {
        let pat = pat.replace('\\', "/");
        let pat = pat.trim_matches(py_isspace);
        if pat.is_empty() {
            continue;
        }
        if fnmatch(&relpath, pat) {
            return true;
        }
        let stem = pat.trim_end_matches('/');
        if relpath == stem || relpath.starts_with(&format!("{stem}/")) || fnmatch(&relpath, &format!("{stem}/*")) {
            return true;
        }
    }
    false
}

// ===========================================================================
// Metadata model
// ===========================================================================

#[derive(Clone, Debug)]
struct FileEntry {
    path: String,
    size: i64,
    mtime: Value,
}

impl FileEntry {
    fn to_dict(&self) -> Value {
        json!({"path": self.path, "size": self.size, "mtime": self.mtime})
    }

    fn to_object(&self) -> Value {
        json!({"$object": "FileEntry", "attrs": {"path": self.path, "size": self.size, "mtime": self.mtime}})
    }

    fn from_dict(data: &Value) -> R<FileEntry> {
        let Value::Object(d) = data else {
            return Err(Error::Py("AttributeError", format!("'{}' object has no attribute 'get'", py_type_name(data))));
        };
        Ok(FileEntry {
            path: py_str(d.get("path").unwrap_or(&Value::String(String::new()))),
            size: py_int(d.get("size").unwrap_or(&int_value(0)))?,
            mtime: float_value(py_float(d.get("mtime").unwrap_or(&float_value(0.0)))?),
        })
    }
}

#[derive(Clone, Debug, Default)]
struct Meta {
    version: i64,
    created_at: String,
    algorithm: String,
    level: i64,
    original_size: i64,
    content_hash: String,
    file_count: i64,
    files: Vec<FileEntry>,
    source: Map<String, Value>,
    owner: Map<String, Value>,
    compressed_size: Option<i64>,
    archive_name: String,
}

impl Meta {
    fn new(algorithm: &str, level: i64) -> Meta {
        Meta { version: FORMAT_VERSION, algorithm: algorithm.into(), level, ..Meta::default() }
    }

    fn to_dict(&self) -> Value {
        json!({
            "format": "bfr2",
            "version": self.version,
            "created_at": self.created_at,
            "compression": {"algorithm": self.algorithm, "level": self.level},
            "original_size": self.original_size,
            "content_hash": self.content_hash,
            "file_count": self.file_count,
            "files": self.files.iter().map(FileEntry::to_dict).collect::<Vec<_>>(),
            "source": self.source,
            "owner": self.owner,
        })
    }

    fn to_object(&self) -> Value {
        json!({"$object": "BackupMetadata", "attrs": {
            "version": self.version,
            "created_at": self.created_at,
            "algorithm": self.algorithm,
            "level": self.level,
            "original_size": self.original_size,
            "content_hash": self.content_hash,
            "file_count": self.file_count,
            "files": self.files.iter().map(FileEntry::to_object).collect::<Vec<_>>(),
            "source": self.source,
            "owner": self.owner,
            "compressed_size": self.compressed_size,
            "archive_name": self.archive_name,
        }})
    }

    fn json_bytes(&self) -> Vec<u8> {
        let mut s = String::new();
        py_json_dumps(&self.to_dict(), &mut s);
        s.into_bytes()
    }

    fn from_dict(data: &Value) -> R<Meta> {
        let Value::Object(d) = data else {
            return Err(Error::Py("AttributeError", format!("'{}' object has no attribute 'get'", py_type_name(data))));
        };
        let empty = Value::Object(Map::new());
        let compression = d.get("compression").unwrap_or(&empty);
        let compression = if truthy(compression) { compression } else { &empty };
        let Value::Object(compression) = compression else {
            return Err(Error::Py(
                "AttributeError",
                format!("'{}' object has no attribute 'get'", py_type_name(compression)),
            ));
        };
        let no_files = Value::Array(Vec::new());
        let files_v = d.get("files").unwrap_or(&no_files);
        let files_v = if truthy(files_v) { files_v } else { &no_files };
        let file_items: Vec<Value> = match files_v {
            Value::Array(a) => a.clone(),
            Value::Object(o) => o.keys().map(|k| Value::String(k.clone())).collect(),
            Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
            other => {
                return Err(Error::Py("TypeError", format!("object of type '{}' has no len()", py_type_name(other))));
            }
        };
        let str_or = |v: Option<&Value>, default: &str| v.map_or_else(|| default.to_string(), py_str);
        let version = py_int(d.get("version").unwrap_or(&int_value(FORMAT_VERSION)))?;
        let created_at = str_or(d.get("created_at"), "");
        let algorithm = str_or(compression.get("algorithm"), "zstd");
        let level = py_int(compression.get("level").unwrap_or(&int_value(3)))?;
        let original_size = py_int(d.get("original_size").unwrap_or(&int_value(0)))?;
        let content_hash = str_or(d.get("content_hash"), "");
        let file_count = py_int(d.get("file_count").unwrap_or(&int_value(file_items.len() as i64)))?;
        let files = file_items.iter().map(FileEntry::from_dict).collect::<R<Vec<_>>>()?;
        Ok(Meta {
            version,
            created_at,
            algorithm,
            level,
            original_size,
            content_hash,
            file_count,
            files,
            source: py_dict(d.get("source").unwrap_or(&empty))?,
            owner: py_dict(d.get("owner").unwrap_or(&empty))?,
            compressed_size: None,
            archive_name: String::new(),
        })
    }
}

/// `datetime.now(timezone.utc).isoformat(timespec="seconds")`.
fn utc_now_iso() -> String {
    let secs = pinned::now_secs().floor() as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}+00:00", rem / 3600, rem % 3600 / 60, rem % 60)
}

// ===========================================================================
// Algorithms and levels
// ===========================================================================

/// Every supported compression algorithm, in code order.
pub fn supported_algorithms() -> Result<Vec<String>, String> {
    Ok(ALGORITHMS.iter().map(|a| (*a).to_string()).collect())
}

fn level_range(algorithm: &str) -> (i64, i64, i64) {
    match algorithm {
        "zstd" => (1, 22, 3),
        "brotli" => (0, 11, 3),
        "gzip" => (0, 9, 6),
        _ => (0, 0, 0),
    }
}

/// Clamp a compression level to the algorithm's range (its default when `None`).
pub fn normalize_level(algorithm: String, level: Option<i64>) -> Result<i64, String> {
    let (lo, hi, default) = level_range(&algorithm);
    Ok(level.map_or(default, |l| l.clamp(lo, hi.max(lo))))
}

fn norm_algorithm(algorithm: Option<&str>) -> R<String> {
    let raw = algorithm.unwrap_or("");
    let mut name = raw.trim_matches(py_isspace).to_lowercase();
    if name == "zstandard" || name == "zst" {
        name = "zstd".into();
    }
    if name == "gz" {
        name = "gzip".into();
    }
    if !ALGORITHMS.contains(&name.as_str()) {
        let shown = algorithm.map_or_else(|| "None".to_string(), str::to_string);
        return Err(fmt_err(format!("Unknown compression algorithm '{shown}'; supported: {}", ALGORITHMS.join(", "))));
    }
    Ok(name)
}

/// Canonical algorithm name (aliases `zstandard`, `zst`, `gz`), or `FormatError`.
pub fn normalize_algorithm(algorithm: Option<String>) -> Result<String, String> {
    norm_algorithm(algorithm.as_deref()).map_err(Error::into_string)
}

fn code_of(algorithm: &str) -> u8 {
    ALGORITHMS.iter().position(|a| *a == algorithm).unwrap_or(0) as u8
}

/// Whether the file starts with the BFR2 magic.
pub fn is_bfr2(path: std::path::PathBuf) -> Result<bool, String> {
    let mut magic = [0u8; 4];
    let Ok(mut f) = File::open(&path) else {
        return Ok(false);
    };
    let mut got = 0;
    while got < 4 {
        match f.read(&mut magic[got..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => got += n,
        }
    }
    Ok(got == 4 && &magic == MAGIC)
}

/// Best-effort codec detection for legacy (headerless) blobs.
pub fn sniff_algorithm(data: Vec<u8>) -> Result<Option<String>, String> {
    Ok(if data.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        Some("zstd".into())
    } else if data.starts_with(&[0x1f, 0x8b]) {
        Some("gzip".into())
    } else {
        None
    })
}

// ===========================================================================
// Codecs
// ===========================================================================

fn compress<Rd: Read, W: Write>(src: &mut Rd, dst: &mut W, algorithm: &str, level: i64) -> R<()> {
    let io = |e: std::io::Error| Error::Py("OSError", e.to_string());
    match algorithm {
        "zstd" => {
            let mut enc = zstd::stream::Encoder::new(dst, level as i32).map_err(io)?;
            std::io::copy(src, &mut enc).map_err(io)?;
            enc.finish().map_err(io)?;
        }
        "brotli" => {
            let mut enc = brotli::CompressorWriter::new(dst, CHUNK_SIZE, level as u32, 22);
            std::io::copy(src, &mut enc).map_err(io)?;
            enc.flush().map_err(io)?;
        }
        "gzip" => {
            // gzip.GzipFile(fileobj=<payload.bin>, compresslevel=level or 6)
            let level = if level == 0 { 6 } else { level };
            let xfl = match level {
                9 => 2u8,
                1 => 4,
                _ => 0,
            };
            let mtime = (pinned::now_secs() as u32).to_le_bytes();
            dst.write_all(&[0x1f, 0x8b, 8, 8]).map_err(io)?;
            dst.write_all(&mtime).map_err(io)?;
            dst.write_all(&[xfl, 255]).map_err(io)?;
            dst.write_all(b"payload.bin\0").map_err(io)?;
            let mut crc = flate2::Crc::new();
            let mut enc = flate2::write::DeflateEncoder::new(&mut *dst, flate2::Compression::new(level as u32));
            let mut buf = vec![0u8; CHUNK_SIZE];
            loop {
                let n = src.read(&mut buf).map_err(io)?;
                if n == 0 {
                    break;
                }
                crc.update(&buf[..n]);
                enc.write_all(&buf[..n]).map_err(io)?;
            }
            enc.finish().map_err(io)?;
            dst.write_all(&crc.sum().to_le_bytes()).map_err(io)?;
            dst.write_all(&crc.amount().to_le_bytes()).map_err(io)?;
        }
        _ => {
            std::io::copy(src, dst).map_err(io)?;
        }
    }
    Ok(())
}

fn decompress<Rd: Read, W: Write>(src: &mut Rd, dst: &mut W, algorithm: &str) -> R<()> {
    let io = |e: std::io::Error| Error::Py("OSError", e.to_string());
    match algorithm {
        "zstd" => {
            use zstd::stream::raw::{InBuffer, Operation, OutBuffer};
            let mut dec = zstd::stream::raw::Decoder::new().map_err(io)?;
            let mut inbuf = vec![0u8; CHUNK_SIZE];
            let mut outbuf = vec![0u8; CHUNK_SIZE];
            loop {
                let n = src.read(&mut inbuf).map_err(io)?;
                if n == 0 {
                    break;
                }
                let mut input = InBuffer::around(&inbuf[..n]);
                while input.pos() < n {
                    let mut out = OutBuffer::around(&mut outbuf[..]);
                    dec.run(&mut input, &mut out).map_err(|e| {
                        Error::Py("bonfire_ref.bfr._bridge_errors.ZstdError", format!("zstd decompressor error: {e}"))
                    })?;
                    let produced = out.pos();
                    dst.write_all(&outbuf[..produced]).map_err(io)?;
                }
            }
        }
        "brotli" => {
            let alloc = || brotli::enc::StandardAlloc::default();
            let mut state = brotli::BrotliState::new(alloc(), alloc(), alloc());
            let mut inbuf = vec![0u8; CHUNK_SIZE];
            let mut outbuf = vec![0u8; CHUNK_SIZE];
            let fail = || Error::Py("bonfire_ref.bfr._bridge_errors.error", "brotli: decoder failed".into());
            loop {
                let n = src.read(&mut inbuf).map_err(io)?;
                if n == 0 {
                    break;
                }
                let (mut avail_in, mut in_off, mut total) = (n, 0usize, 0usize);
                loop {
                    let (mut avail_out, mut out_off) = (outbuf.len(), 0usize);
                    let result = brotli::BrotliDecompressStream(
                        &mut avail_in,
                        &mut in_off,
                        &inbuf[..n],
                        &mut avail_out,
                        &mut out_off,
                        &mut outbuf,
                        &mut total,
                        &mut state,
                    );
                    dst.write_all(&outbuf[..out_off]).map_err(io)?;
                    match result {
                        brotli::BrotliResult::NeedsMoreOutput => continue,
                        brotli::BrotliResult::ResultFailure => return Err(fail()),
                        _ => break,
                    }
                }
                if avail_in != 0 {
                    return Err(fail());
                }
            }
        }
        "gzip" => gunzip(src, dst)?,
        _ => {
            std::io::copy(src, dst).map_err(io)?;
        }
    }
    Ok(())
}

/// A reader that can push bytes back (CPython's `_PaddedFile.prepend`).
struct Prepend<'a, Rd: Read> {
    inner: &'a mut Rd,
    pending: Vec<u8>,
}

impl<Rd: Read> Prepend<'_, Rd> {
    fn read_upto(&mut self, n: usize) -> R<Vec<u8>> {
        let mut out = Vec::with_capacity(n);
        let take = n.min(self.pending.len());
        out.extend(self.pending.drain(..take));
        while out.len() < n {
            let mut buf = vec![0u8; n - out.len()];
            let got = self.inner.read(&mut buf).map_err(|e| Error::Py("OSError", e.to_string()))?;
            if got == 0 {
                break;
            }
            out.extend_from_slice(&buf[..got]);
        }
        Ok(out)
    }

    fn read_exact(&mut self, n: usize) -> R<Vec<u8>> {
        let b = self.read_upto(n)?;
        if b.len() < n {
            return Err(gz_eof());
        }
        Ok(b)
    }

    fn prepend(&mut self, data: &[u8]) {
        let mut v = data.to_vec();
        v.append(&mut self.pending);
        self.pending = v;
    }
}

fn gz_eof() -> Error {
    Error::Py("EOFError", "Compressed file ended before the end-of-stream marker was reached".into())
}

/// `gzip.GzipFile(mode="rb").read()`: multi-member, zero padding, CRC/size checks.
fn gunzip<Rd: Read, W: Write>(src: &mut Rd, dst: &mut W) -> R<()> {
    let io = |e: std::io::Error| Error::Py("OSError", e.to_string());
    let bad = |m: String| Error::Py("bonfire_ref.bfr._bridge_errors.BadGzipFile", m);
    let mut fp = Prepend { inner: src, pending: Vec::new() };
    loop {
        let magic = fp.read_upto(2)?;
        if magic.is_empty() {
            return Ok(());
        }
        if magic != [0x1f, 0x8b] {
            return Err(bad(format!("Not a gzipped file ({})", py_bytes_repr(&magic))));
        }
        let head = fp.read_exact(8)?;
        if head[0] != 8 {
            return Err(bad("Unknown compression method".into()));
        }
        let flag = head[1];
        if flag & 4 != 0 {
            let len = fp.read_exact(2)?;
            fp.read_exact(usize::from(u16::from_le_bytes([len[0], len[1]])))?;
        }
        for bit in [8u8, 16] {
            if flag & bit != 0 {
                loop {
                    let b = fp.read_upto(1)?;
                    if b.is_empty() || b[0] == 0 {
                        break;
                    }
                }
            }
        }
        if flag & 2 != 0 {
            fp.read_exact(2)?;
        }
        let mut d = flate2::Decompress::new(false);
        let mut crc = flate2::Crc::new();
        let mut out = vec![0u8; CHUNK_SIZE];
        let mut buf: Vec<u8> = Vec::new();
        let mut pos = 0usize;
        loop {
            if pos >= buf.len() {
                buf = fp.read_upto(128 * 1024)?;
                pos = 0;
                if buf.is_empty() {
                    return Err(gz_eof());
                }
            }
            let (before_in, before_out) = (d.total_in(), d.total_out());
            let status = d.decompress(&buf[pos..], &mut out, flate2::FlushDecompress::None).map_err(|e| {
                Error::Py(
                    "bonfire_ref.bfr._bridge_errors.zlib_error",
                    format!("Error -3 while decompressing data: {e}"),
                )
            })?;
            pos += (d.total_in() - before_in) as usize;
            let produced = (d.total_out() - before_out) as usize;
            crc.update(&out[..produced]);
            dst.write_all(&out[..produced]).map_err(io)?;
            if status == flate2::Status::StreamEnd {
                let rest = buf[pos..].to_vec();
                fp.prepend(&rest);
                break;
            }
        }
        let trailer = fp.read_exact(8)?;
        let stored_crc = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
        let isize = u32::from_le_bytes([trailer[4], trailer[5], trailer[6], trailer[7]]);
        if stored_crc != crc.sum() {
            return Err(bad(format!("CRC check failed {stored_crc:#x} != {:#x}", crc.sum())));
        }
        if isize != crc.amount() {
            return Err(bad("Incorrect length of data produced".into()));
        }
        loop {
            let c = fp.read_upto(1)?;
            if c.first() != Some(&0) {
                fp.prepend(&c);
                break;
            }
        }
    }
}

/// Decompress a whole in-memory payload.
pub fn decompress_bytes(data: Vec<u8>, algorithm: String) -> Result<Vec<u8>, String> {
    decompress_vec(&data, &algorithm).map_err(Error::into_string)
}

fn decompress_vec(data: &[u8], algorithm: &str) -> R<Vec<u8>> {
    let algorithm = norm_algorithm(Some(algorithm))?;
    let mut out = Vec::new();
    decompress(&mut &data[..], &mut out, &algorithm)?;
    Ok(out)
}

// ===========================================================================
// Files to back up
// ===========================================================================

/// Every entry under `dir` in `sorted(dir.rglob("*"))` order (by path components);
/// symlinked directories are listed but not entered.
fn rglob_sorted(dir: &Path) -> Vec<Vec<String>> {
    fn walk(dir: &Path, rel: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            rel.push(entry.file_name().to_string_lossy().into_owned());
            out.push(rel.clone());
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                walk(&entry.path(), rel, out);
            }
            rel.pop();
        }
    }
    let mut out = Vec::new();
    walk(dir, &mut Vec::new(), &mut out);
    out.sort();
    out
}

fn backup_files(source_dir: &Path, include: &[String], exclude: &[String]) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    for parts in rglob_sorted(source_dir) {
        let rel = parts.join("/");
        let path = source_dir.join(&rel);
        let is_link = std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink());
        if is_link || !path.is_file() {
            continue;
        }
        if !include.is_empty() && !match_any(&rel, include) {
            continue;
        }
        if !exclude.is_empty() && match_any(&rel, exclude) {
            continue;
        }
        out.push((path, rel));
    }
    out
}

/// Regular files under `source_dir` matching the include/exclude globs.
pub fn iter_backup_files(
    source_dir: std::path::PathBuf,
    include: Option<Vec<String>>,
    exclude: Option<Vec<String>>,
) -> Result<Vec<std::path::PathBuf>, String> {
    let (inc, exc) = (include.unwrap_or_default(), exclude.unwrap_or_default());
    Ok(backup_files(&source_dir, &inc, &exc).into_iter().map(|(p, _)| p).collect())
}

// ===========================================================================
// Tar writing (CPython tarfile, PAX format)
// ===========================================================================

/// `uname`/`gname` from the password and group databases.
fn db_name(file: &str, id: u32) -> String {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                let f: Vec<&str> = line.split(':').collect();
                (f.len() >= 3 && f[2].parse::<u32>().ok() == Some(id)).then(|| f[0].to_string())
            })
        })
        .unwrap_or_default()
}

struct StatInfo {
    mode: u32,
    uid: u32,
    gid: u32,
    size: u64,
    mtime: f64,
    nlink: u64,
    inode: (u64, u64),
}

#[cfg(unix)]
fn stat_info(path: &Path) -> std::io::Result<StatInfo> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::symlink_metadata(path)?;
    Ok(StatInfo {
        mode: m.mode(),
        uid: m.uid(),
        gid: m.gid(),
        size: m.size(),
        mtime: m.mtime() as f64 + m.mtime_nsec() as f64 * 1e-9,
        nlink: m.nlink(),
        inode: (m.ino(), m.dev()),
    })
}

#[cfg(not(unix))]
fn stat_info(path: &Path) -> std::io::Result<StatInfo> {
    let m = std::fs::symlink_metadata(path)?;
    let mtime = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs() as f64 + f64::from(d.subsec_nanos()) * 1e-9);
    let mode = if m.permissions().readonly() { 0o100_444 } else { 0o100_666 };
    Ok(StatInfo { mode, uid: 0, gid: 0, size: m.len(), mtime, nlink: 1, inode: (0, 0) })
}

/// `stn(s, length, "ascii", "replace")`.
fn stn_ascii(s: &str, length: usize) -> Vec<u8> {
    let mut b: Vec<u8> = s.chars().map(|c| if c.is_ascii() { c as u8 } else { b'?' }).collect();
    b.resize(length, 0);
    b
}

/// `itn(n, digits)` for the values PAX format allows in the ustar header.
fn itn(n: u64, digits: usize) -> Vec<u8> {
    let mut b = format!("{n:0width$o}", width = digits - 1).into_bytes();
    b.push(0);
    b
}

struct HeaderInfo<'a> {
    name: &'a str,
    mode: u64,
    uid: u64,
    gid: u64,
    size: u64,
    mtime: u64,
    typeflag: u8,
    linkname: &'a str,
    uname: &'a str,
    gname: &'a str,
}

fn ustar_header(h: &HeaderInfo<'_>) -> Vec<u8> {
    let mut b = Vec::with_capacity(BLOCK);
    b.extend(stn_ascii(h.name, 100));
    b.extend(itn(h.mode & 0o7777, 8));
    b.extend(itn(h.uid, 8));
    b.extend(itn(h.gid, 8));
    b.extend(itn(h.size, 12));
    b.extend(itn(h.mtime, 12));
    b.extend(b"        ");
    b.push(h.typeflag);
    b.extend(stn_ascii(h.linkname, 100));
    b.extend(b"ustar\x0000");
    b.extend(stn_ascii(h.uname, 32));
    b.extend(stn_ascii(h.gname, 32));
    b.extend([0u8; 16]);
    b.extend([0u8; 155]);
    b.resize(BLOCK, 0);
    let chksum: u32 = 256 + b[..148].iter().chain(&b[156..]).map(|x| u32::from(*x)).sum::<u32>();
    let field = format!("{chksum:06o}\0");
    b[148..155].copy_from_slice(field.as_bytes());
    b
}

fn padded(mut data: Vec<u8>) -> Vec<u8> {
    let rem = data.len() % BLOCK;
    if rem != 0 {
        data.resize(data.len() + BLOCK - rem, 0);
    }
    data
}

/// `_create_pax_generic_header`.
fn pax_header(records: &[(&str, String)]) -> Vec<u8> {
    let mut body = Vec::new();
    for (key, value) in records {
        let l = key.len() + value.len() + 3;
        let mut p = 0usize;
        loop {
            let n = l + p.to_string().len();
            if n == p {
                break;
            }
            p = n;
        }
        body.extend(format!("{p} {key}={value}\n").into_bytes());
    }
    let mut out = ustar_header(&HeaderInfo {
        name: "././@PaxHeader",
        mode: 0,
        uid: 0,
        gid: 0,
        size: body.len() as u64,
        mtime: 0,
        typeflag: b'x',
        linkname: "",
        uname: "",
        gname: "",
    });
    out.extend(padded(body));
    out
}

/// Python's `round()` (half to even).
fn py_round(f: f64) -> i64 {
    let r = f.round();
    if (f - f.trunc()).abs() == 0.5 && r % 2.0 != 0.0 { (r - f.signum()) as i64 } else { r as i64 }
}

/// Write the tar payload of `files` exactly like `tarfile.open(path, "w")` + `add(...)`.
fn write_tar(files: &[(PathBuf, String)], out: &mut impl Write) -> R<Vec<FileEntry>> {
    let io = |e: std::io::Error| Error::Py("OSError", e.to_string());
    let mut offset = 0usize;
    let mut inodes: HashMap<(u64, u64), String> = HashMap::new();
    let mut names: HashMap<(bool, u32), String> = HashMap::new();
    let mut entries = Vec::with_capacity(files.len());
    for (path, rel) in files {
        let st = std::fs::metadata(path).map_err(|e| os_error(&e, path))?;
        let follow = stat_info(path).map_err(|e| os_error(&e, path))?;
        entries.push(FileEntry { path: rel.clone(), size: st.len() as i64, mtime: float_value(follow.mtime) });
        let (mut typeflag, mut linkname, mut size) = (b'0', String::new(), follow.size);
        if follow.nlink > 1
            && let Some(first) = inodes.get(&follow.inode)
            && first != rel
        {
            typeflag = b'1';
            linkname = first.clone();
            size = 0;
        } else if follow.inode.0 != 0 {
            inodes.insert(follow.inode, rel.clone());
        }
        let uname = names.entry((true, follow.uid)).or_insert_with(|| db_name("/etc/passwd", follow.uid)).clone();
        let gname = names.entry((false, follow.gid)).or_insert_with(|| db_name("/etc/group", follow.gid)).clone();
        let mut pax: Vec<(&str, String)> = Vec::new();
        for (key, value, limit) in
            [("path", rel.as_str(), 100), ("linkpath", &linkname, 100), ("uname", &uname, 32), ("gname", &gname, 32)]
        {
            if !value.is_ascii() || value.chars().count() > limit {
                pax.push((key, value.to_string()));
            }
        }
        let mut numbers = [("uid", u64::from(follow.uid), 8u32), ("gid", u64::from(follow.gid), 8), ("size", size, 12)]
            .map(|(k, v, digits)| {
                if v >= 8u64.pow(digits - 1) {
                    pax.push((k, v.to_string()));
                    (k, 0)
                } else {
                    (k, v)
                }
            });
        let mtime_int = py_round(follow.mtime);
        let mtime_field = if (0..8i64.pow(11)).contains(&mtime_int) { mtime_int as u64 } else { 0 };
        pax.push(("mtime", py_float_repr(follow.mtime)));
        let pax_order = ["path", "linkpath", "uname", "gname", "uid", "gid", "size", "mtime"];
        pax.sort_by_key(|(k, _)| pax_order.iter().position(|o| o == k));
        let mut block = pax_header(&pax);
        numbers.sort_by_key(|(k, _)| *k);
        let get = |k: &str| numbers.iter().find(|(n, _)| *n == k).map_or(0, |(_, v)| *v);
        block.extend(ustar_header(&HeaderInfo {
            name: rel,
            mode: u64::from(follow.mode),
            uid: get("uid"),
            gid: get("gid"),
            size: get("size"),
            mtime: mtime_field,
            typeflag,
            linkname: &linkname,
            uname: &uname,
            gname: &gname,
        }));
        out.write_all(&block).map_err(io)?;
        offset += block.len();
        if typeflag == b'0' {
            let mut f = File::open(path).map_err(|e| os_error(&e, path))?;
            let copied = std::io::copy(&mut (&mut f).take(size), out).map_err(io)?;
            if copied < size {
                return Err(Error::Py("OSError", "unexpected end of data".into()));
            }
            let rem = (size as usize) % BLOCK;
            if rem > 0 {
                out.write_all(&vec![0u8; BLOCK - rem]).map_err(io)?;
            }
            offset += size as usize + if rem > 0 { BLOCK - rem } else { 0 };
        }
    }
    out.write_all(&[0u8; 2 * BLOCK]).map_err(io)?;
    offset += 2 * BLOCK;
    let rem = offset % RECORD;
    if rem > 0 {
        out.write_all(&vec![0u8; RECORD - rem]).map_err(io)?;
    }
    Ok(entries)
}

// ===========================================================================
// Tar reading (CPython tarfile rules)
// ===========================================================================

#[derive(Clone, Debug)]
struct Member {
    name: String,
    mode: i64,
    size: u64,
    mtime: Value,
    typeflag: u8,
    linkname: String,
    offset_data: u64,
}

impl Member {
    fn is_reg(&self) -> bool {
        matches!(self.typeflag, b'0' | 0 | b'7' | b'S')
    }
    fn is_dir(&self) -> bool {
        self.typeflag == b'5'
    }
}

enum HeaderErr {
    Empty,
    Truncated,
    Eof,
    Invalid(&'static str),
    Subsequent(String),
}

fn header_err_text(e: &HeaderErr) -> String {
    match e {
        HeaderErr::Empty => "empty header".into(),
        HeaderErr::Truncated => "truncated header".into(),
        HeaderErr::Eof => "end of file header".into(),
        HeaderErr::Invalid(m) => (*m).into(),
        HeaderErr::Subsequent(m) => m.clone(),
    }
}

fn read_error(msg: impl Into<String>) -> Error {
    Error::Py("bonfire_ref.bfr._bridge_errors.ReadError", msg.into())
}

/// `nti`: a numeric header field.
fn nti(s: &[u8]) -> Result<i64, HeaderErr> {
    if s[0] == 0o200 || s[0] == 0o377 {
        let mut n: i128 = 0;
        for b in &s[1..] {
            n = (n << 8) + i128::from(*b);
        }
        if s[0] == 0o377 {
            n = -((1i128 << (8 * (s.len() - 1))) - n);
        }
        return Ok(n as i64);
    }
    let end = s.iter().position(|b| *b == 0).unwrap_or(s.len());
    let text = std::str::from_utf8(&s[..end]).map_err(|_| HeaderErr::Invalid("invalid header"))?;
    let t = text.trim_matches(|c: char| c.is_ascii_whitespace());
    if t.is_empty() {
        return Ok(0);
    }
    let t = t.replace('_', "");
    i64::from_str_radix(t.strip_prefix("0o").unwrap_or(&t), 8).map_err(|_| HeaderErr::Invalid("invalid header"))
}

/// `nts`: a NUL-terminated string field (UTF-8, lossy).
fn nts(s: &[u8]) -> String {
    let end = s.iter().position(|b| *b == 0).unwrap_or(s.len());
    String::from_utf8_lossy(&s[..end]).into_owned()
}

fn block_len(n: u64) -> u64 {
    n.div_ceil(BLOCK as u64) * BLOCK as u64
}

struct TarReader {
    file: File,
    len: u64,
    offset: u64,
    global_pax: Vec<(String, String)>,
}

impl TarReader {
    fn read_at(&mut self, pos: u64, n: usize) -> Vec<u8> {
        let mut buf = Vec::new();
        if self.file.seek(SeekFrom::Start(pos)).is_ok() {
            let _ = (&mut self.file).take(n as u64).read_to_end(&mut buf);
        }
        buf
    }

    /// `_frombuf` + `_proc_member` at `pos`.
    fn header(&mut self, pos: u64, dircheck: bool) -> Result<(Member, u64), HeaderErr> {
        let buf = self.read_at(pos, BLOCK);
        if buf.is_empty() {
            return Err(HeaderErr::Empty);
        }
        if buf.len() != BLOCK {
            return Err(HeaderErr::Truncated);
        }
        if buf.iter().all(|b| *b == 0) {
            return Err(HeaderErr::Eof);
        }
        let chksum = nti(&buf[148..156])?;
        let unsigned: i64 = 256 + buf[..148].iter().chain(&buf[156..]).map(|b| i64::from(*b)).sum::<i64>();
        let signed: i64 = 256 + buf[..148].iter().chain(&buf[156..]).map(|b| i64::from(*b as i8)).sum::<i64>();
        if chksum != unsigned && chksum != signed {
            return Err(HeaderErr::Invalid("bad checksum"));
        }
        let mut m = Member {
            name: nts(&buf[0..100]),
            mode: nti(&buf[100..108])?,
            size: 0,
            mtime: Value::Null,
            typeflag: buf[156],
            linkname: nts(&buf[157..257]),
            offset_data: pos + BLOCK as u64,
        };
        nti(&buf[108..116])?;
        nti(&buf[116..124])?;
        m.size = nti(&buf[124..136])?.max(0) as u64;
        m.mtime = int_value(nti(&buf[136..148])?);
        nti(&buf[329..337])?;
        nti(&buf[337..345])?;
        let prefix = nts(&buf[345..500]);
        if dircheck && m.typeflag == 0 && m.name.ends_with('/') {
            m.typeflag = b'5';
        }
        if m.is_dir() {
            m.name = m.name.trim_end_matches('/').to_string();
        }
        if !prefix.is_empty() && !matches!(m.typeflag, b'L' | b'K' | b'S') {
            m.name = format!("{prefix}/{}", m.name);
        }
        let data_at = pos + BLOCK as u64;
        match m.typeflag {
            b'L' | b'K' => {
                let long = nts(&self.read_at(data_at, block_len(m.size) as usize));
                let next_pos = data_at + block_len(m.size);
                let (mut next, end) =
                    self.header(next_pos, false).map_err(|e| HeaderErr::Subsequent(header_err_text(&e)))?;
                if m.typeflag == b'L' {
                    next.name = long;
                } else {
                    next.linkname = long;
                }
                if next.is_dir() {
                    next.name = next.name.strip_suffix('/').unwrap_or(&next.name).to_string();
                }
                Ok((next, end))
            }
            b'x' | b'g' | b'X' => {
                let raw = self.read_at(data_at, block_len(m.size) as usize);
                let records = parse_pax(&raw)?;
                let mut pax = if m.typeflag == b'g' { Vec::new() } else { self.global_pax.clone() };
                for (k, v) in records {
                    pax.retain(|(pk, _)| *pk != k);
                    pax.push((k, v));
                }
                if m.typeflag == b'g' {
                    self.global_pax.clone_from(&pax);
                }
                let next_pos = data_at + block_len(m.size);
                let (mut next, mut end) =
                    self.header(next_pos, false).map_err(|e| HeaderErr::Subsequent(header_err_text(&e)))?;
                if m.typeflag != b'g' {
                    apply_pax(&mut next, &pax);
                    if pax.iter().any(|(k, _)| k == "size") {
                        end = next.offset_data;
                        if next.is_reg() || !SUPPORTED.contains(&next.typeflag) {
                            end += block_len(next.size);
                        }
                    }
                }
                Ok((next, end))
            }
            _ => {
                let mut end = data_at;
                if m.is_reg() || !SUPPORTED.contains(&m.typeflag) {
                    end += block_len(m.size);
                }
                let global = self.global_pax.clone();
                apply_pax(&mut m, &global);
                if m.is_dir() {
                    m.name = m.name.trim_end_matches('/').to_string();
                }
                Ok((m, end))
            }
        }
    }

    /// `TarFile.getmembers()` for an archive opened with mode `"r:"`.
    fn members(path: &Path) -> R<Vec<Member>> {
        let file = File::open(path).map_err(|e| os_error(&e, path))?;
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        let mut t = TarReader { file, len, offset: 0, global_pax: Vec::new() };
        let mut out = Vec::new();
        let mut tell = 0u64;
        loop {
            if t.offset != tell && t.offset > t.len {
                return Err(read_error("unexpected end of data"));
            }
            let at = t.offset;
            match t.header(at, true) {
                Ok((m, end)) => {
                    tell = m.offset_data;
                    t.offset = end;
                    out.push(m);
                }
                Err(HeaderErr::Subsequent(msg)) => return Err(read_error(msg)),
                Err(HeaderErr::Empty) if at == 0 => return Err(read_error("empty file")),
                Err(e @ (HeaderErr::Invalid(_) | HeaderErr::Truncated)) if at == 0 => {
                    return Err(read_error(header_err_text(&e)));
                }
                Err(_) => return Ok(out),
            }
        }
    }
}

const SUPPORTED: [u8; 12] = [b'0', 0, b'1', b'2', b'5', b'6', b'7', b'3', b'4', b'L', b'K', b'S'];

fn parse_pax(buf: &[u8]) -> Result<Vec<(String, String)>, HeaderErr> {
    let invalid = || HeaderErr::Invalid("invalid header");
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < buf.len() && buf[pos] != 0 {
        let digits = buf[pos..].iter().take(20).take_while(|b| b.is_ascii_digit()).count();
        if digits == 0 || buf.get(pos + digits) != Some(&b' ') {
            return Err(invalid());
        }
        let length: usize =
            std::str::from_utf8(&buf[pos..pos + digits]).ok().and_then(|s| s.parse().ok()).ok_or_else(invalid)?;
        if length < 5 || pos + length > buf.len() {
            return Err(invalid());
        }
        let end = pos + length - 1;
        let kv = &buf[pos + digits + 1..end];
        let eq = kv.iter().position(|b| *b == b'=').ok_or_else(invalid)?;
        if eq == 0 || buf[end] != b'\n' {
            return Err(invalid());
        }
        out.push((
            String::from_utf8_lossy(&kv[..eq]).into_owned(),
            String::from_utf8_lossy(&kv[eq + 1..]).into_owned(),
        ));
        pos += length;
    }
    Ok(out)
}

fn apply_pax(m: &mut Member, pax: &[(String, String)]) {
    for (k, v) in pax {
        match k.as_str() {
            "path" => m.name.clone_from(v),
            "linkpath" => m.linkname.clone_from(v),
            "size" | "GNU.sparse.size" | "GNU.sparse.realsize" => m.size = v.trim().parse().unwrap_or(0),
            "mtime" => m.mtime = float_value(py_float(&Value::String(v.clone())).unwrap_or(0.0)),
            "GNU.sparse.name" => m.name.clone_from(v),
            _ => {}
        }
    }
}

// ===========================================================================
// Extraction (tarfile.extractall, filter="data")
// ===========================================================================

fn validate_member(m: &Member) -> R<()> {
    let name = m.name.replace('\\', "/");
    if name.starts_with('/') {
        return Err(fmt_err(format!("Archive member has absolute path: {name}")));
    }
    if name.split('/').any(|p| p == "..") {
        return Err(fmt_err(format!("Archive member escapes destination: {name}")));
    }
    Ok(())
}

fn resolve_selection(members: &[Member], selected: Option<&[String]>) -> Vec<Member> {
    let selected = selected.unwrap_or_default();
    if selected.is_empty() {
        return members.iter().filter(|m| m.is_reg() || m.is_dir()).cloned().collect();
    }
    let wanted: Vec<String> = selected
        .iter()
        .filter(|s| !s.trim_matches(py_isspace).is_empty())
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();
    members
        .iter()
        .filter(|m| {
            let name = m.name.replace('\\', "/");
            wanted.iter().any(|sel| name == *sel || name.starts_with(&format!("{sel}/")) || fnmatch(&name, sel))
        })
        .cloned()
        .collect()
}

fn to_system_time(v: &Value) -> Option<std::time::SystemTime> {
    let f = v.as_f64()?;
    if f >= 0.0 {
        Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(f))
    } else {
        std::time::UNIX_EPOCH.checked_sub(std::time::Duration::from_secs_f64(-f))
    }
}

fn set_times(path: &Path, mtime: &Value) -> R<()> {
    if let Some(t) = to_system_time(mtime) {
        let f = File::options().write(true).open(path).or_else(|_| File::open(path)).map_err(|e| os_error(&e, path))?;
        f.set_times(std::fs::FileTimes::new().set_accessed(t).set_modified(t)).map_err(|e| os_error(&e, path))?;
    }
    Ok(())
}

#[cfg(unix)]
fn chmod(path: &Path, mode: u32) -> R<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).map_err(|e| os_error(&e, path))
}

#[cfg(not(unix))]
fn chmod(path: &Path, mode: u32) -> R<()> {
    let mut p = std::fs::metadata(path).map_err(|e| os_error(&e, path))?.permissions();
    p.set_readonly(mode & 0o200 == 0);
    std::fs::set_permissions(path, p).map_err(|e| os_error(&e, path))
}

fn extract_members(tar_path: &Path, members: &[Member], dest: &Path) -> R<()> {
    let mut file = File::open(tar_path).map_err(|e| os_error(&e, tar_path))?;
    let mut dirs: Vec<&Member> = Vec::new();
    for m in members {
        let name = m.name.trim_start_matches('/');
        let target = dest.join(name.trim_end_matches('/'));
        if let Some(parent) = target.parent()
            && !parent.exists()
        {
            std::fs::create_dir_all(parent).map_err(|e| os_error(&e, parent))?;
        }
        if m.is_reg() {
            file.seek(SeekFrom::Start(m.offset_data)).map_err(|e| os_error(&e, tar_path))?;
            let mut out = File::create(&target).map_err(|e| os_error(&e, &target))?;
            let copied = std::io::copy(&mut (&mut file).take(m.size), &mut out).map_err(|e| os_error(&e, &target))?;
            if copied < m.size {
                return Err(read_error("unexpected end of data"));
            }
            drop(out);
            let mut mode = (m.mode as u32) & 0o755;
            if mode & 0o100 == 0 {
                mode &= !0o111;
            }
            chmod(&target, mode | 0o600)?;
            set_times(&target, &m.mtime)?;
        } else if m.is_dir() {
            match std::fs::create_dir(&target) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && target.is_dir() => {}
                Err(e) => return Err(os_error(&e, &target)),
                Ok(()) => {}
            }
            dirs.push(m);
        } else if m.typeflag == b'1' {
            let source = dest.join(&m.linkname);
            if std::fs::hard_link(&source, &target).is_err() {
                std::fs::copy(&source, &target).map_err(|e| os_error(&e, &target))?;
            }
        }
    }
    dirs.sort_by(|a, b| b.name.cmp(&a.name));
    for m in dirs {
        let target = dest.join(m.name.trim_start_matches('/'));
        if target.is_dir() {
            let _ = set_times(&target, &m.mtime);
        }
    }
    Ok(())
}

// ===========================================================================
// Archive I/O
// ===========================================================================

fn mkdir_p(dir: &Path) -> R<()> {
    std::fs::create_dir_all(dir).map_err(|e| os_error(&e, dir))
}

fn parent_of(p: &Path) -> PathBuf {
    match p.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

/// `Path.with_suffix(Path.suffix + ".tmp")`.
fn tmp_path(output: &Path) -> R<PathBuf> {
    let name = output.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if name.is_empty() {
        let shown = if output.as_os_str().is_empty() { ".".to_string() } else { path_str(output) };
        return Err(Error::Py("ValueError", format!("PosixPath({}) has an empty name", py_repr(&shown))));
    }
    Ok(output.with_file_name(format!("{name}.tmp")))
}

fn hash_reader(r: &mut impl Read) -> R<String> {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; CHUNK_SIZE];
    loop {
        let n = r.read(&mut buf).map_err(|e| Error::Py("OSError", e.to_string()))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn hash_file(path: &Path) -> R<String> {
    hash_reader(&mut File::open(path).map_err(|e| os_error(&e, path))?)
}

/// Write header + metadata + payload file atomically (stage `.tmp`, then rename).
fn write_container(output: &Path, meta: &Meta, payload: &Path) -> R<()> {
    let meta_bytes = meta.json_bytes();
    let tmp_out = tmp_path(output)?;
    let mut out = BufWriter::new(File::create(&tmp_out).map_err(|e| os_error(&e, &tmp_out))?);
    let io = |e: std::io::Error| Error::Py("OSError", e.to_string());
    out.write_all(MAGIC).map_err(io)?;
    out.write_all(&[FORMAT_VERSION as u8, code_of(&meta.algorithm), 0, 0]).map_err(io)?;
    out.write_all(&(meta_bytes.len() as u64).to_be_bytes()).map_err(io)?;
    out.write_all(&meta_bytes).map_err(io)?;
    let mut p = File::open(payload).map_err(|e| os_error(&e, payload))?;
    std::io::copy(&mut p, &mut out).map_err(io)?;
    out.flush().map_err(io)?;
    drop(out);
    std::fs::rename(&tmp_out, output).map_err(|e| os_error(&e, output))
}

fn temp_dir(prefix: &str) -> R<tempfile::TempDir> {
    tempfile::Builder::new().prefix(prefix).tempdir().map_err(|e| Error::Py("OSError", e.to_string()))
}

fn compress_file(src: &Path, dst: &Path, algorithm: &str, level: i64) -> R<()> {
    let mut r = BufReader::new(File::open(src).map_err(|e| os_error(&e, src))?);
    let mut w = BufWriter::new(File::create(dst).map_err(|e| os_error(&e, dst))?);
    compress(&mut r, &mut w, algorithm, level)?;
    w.flush().map_err(|e| Error::Py("OSError", e.to_string()))
}

fn build(
    source_dir: &Path,
    output_path: &Path,
    algorithm: Option<&str>,
    level: Option<i64>,
    source: &Value,
    owner: &Value,
    include: &[String],
    exclude: &[String],
) -> R<Meta> {
    let algorithm = norm_algorithm(algorithm.or(Some("zstd")))?;
    let level = normalize_level(algorithm.clone(), level).map_err(|e| Error::Py("ValueError", e))?;
    if !source_dir.is_dir() {
        return Err(fmt_err(format!("Backup source is not a directory: {}", path_str(source_dir))));
    }
    let files = backup_files(source_dir, include, exclude);
    mkdir_p(&parent_of(output_path))?;
    let td = temp_dir("bonfire-bfr-")?;
    let tar_path = td.path().join("payload.tar");
    let payload_path = td.path().join("payload.bin");
    let entries = {
        let mut w = BufWriter::new(File::create(&tar_path).map_err(|e| os_error(&e, &tar_path))?);
        let entries = write_tar(&files, &mut w)?;
        w.flush().map_err(|e| Error::Py("OSError", e.to_string()))?;
        entries
    };
    let original_size = std::fs::metadata(&tar_path).map_err(|e| os_error(&e, &tar_path))?.len() as i64;
    let content_hash = hash_file(&tar_path)?;
    compress_file(&tar_path, &payload_path, &algorithm, level)?;
    let mut meta = Meta::new(&algorithm, level);
    meta.created_at = utc_now_iso();
    meta.original_size = original_size;
    meta.content_hash = content_hash;
    meta.file_count = entries.len() as i64;
    meta.files = entries;
    meta.source = py_dict(source)?;
    meta.owner = py_dict(owner)?;
    write_container(output_path, &meta, &payload_path)?;
    Ok(meta)
}

/// Archive `source_dir` into a BFR2 container at `output_path`.
#[expect(clippy::too_many_arguments, reason = "mirrors the original's keyword arguments")]
pub fn build_backup(
    source_dir: std::path::PathBuf,
    output_path: std::path::PathBuf,
    algorithm: Option<String>,
    level: Option<i64>,
    source: Option<serde_json::Value>,
    owner: Option<serde_json::Value>,
    include: Option<Vec<String>>,
    exclude: Option<Vec<String>>,
) -> Result<serde_json::Value, String> {
    build(
        &source_dir,
        &output_path,
        algorithm.as_deref(),
        level.or(Some(3)),
        &source.unwrap_or(Value::Null),
        &owner.unwrap_or(Value::Null),
        &include.unwrap_or_default(),
        &exclude.unwrap_or_default(),
    )
    .map(|m| m.to_object())
    .map_err(Error::into_string)
}

/// Header fields: (version, code, meta_len) after validation, plus parsed metadata.
fn read_meta(archive_path: &Path) -> R<Meta> {
    let cannot = |e: &std::io::Error| {
        let shown = os_error(e, archive_path);
        fmt_err(format!("Cannot read archive {}: {}", path_str(archive_path), shown.message()))
    };
    let size = std::fs::metadata(archive_path).map_err(|e| cannot(&e))?.len();
    let mut f = File::open(archive_path).map_err(|e| cannot(&e))?;
    let mut header = Vec::with_capacity(HEADER_SIZE as usize);
    (&mut f).take(HEADER_SIZE).read_to_end(&mut header).map_err(|e| cannot(&e))?;
    if header.len() < HEADER_SIZE as usize {
        return Err(fmt_err(format!("File too small to be a BFR2 archive: {}", path_str(archive_path))));
    }
    if &header[..4] != MAGIC {
        return Err(fmt_err(format!("Not a BFR2 archive (bad magic): {}", path_str(archive_path))));
    }
    let (version, code) = (i64::from(header[4]), header[5]);
    if version != FORMAT_VERSION {
        return Err(fmt_err(format!("Unsupported BFR2 version {version} (expected {FORMAT_VERSION})")));
    }
    if usize::from(code) >= ALGORITHMS.len() {
        return Err(fmt_err(format!("Unknown compression code {code}")));
    }
    let meta_len = u64::from_be_bytes(header[8..16].try_into().unwrap_or([0; 8]));
    let mut meta_bytes = Vec::new();
    (&mut f).take(meta_len).read_to_end(&mut meta_bytes).map_err(|e| cannot(&e))?;
    if meta_bytes.len() as u64 != meta_len {
        return Err(fmt_err("Truncated metadata section"));
    }
    let text = String::from_utf8(meta_bytes).map_err(|e| {
        let pos = e.utf8_error().valid_up_to();
        let byte = e.as_bytes()[pos];
        let reason = if (0x80..0xc2).contains(&byte) || byte > 0xf4 {
            "invalid start byte"
        } else {
            "invalid continuation byte"
        };
        Error::Py(
            "bonfire_ref.bfr._bridge_errors.UnicodeDecodeError",
            format!("'utf-8' codec can't decode byte 0x{byte:02x} in position {pos}: {reason}"),
        )
    })?;
    let data = JsonParser::parse(&text)
        .map_err(|m| fmt_err(format!("Corrupt metadata JSON in {}: {m}", path_str(archive_path))))?;
    let mut meta = Meta::from_dict(&data)?;
    meta.version = version;
    meta.algorithm = ALGORITHMS[usize::from(code)].to_string();
    meta.compressed_size = Some(size.saturating_sub(HEADER_SIZE + meta_len) as i64);
    meta.archive_name = archive_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(meta)
}

/// Read BFR2 metadata without needing the compression codec.
pub fn read_metadata(archive_path: std::path::PathBuf) -> Result<serde_json::Value, String> {
    read_meta(&archive_path).map(|m| m.to_object()).map_err(Error::into_string)
}

/// Metadata, or `None` for anything that is not a valid BFR2 container.
pub fn read_metadata_or_none(archive_path: std::path::PathBuf) -> Result<Option<serde_json::Value>, String> {
    match read_meta(&archive_path) {
        Ok(m) => Ok(Some(m.to_object())),
        Err(Error::Format(_)) => Ok(None),
        Err(e) => Err(e.into_string()),
    }
}

/// `_open_tar`: decompress the payload into a temp tar.
fn open_tar(archive_path: &Path) -> R<(tempfile::TempDir, PathBuf)> {
    let meta = read_meta(archive_path)?;
    let td = temp_dir("bonfire-extract-")?;
    let tar_path = td.path().join("payload.tar");
    let run = || -> R<()> {
        let mut src = File::open(archive_path).map_err(|e| os_error(&e, archive_path))?;
        let mut header = [0u8; 16];
        src.read_exact(&mut header).map_err(|e| os_error(&e, archive_path))?;
        let meta_len = u64::from_be_bytes(header[8..16].try_into().unwrap_or([0; 8]));
        src.seek(SeekFrom::Start(HEADER_SIZE + meta_len)).map_err(|e| os_error(&e, archive_path))?;
        let mut dst = BufWriter::new(File::create(&tar_path).map_err(|e| os_error(&e, &tar_path))?);
        decompress(&mut BufReader::new(src), &mut dst, &meta.algorithm)?;
        dst.flush().map_err(|e| Error::Py("OSError", e.to_string()))
    };
    match run() {
        Ok(()) => Ok((td, tar_path)),
        Err(e @ Error::Format(_)) => Err(e),
        Err(e) => Err(fmt_err(format!(
            "Failed to decompress archive {} ({}): {}",
            path_str(archive_path),
            meta.algorithm,
            e.message()
        ))),
    }
}

/// Extract a BFR2 archive (or a subset of paths) into `output_dir`; returns the files written.
pub fn extract_backup(
    archive_path: std::path::PathBuf,
    output_dir: std::path::PathBuf,
    selected_paths: Option<Vec<String>>,
) -> Result<Vec<String>, String> {
    let run = || -> R<Vec<String>> {
        mkdir_p(&output_dir)?;
        let (_td, tar_path) = open_tar(&archive_path)?;
        let members = TarReader::members(&tar_path)?;
        let chosen = resolve_selection(&members, selected_paths.as_deref());
        for m in &chosen {
            validate_member(m)?;
        }
        extract_members(&tar_path, &chosen, &output_dir)?;
        Ok(chosen.iter().filter(|m| m.is_reg()).map(|m| m.name.clone()).collect())
    };
    run().map_err(Error::into_string)
}

fn verify(archive_path: &Path, expected_hash: Option<&str>, deep: bool) -> R<Value> {
    let meta = read_meta(archive_path)?;
    let mut f = File::open(archive_path).map_err(|e| os_error(&e, archive_path))?;
    let file_hash = hash_reader(&mut f)?;
    f.seek(SeekFrom::Start(8)).map_err(|e| os_error(&e, archive_path))?;
    let mut len = [0u8; 8];
    let _ = f.read_exact(&mut len);
    f.seek(SeekFrom::Start(HEADER_SIZE + u64::from_be_bytes(len))).map_err(|e| os_error(&e, archive_path))?;
    let payload_hash = hash_reader(&mut f)?;
    let result = |ok: bool, content_ok: Value, message: String| {
        json!({"$object": "VerifyResult", "attrs": {
            "ok": ok, "file_hash": file_hash, "payload_hash": payload_hash,
            "content_hash": meta.content_hash, "content_ok": content_ok, "message": message,
        }})
    };
    if let Some(expected) = expected_hash.filter(|e| !e.is_empty())
        && expected.to_lowercase() != file_hash
    {
        return Ok(result(false, Value::Null, format!("file hash mismatch: expected {expected}, got {file_hash}")));
    }
    if !deep {
        return Ok(result(true, Value::Null, "ok".into()));
    }
    if meta.content_hash.is_empty() {
        return Ok(result(false, Value::Bool(false), "metadata has no content hash to verify against".into()));
    }
    let actual = match open_tar(archive_path) {
        Ok((_td, tar_path)) => hash_file(&tar_path)?,
        Err(Error::Format(m)) => return Ok(result(false, Value::Bool(false), m)),
        Err(e) => return Err(e),
    };
    if actual == meta.content_hash {
        Ok(result(true, Value::Bool(true), "ok".into()))
    } else {
        Ok(result(
            false,
            Value::Bool(false),
            format!("content hash mismatch: expected {}, got {actual}", meta.content_hash),
        ))
    }
}

/// Verify a BFR2 archive: whole-file hash (shallow), or also the tar content hash (deep).
pub fn verify_archive(
    archive_path: std::path::PathBuf,
    expected_hash: Option<String>,
    deep: bool,
) -> Result<serde_json::Value, String> {
    verify(&archive_path, expected_hash.as_deref(), deep).map_err(Error::into_string)
}

/// Legacy candidates: sniffed codec first, then zstd, brotli, gzip.
fn legacy_candidates(data: &[u8]) -> Vec<&'static str> {
    let mut c: Vec<&'static str> = Vec::new();
    if data.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        c.push("zstd");
    } else if data.starts_with(&[0x1f, 0x8b]) {
        c.push("gzip");
    }
    c.extend(["zstd", "brotli", "gzip"]);
    c
}

fn dedupe(c: &[&'static str]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for x in c {
        if !out.contains(x) {
            out.push(x);
        }
    }
    out
}

fn read_bytes(path: &Path) -> R<Vec<u8>> {
    std::fs::read(path).map_err(|e| os_error(&e, path))
}

fn legacy_bytes(archive_path: &Path) -> R<Vec<u8>> {
    let data = read_bytes(archive_path)?;
    for name in dedupe(&legacy_candidates(&data)) {
        if let Ok(out) = decompress_vec(&data, name) {
            return Ok(out);
        }
    }
    Err(fmt_err(format!("Could not decompress legacy archive {}", path_str(archive_path))))
}

/// Decompress a legacy (headerless) blob into raw tar bytes.
pub fn decompress_legacy_bytes(archive_path: std::path::PathBuf) -> Result<Vec<u8>, String> {
    legacy_bytes(&archive_path).map_err(Error::into_string)
}

fn write_temp_tar(data: &[u8]) -> R<tempfile::NamedTempFile> {
    let mut tmp =
        tempfile::Builder::new().suffix(".tar").tempfile().map_err(|e| Error::Py("OSError", e.to_string()))?;
    tmp.write_all(data).map_err(|e| Error::Py("OSError", e.to_string()))?;
    tmp.flush().map_err(|e| Error::Py("OSError", e.to_string()))?;
    Ok(tmp)
}

/// Extract a legacy (headerless) archive by sniffing the codec.
pub fn extract_legacy(archive_path: std::path::PathBuf, output_dir: std::path::PathBuf) -> Result<Vec<String>, String> {
    let run = || -> R<Vec<String>> {
        let data = read_bytes(&archive_path)?;
        let candidates = legacy_candidates(&data);
        let tar = candidates.iter().find_map(|name| decompress_vec(&data, name).ok());
        let Some(tar) = tar else {
            return Err(fmt_err(format!(
                "Could not decompress legacy archive {} (tried: {})",
                path_str(&archive_path),
                dedupe(&candidates).join(", ")
            )));
        };
        mkdir_p(&output_dir)?;
        let tmp = write_temp_tar(&tar)?;
        let members = TarReader::members(tmp.path())?;
        for m in &members {
            validate_member(m)?;
        }
        extract_members(tmp.path(), &members, &output_dir)?;
        Ok(members.iter().filter(|m| m.is_reg()).map(|m| m.name.clone()).collect())
    };
    run().map_err(Error::into_string)
}

fn tar_file_entries(tar_path: &Path) -> R<Vec<FileEntry>> {
    Ok(TarReader::members(tar_path)?
        .into_iter()
        .filter(Member::is_reg)
        .map(|m| FileEntry { path: m.name.replace('\\', "/"), size: m.size as i64, mtime: m.mtime })
        .collect())
}

/// Metadata for BFR2 archives; synthesized metadata for legacy ones.
pub fn list_backup_contents(archive_path: std::path::PathBuf) -> Result<serde_json::Value, String> {
    let run = || -> R<Meta> {
        if is_bfr2(archive_path.clone()).unwrap_or(false) {
            return read_meta(&archive_path);
        }
        let data = read_bytes(&archive_path)?;
        for name in dedupe(&legacy_candidates(&data)) {
            let Ok(tar) = decompress_vec(&data, name) else {
                continue;
            };
            let tmp = write_temp_tar(&tar)?;
            let files = tar_file_entries(tmp.path())?;
            let mut meta = Meta::new(name, 0);
            meta.version = 1;
            meta.original_size = tar.len() as i64;
            meta.file_count = files.len() as i64;
            meta.files = files;
            meta.compressed_size = Some(data.len() as i64);
            meta.archive_name = archive_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            return Ok(meta);
        }
        Err(fmt_err(format!("Unrecognized legacy archive format: {}", path_str(&archive_path))))
    };
    run().map(|m| m.to_object()).map_err(Error::into_string)
}

fn recompress(
    archive_path: &Path,
    output_path: &Path,
    algorithm: &str,
    level: Option<i64>,
    source: &Value,
    owner: &Value,
) -> R<Meta> {
    let old_meta = match read_meta(archive_path) {
        Ok(m) => Some(m),
        Err(Error::Format(_)) => None,
        Err(e) => return Err(e),
    };
    let (_keep, tar_path): (Box<dyn std::any::Any>, PathBuf) = if is_bfr2(archive_path.to_path_buf()).unwrap_or(false) {
        let (td, p) = open_tar(archive_path)?;
        (Box::new(td), p)
    } else {
        let bytes = legacy_bytes(archive_path)?;
        let td = temp_dir("bonfire-legacy-")?;
        let p = td.path().join("payload.tar");
        std::fs::write(&p, bytes).map_err(|e| os_error(&e, &p))?;
        (Box::new(td), p)
    };
    let algorithm = norm_algorithm(Some(algorithm))?;
    let level = normalize_level(algorithm.clone(), level).map_err(|e| Error::Py("ValueError", e))?;
    mkdir_p(&parent_of(output_path))?;
    let td = temp_dir("bonfire-recompress-")?;
    let payload = td.path().join("payload.bin");
    compress_file(&tar_path, &payload, &algorithm, level)?;
    let mut meta = Meta::new(&algorithm, level);
    if let Some(old) = old_meta {
        meta.created_at = old.created_at;
        meta.content_hash = if old.content_hash.is_empty() { hash_file(&tar_path)? } else { old.content_hash };
        meta.files = old.files;
        meta.file_count = old.file_count;
        meta.source = old.source;
        meta.owner = old.owner;
    } else {
        meta.files = tar_file_entries(&tar_path)?;
        meta.content_hash = hash_file(&tar_path)?;
        meta.file_count = meta.files.len() as i64;
        meta.source = py_dict(source)?;
        meta.owner = py_dict(owner)?;
    }
    meta.original_size = std::fs::metadata(&tar_path).map_err(|e| os_error(&e, &tar_path))?.len() as i64;
    write_container(output_path, &meta, &payload)?;
    Ok(meta)
}

/// Rewrite an archive (BFR2 or legacy) with a different codec; the tar payload is kept
/// byte-for-byte, so the content hash stays stable.
pub fn recompress_archive(
    archive_path: std::path::PathBuf,
    output_path: std::path::PathBuf,
    algorithm: String,
    level: Option<i64>,
    source: Option<serde_json::Value>,
    owner: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    recompress(
        &archive_path,
        &output_path,
        &algorithm,
        level,
        &source.unwrap_or(Value::Null),
        &owner.unwrap_or(Value::Null),
    )
    .map(|m| m.to_object())
    .map_err(Error::into_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_formats() {
        assert_eq!(py_float_repr(1_700_000_000.123_456), "1700000000.123456");
        assert_eq!(py_float_repr(1e16), "1e+16");
        assert_eq!(py_bytes_repr(&[0x28, 0xb5]), "b'(\\xb5'");
        assert!(fnmatch("b", "[a-c]") && !fnmatch("b", "[!a-c]") && fnmatch("-", "[a-]") && !fnmatch("x", "[]"));
        let err = JsonParser::parse("{not json").unwrap_err();
        assert_eq!(err, "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)");
    }
}
