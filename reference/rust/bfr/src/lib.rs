//! Python bindings for `bonfire_ref/bfr/`: generated from the signatures in `port.rs` by rust-anything.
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
                    Err(_) if ORIGINAL_PACKAGES.contains(&top) => py.import(module).ok()?.into_any(),
                    Err(_) => return None,
                }
            };
            let class = target_mod.getattr(name).ok()?;
            let class = class.cast_into::<pyo3::types::PyType>().ok()?;
            if !class.is_subclass_of::<pyo3::exceptions::PyException>().ok()? {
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

fn supported_algorithms_inner() -> Result<Vec<String>, String> {
    let out = port::supported_algorithms()?;
    Ok(out)
}

/// `supported_algorithms`.
#[pyfunction]
#[pyo3(name = "supported_algorithms", signature = ())]
fn supported_algorithms() -> PyResult<Vec<String>> {
    supported_algorithms_inner().map_err(error)
}

fn normalize_level_inner(algorithm: String, level: Option<i64>) -> Result<i64, String> {
    let out = port::normalize_level(algorithm, level)?;
    Ok(out)
}

/// `normalize_level`.
#[pyfunction]
#[pyo3(name = "normalize_level", signature = (algorithm, level))]
fn normalize_level(algorithm: String, level: Option<i64>) -> PyResult<i64> {
    normalize_level_inner(algorithm, level).map_err(error)
}

fn normalize_algorithm_inner(algorithm: Option<String>) -> Result<String, String> {
    let out = port::normalize_algorithm(algorithm)?;
    Ok(out)
}

/// `normalize_algorithm`.
#[pyfunction]
#[pyo3(name = "normalize_algorithm", signature = (algorithm))]
fn normalize_algorithm(algorithm: Option<String>) -> PyResult<String> {
    normalize_algorithm_inner(algorithm).map_err(error)
}

fn is_bfr2_inner(path: Bound<'_, PyAny>) -> Result<bool, String> {
    let path: std::path::PathBuf = crate::pyconv::FromPy::from_py(&path)?;
    let out = port::is_bfr2(path)?;
    Ok(out)
}

/// `is_bfr2`.
#[pyfunction]
#[pyo3(name = "is_bfr2", signature = (path))]
fn is_bfr2(path: Bound<'_, PyAny>) -> PyResult<bool> {
    is_bfr2_inner(path).map_err(error)
}

fn decompress_bytes_inner(data: Bound<'_, PyAny>, algorithm: String) -> Result<Vec<u8>, String> {
    let data: Vec<u8> = crate::pyconv::FromPy::from_py(&data)?;
    let out = port::decompress_bytes(data, algorithm)?;
    Ok(out)
}

/// `decompress_bytes`.
#[pyfunction]
#[pyo3(name = "decompress_bytes", signature = (data, algorithm))]
fn decompress_bytes(py: Python<'_>, data: Bound<'_, PyAny>, algorithm: String) -> PyResult<Py<PyAny>> {
    decompress_bytes_inner(data, algorithm).map_err(error).and_then(|v| crate::pyconv::ToPy::to_py(&v, py))
}

fn sniff_algorithm_inner(data: Bound<'_, PyAny>) -> Result<Option<String>, String> {
    let data: Vec<u8> = crate::pyconv::FromPy::from_py(&data)?;
    let out = port::sniff_algorithm(data)?;
    Ok(out)
}

/// `sniff_algorithm`.
#[pyfunction]
#[pyo3(name = "sniff_algorithm", signature = (data))]
fn sniff_algorithm(data: Bound<'_, PyAny>) -> PyResult<Option<String>> {
    sniff_algorithm_inner(data).map_err(error)
}

fn iter_backup_files_inner(
    source_dir: Bound<'_, PyAny>,
    include: Option<Bound<'_, PyAny>>,
    exclude: Option<Bound<'_, PyAny>>,
) -> Result<Vec<std::path::PathBuf>, String> {
    let source_dir: std::path::PathBuf = crate::pyconv::FromPy::from_py(&source_dir)?;
    let include: Option<Vec<String>> = match &include {
        None => None,
        Some(v) => Some(crate::pyconv::FromPy::from_py(v)?),
    };
    let exclude: Option<Vec<String>> = match &exclude {
        None => None,
        Some(v) => Some(crate::pyconv::FromPy::from_py(v)?),
    };
    let out = port::iter_backup_files(source_dir, include, exclude)?;
    Ok(out)
}

/// `iter_backup_files`.
#[pyfunction]
#[pyo3(name = "iter_backup_files", signature = (source_dir, include=None, exclude=None))]
fn iter_backup_files(
    py: Python<'_>,
    source_dir: Bound<'_, PyAny>,
    include: Option<Bound<'_, PyAny>>,
    exclude: Option<Bound<'_, PyAny>>,
) -> PyResult<Py<PyAny>> {
    iter_backup_files_inner(source_dir, include, exclude)
        .map_err(error)
        .and_then(|v| crate::pyconv::ToPy::to_py(&v, py))
}

fn build_backup_inner(
    source_dir: Bound<'_, PyAny>,
    output_path: Bound<'_, PyAny>,
    algorithm: Option<String>,
    level: Option<i64>,
    source: Option<Bound<'_, PyAny>>,
    owner: Option<Bound<'_, PyAny>>,
    include: Option<Bound<'_, PyAny>>,
    exclude: Option<Bound<'_, PyAny>>,
) -> Result<serde_json::Value, String> {
    let source_dir: std::path::PathBuf = crate::pyconv::FromPy::from_py(&source_dir)?;
    let output_path: std::path::PathBuf = crate::pyconv::FromPy::from_py(&output_path)?;
    let source: Option<serde_json::Value> = match &source {
        None => None,
        Some(v) => Some(crate::pyconv::FromPy::from_py(v)?),
    };
    let owner: Option<serde_json::Value> = match &owner {
        None => None,
        Some(v) => Some(crate::pyconv::FromPy::from_py(v)?),
    };
    let include: Option<Vec<String>> = match &include {
        None => None,
        Some(v) => Some(crate::pyconv::FromPy::from_py(v)?),
    };
    let exclude: Option<Vec<String>> = match &exclude {
        None => None,
        Some(v) => Some(crate::pyconv::FromPy::from_py(v)?),
    };
    let out = port::build_backup(source_dir, output_path, algorithm, level, source, owner, include, exclude)?;
    Ok(out)
}

/// `build_backup`.
#[pyfunction]
#[pyo3(name = "build_backup", signature = (source_dir, output_path, *, algorithm=None, level=None, source=None, owner=None, include=None, exclude=None))]
fn build_backup(
    py: Python<'_>,
    source_dir: Bound<'_, PyAny>,
    output_path: Bound<'_, PyAny>,
    algorithm: Option<String>,
    level: Option<i64>,
    source: Option<Bound<'_, PyAny>>,
    owner: Option<Bound<'_, PyAny>>,
    include: Option<Bound<'_, PyAny>>,
    exclude: Option<Bound<'_, PyAny>>,
) -> PyResult<Py<PyAny>> {
    build_backup_inner(source_dir, output_path, algorithm, level, source, owner, include, exclude)
        .map_err(error)
        .and_then(|v| crate::pyconv::ToPy::to_py(&v, py))
}

fn read_metadata_inner(archive_path: Bound<'_, PyAny>) -> Result<serde_json::Value, String> {
    let archive_path: std::path::PathBuf = crate::pyconv::FromPy::from_py(&archive_path)?;
    let out = port::read_metadata(archive_path)?;
    Ok(out)
}

/// `read_metadata`.
#[pyfunction]
#[pyo3(name = "read_metadata", signature = (archive_path))]
fn read_metadata(py: Python<'_>, archive_path: Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    read_metadata_inner(archive_path).map_err(error).and_then(|v| crate::pyconv::ToPy::to_py(&v, py))
}

fn read_metadata_or_none_inner(archive_path: Bound<'_, PyAny>) -> Result<Option<serde_json::Value>, String> {
    let archive_path: std::path::PathBuf = crate::pyconv::FromPy::from_py(&archive_path)?;
    let out = port::read_metadata_or_none(archive_path)?;
    Ok(out)
}

/// `read_metadata_or_none`.
#[pyfunction]
#[pyo3(name = "read_metadata_or_none", signature = (archive_path))]
fn read_metadata_or_none(py: Python<'_>, archive_path: Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    read_metadata_or_none_inner(archive_path).map_err(error).and_then(|v| crate::pyconv::ToPy::to_py(&v, py))
}

fn extract_backup_inner(
    archive_path: Bound<'_, PyAny>,
    output_dir: Bound<'_, PyAny>,
    selected_paths: Option<Bound<'_, PyAny>>,
) -> Result<Vec<String>, String> {
    let archive_path: std::path::PathBuf = crate::pyconv::FromPy::from_py(&archive_path)?;
    let output_dir: std::path::PathBuf = crate::pyconv::FromPy::from_py(&output_dir)?;
    let selected_paths: Option<Vec<String>> = match &selected_paths {
        None => None,
        Some(v) => Some(crate::pyconv::FromPy::from_py(v)?),
    };
    let out = port::extract_backup(archive_path, output_dir, selected_paths)?;
    Ok(out)
}

/// `extract_backup`.
#[pyfunction]
#[pyo3(name = "extract_backup", signature = (archive_path, output_dir, selected_paths=None))]
fn extract_backup(
    archive_path: Bound<'_, PyAny>,
    output_dir: Bound<'_, PyAny>,
    selected_paths: Option<Bound<'_, PyAny>>,
) -> PyResult<Vec<String>> {
    extract_backup_inner(archive_path, output_dir, selected_paths).map_err(error)
}

fn verify_archive_inner(
    archive_path: Bound<'_, PyAny>,
    expected_hash: Option<String>,
    deep: bool,
) -> Result<serde_json::Value, String> {
    let archive_path: std::path::PathBuf = crate::pyconv::FromPy::from_py(&archive_path)?;
    let out = port::verify_archive(archive_path, expected_hash, deep)?;
    Ok(out)
}

/// `verify_archive`.
#[pyfunction]
#[pyo3(name = "verify_archive", signature = (archive_path, expected_hash=None, deep=false))]
fn verify_archive(
    py: Python<'_>,
    archive_path: Bound<'_, PyAny>,
    expected_hash: Option<String>,
    deep: bool,
) -> PyResult<Py<PyAny>> {
    verify_archive_inner(archive_path, expected_hash, deep)
        .map_err(error)
        .and_then(|v| crate::pyconv::ToPy::to_py(&v, py))
}

fn recompress_archive_inner(
    archive_path: Bound<'_, PyAny>,
    output_path: Bound<'_, PyAny>,
    algorithm: String,
    level: Option<i64>,
    source: Option<Bound<'_, PyAny>>,
    owner: Option<Bound<'_, PyAny>>,
) -> Result<serde_json::Value, String> {
    let archive_path: std::path::PathBuf = crate::pyconv::FromPy::from_py(&archive_path)?;
    let output_path: std::path::PathBuf = crate::pyconv::FromPy::from_py(&output_path)?;
    let source: Option<serde_json::Value> = match &source {
        None => None,
        Some(v) => Some(crate::pyconv::FromPy::from_py(v)?),
    };
    let owner: Option<serde_json::Value> = match &owner {
        None => None,
        Some(v) => Some(crate::pyconv::FromPy::from_py(v)?),
    };
    let out = port::recompress_archive(archive_path, output_path, algorithm, level, source, owner)?;
    Ok(out)
}

/// `recompress_archive`.
#[pyfunction]
#[pyo3(name = "recompress_archive", signature = (archive_path, output_path, algorithm, level=None, source=None, owner=None))]
fn recompress_archive(
    py: Python<'_>,
    archive_path: Bound<'_, PyAny>,
    output_path: Bound<'_, PyAny>,
    algorithm: String,
    level: Option<i64>,
    source: Option<Bound<'_, PyAny>>,
    owner: Option<Bound<'_, PyAny>>,
) -> PyResult<Py<PyAny>> {
    recompress_archive_inner(archive_path, output_path, algorithm, level, source, owner)
        .map_err(error)
        .and_then(|v| crate::pyconv::ToPy::to_py(&v, py))
}

fn decompress_legacy_bytes_inner(archive_path: Bound<'_, PyAny>) -> Result<Vec<u8>, String> {
    let archive_path: std::path::PathBuf = crate::pyconv::FromPy::from_py(&archive_path)?;
    let out = port::decompress_legacy_bytes(archive_path)?;
    Ok(out)
}

/// `decompress_legacy_bytes`.
#[pyfunction]
#[pyo3(name = "decompress_legacy_bytes", signature = (archive_path))]
fn decompress_legacy_bytes(py: Python<'_>, archive_path: Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    decompress_legacy_bytes_inner(archive_path).map_err(error).and_then(|v| crate::pyconv::ToPy::to_py(&v, py))
}

fn extract_legacy_inner(archive_path: Bound<'_, PyAny>, output_dir: Bound<'_, PyAny>) -> Result<Vec<String>, String> {
    let archive_path: std::path::PathBuf = crate::pyconv::FromPy::from_py(&archive_path)?;
    let output_dir: std::path::PathBuf = crate::pyconv::FromPy::from_py(&output_dir)?;
    let out = port::extract_legacy(archive_path, output_dir)?;
    Ok(out)
}

/// `extract_legacy`.
#[pyfunction]
#[pyo3(name = "extract_legacy", signature = (archive_path, output_dir))]
fn extract_legacy(archive_path: Bound<'_, PyAny>, output_dir: Bound<'_, PyAny>) -> PyResult<Vec<String>> {
    extract_legacy_inner(archive_path, output_dir).map_err(error)
}

fn list_backup_contents_inner(archive_path: Bound<'_, PyAny>) -> Result<serde_json::Value, String> {
    let archive_path: std::path::PathBuf = crate::pyconv::FromPy::from_py(&archive_path)?;
    let out = port::list_backup_contents(archive_path)?;
    Ok(out)
}

/// `list_backup_contents`.
#[pyfunction]
#[pyo3(name = "list_backup_contents", signature = (archive_path))]
fn list_backup_contents(py: Python<'_>, archive_path: Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
    list_backup_contents_inner(archive_path).map_err(error).and_then(|v| crate::pyconv::ToPy::to_py(&v, py))
}

#[cfg(feature = "python-module")]
#[pymodule]
#[pyo3(name = "_native")]
fn native_module(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(supported_algorithms, m)?)?;
    m.add_function(wrap_pyfunction!(normalize_level, m)?)?;
    m.add_function(wrap_pyfunction!(normalize_algorithm, m)?)?;
    m.add_function(wrap_pyfunction!(is_bfr2, m)?)?;
    m.add_function(wrap_pyfunction!(decompress_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(sniff_algorithm, m)?)?;
    m.add_function(wrap_pyfunction!(iter_backup_files, m)?)?;
    m.add_function(wrap_pyfunction!(build_backup, m)?)?;
    m.add_function(wrap_pyfunction!(read_metadata, m)?)?;
    m.add_function(wrap_pyfunction!(read_metadata_or_none, m)?)?;
    m.add_function(wrap_pyfunction!(extract_backup, m)?)?;
    m.add_function(wrap_pyfunction!(verify_archive, m)?)?;
    m.add_function(wrap_pyfunction!(recompress_archive, m)?)?;
    m.add_function(wrap_pyfunction!(decompress_legacy_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(extract_legacy, m)?)?;
    m.add_function(wrap_pyfunction!(list_backup_contents, m)?)?;
    Ok(())
}
