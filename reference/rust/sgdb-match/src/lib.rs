//! Python bindings for `bonfire_ref/sgdb_match/`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

#![allow(clippy::too_many_arguments)]
// Without the module (a front door links the crate as a plain library) nothing calls these.
#![cfg_attr(not(feature = "python-module"), allow(dead_code, unused_imports))]

use pyo3::prelude::*;

pub mod js;
pub mod port;
pub mod pyconv;
pub mod pynum;

#[allow(unused_imports)]
use pynum::Num;

fn error(message: String) -> PyErr {
    use pyo3::exceptions as e;
    const ORIGINAL_PACKAGES: &[&str] = &["bonfire_ref"];
    /// `Err("Kind: text")` for a `Kind` the match below does not know: a built-in exception's name or
    /// `package.module.Class`, called with the text. None when it names no `Exception` subclass or the
    /// class cannot be made from the text alone (its constructor takes more arguments).
    fn named_error(kind: &str, text: &str) -> Option<PyErr> {
        Python::attach(|py| {
            // Each dotted part must be a Python identifier, by Python's own rules (`str.isidentifier`).
            let identifier = |part: &str| {
                pyo3::types::PyString::new(py, part)
                    .call_method0("isidentifier")
                    .and_then(|ok| ok.extract::<bool>())
                    .unwrap_or(false)
            };
            if !kind.split('.').all(identifier) {
                return None;
            }
            let (module, name) = kind.rsplit_once('.').unwrap_or(("builtins", kind));
            let target_mod = if module == "builtins" {
                py.import("builtins").ok()?.into_any()
            } else {
                let sys_modules = py.import("sys").ok()?.getattr("modules").ok()?;
                let top = module.split('.').next().unwrap_or(module);
                match sys_modules.get_item(module) {
                    Ok(loaded) => loaded,
                    Err(_) if ORIGINAL_PACKAGES.contains(&top) => {
                        py.import(module).ok()?.into_any()
                    }
                    Err(_) => return None,
                }
            };
            let class = target_mod.getattr(name).ok()?;
            let class = class.cast_into::<pyo3::types::PyType>().ok()?;
            if !class
                .is_subclass_of::<pyo3::exceptions::PyException>()
                .ok()?
            {
                return None;
            }
            let value = class.call1((text,)).ok()?;
            if !value.is_instance(&class).ok()? {
                return None;
            }
            Some(PyErr::from_value(value))
        })
    }
    let (kind, text) = message.split_once(": ").unwrap_or(("", message.as_str()));
    let text = text.to_string();
    match kind {
        "TypeError" => e::PyTypeError::new_err(text),
        "KeyError" => e::PyKeyError::new_err(text),
        "IndexError" => e::PyIndexError::new_err(text),
        "OverflowError" => e::PyOverflowError::new_err(text),
        "ZeroDivisionError" => e::PyZeroDivisionError::new_err(text),
        "AttributeError" => e::PyAttributeError::new_err(text),
        "RuntimeError" => e::PyRuntimeError::new_err(text),
        "NotImplementedError" => e::PyNotImplementedError::new_err(text),
        "LookupError" => e::PyLookupError::new_err(text),
        "ArithmeticError" => e::PyArithmeticError::new_err(text),
        "UnicodeError" => e::PyUnicodeError::new_err(text),
        "ValueError" => e::PyValueError::new_err(text),
        _ => named_error(kind, &text).unwrap_or_else(|| e::PyValueError::new_err(message)),
    }
}

fn normalize_title_inner(title: String) -> Result<String, String> {
    let out = port::normalize_title(title)?;
    Ok(out)
}

/// `normalize_title`.
#[pyfunction]
#[pyo3(name = "normalize_title", signature = (title))]
fn normalize_title(title: String) -> PyResult<String> {
    normalize_title_inner(title).map_err(error)
}

fn strip_edition_suffix_inner(normalized: String) -> Result<String, String> {
    let out = port::strip_edition_suffix(normalized)?;
    Ok(out)
}

/// `strip_edition_suffix`.
#[pyfunction]
#[pyo3(name = "strip_edition_suffix", signature = (normalized))]
fn strip_edition_suffix(normalized: String) -> PyResult<String> {
    strip_edition_suffix_inner(normalized).map_err(error)
}

fn fallback_search_term_inner(title: String) -> Result<String, String> {
    let out = port::fallback_search_term(title)?;
    Ok(out)
}

/// `fallback_search_term`.
#[pyfunction]
#[pyo3(name = "fallback_search_term", signature = (title))]
fn fallback_search_term(title: String) -> PyResult<String> {
    fallback_search_term_inner(title).map_err(error)
}

fn title_score_inner(candidate_name: String, target_title: String) -> Result<f64, String> {
    let out = port::title_score(candidate_name, target_title)?;
    Ok(out)
}

/// `title_score`.
#[pyfunction]
#[pyo3(name = "title_score", signature = (candidate_name, target_title))]
fn title_score(candidate_name: String, target_title: String) -> PyResult<f64> {
    title_score_inner(candidate_name, target_title).map_err(error)
}

fn select_best_candidate_inner(
    candidates: Bound<'_, PyAny>,
    target_title: String,
    min_score: Option<f64>,
) -> Result<Option<serde_json::Value>, String> {
    let candidates: serde_json::Value = crate::pyconv::FromPy::from_py(&candidates)?;
    let out = port::select_best_candidate(candidates, target_title, min_score)?;
    Ok(out)
}

/// `select_best_candidate`.
#[pyfunction]
#[pyo3(name = "select_best_candidate", signature = (candidates, target_title, min_score=None))]
fn select_best_candidate(
    py: Python<'_>,
    candidates: Bound<'_, PyAny>,
    target_title: String,
    min_score: Option<f64>,
) -> PyResult<Py<PyAny>> {
    select_best_candidate_inner(candidates, target_title, min_score)
        .map_err(error)
        .and_then(|v| crate::pyconv::ToPy::to_py(&v, py))
}

#[cfg(feature = "python-module")]
#[pymodule]
#[pyo3(name = "_native")]
fn native_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(normalize_title, m)?)?;
    m.add_function(wrap_pyfunction!(strip_edition_suffix, m)?)?;
    m.add_function(wrap_pyfunction!(fallback_search_term, m)?)?;
    m.add_function(wrap_pyfunction!(title_score, m)?)?;
    m.add_function(wrap_pyfunction!(select_best_candidate, m)?)?;
    Ok(())
}
