//! Python bindings for `bonfire_ref/pathres/`: generated from the signatures in `port.rs` by rust-anything.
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

fn normalize_separators_inner(path: String) -> Result<String, String> {
    let out = port::normalize_separators(path)?;
    Ok(out)
}

/// `normalize_separators`.
#[pyfunction]
#[pyo3(name = "normalize_separators", signature = (path))]
fn normalize_separators(path: String) -> PyResult<String> {
    normalize_separators_inner(path).map_err(error)
}

fn resolve_wine_path_inner(
    wine_prefix: Bound<'_, PyAny>,
    windows_path_or_suffix: String,
) -> Result<std::path::PathBuf, String> {
    let wine_prefix: std::path::PathBuf = crate::pyconv::FromPy::from_py(&wine_prefix)?;
    let out = port::resolve_wine_path(wine_prefix, windows_path_or_suffix)?;
    Ok(out)
}

/// `resolve_wine_path`.
#[pyfunction]
#[pyo3(name = "resolve_wine_path", signature = (wine_prefix, windows_path_or_suffix))]
fn resolve_wine_path(
    py: Python<'_>,
    wine_prefix: Bound<'_, PyAny>,
    windows_path_or_suffix: String,
) -> PyResult<Py<PyAny>> {
    resolve_wine_path_inner(wine_prefix, windows_path_or_suffix)
        .map_err(error)
        .and_then(|v| crate::pyconv::ToPy::to_py(&v, py))
}

fn resolve_wine_save_path_inner(
    wine_prefix: Bound<'_, PyAny>,
    windows_suffix: String,
) -> Result<std::path::PathBuf, String> {
    let wine_prefix: std::path::PathBuf = crate::pyconv::FromPy::from_py(&wine_prefix)?;
    let out = port::resolve_wine_save_path(wine_prefix, windows_suffix)?;
    Ok(out)
}

/// `resolve_wine_save_path`.
#[pyfunction]
#[pyo3(name = "resolve_wine_save_path", signature = (wine_prefix, windows_suffix))]
fn resolve_wine_save_path(
    py: Python<'_>,
    wine_prefix: Bound<'_, PyAny>,
    windows_suffix: String,
) -> PyResult<Py<PyAny>> {
    resolve_wine_save_path_inner(wine_prefix, windows_suffix)
        .map_err(error)
        .and_then(|v| crate::pyconv::ToPy::to_py(&v, py))
}

fn resolve_save_path_inner(
    windows_path: String,
    wine_prefix: Option<Bound<'_, PyAny>>,
) -> Result<serde_json::Value, String> {
    let wine_prefix: Option<std::path::PathBuf> = match &wine_prefix {
        None => None,
        Some(v) => Some(crate::pyconv::FromPy::from_py(v)?),
    };
    let out = port::resolve_save_path(windows_path, wine_prefix)?;
    Ok(out)
}

/// `resolve_save_path`.
#[pyfunction]
#[pyo3(name = "resolve_save_path", signature = (windows_path, wine_prefix=None))]
fn resolve_save_path(
    py: Python<'_>,
    windows_path: String,
    wine_prefix: Option<Bound<'_, PyAny>>,
) -> PyResult<Py<PyAny>> {
    resolve_save_path_inner(windows_path, wine_prefix)
        .map_err(error)
        .and_then(|v| crate::pyconv::ToPy::to_py(&v, py))
}

fn resolve_epic_save_path_inner(
    wine_prefix: Bound<'_, PyAny>,
    cloud_save_folder: Option<String>,
) -> Result<Option<std::path::PathBuf>, String> {
    let wine_prefix: std::path::PathBuf = crate::pyconv::FromPy::from_py(&wine_prefix)?;
    let out = port::resolve_epic_save_path(wine_prefix, cloud_save_folder)?;
    Ok(out)
}

/// `resolve_epic_save_path`.
#[pyfunction]
#[pyo3(name = "resolve_epic_save_path", signature = (wine_prefix, cloud_save_folder))]
fn resolve_epic_save_path(
    py: Python<'_>,
    wine_prefix: Bound<'_, PyAny>,
    cloud_save_folder: Option<String>,
) -> PyResult<Py<PyAny>> {
    resolve_epic_save_path_inner(wine_prefix, cloud_save_folder)
        .map_err(error)
        .and_then(|v| crate::pyconv::ToPy::to_py(&v, py))
}

#[cfg(feature = "python-module")]
#[pymodule]
#[pyo3(name = "_native")]
fn native_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(normalize_separators, m)?)?;
    m.add_function(wrap_pyfunction!(resolve_wine_path, m)?)?;
    m.add_function(wrap_pyfunction!(resolve_wine_save_path, m)?)?;
    m.add_function(wrap_pyfunction!(resolve_save_path, m)?)?;
    m.add_function(wrap_pyfunction!(resolve_epic_save_path, m)?)?;
    Ok(())
}
