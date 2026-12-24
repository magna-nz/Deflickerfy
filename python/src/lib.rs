//! The parts of deflickerfy that Python calls.  The friendly side is in python/deflickerfy/__init__.py.
use deflickerfy::Options;
use pyo3::{exceptions::PyRuntimeError, prelude::*, types::PyBytes};
use std::{ffi::OsString, path::PathBuf};

/// (output, frames, corrected frames, first frames of new scenes)
type Done = (PathBuf, usize, usize, Vec<usize>);

#[pyfunction]
#[pyo3(signature = (input, output, compare, start, duration, only, codec, quality, protect_motion, overwrite, ffmpeg, progress))]
#[allow(clippy::too_many_arguments)]
fn clean(
    py: Python<'_>,
    input: PathBuf,
    output: Option<PathBuf>,
    compare: bool,
    start: f64,
    duration: Option<f64>,
    only: Vec<(f64, Option<f64>)>,
    codec: &str,
    quality: Option<u32>,
    protect_motion: bool,
    overwrite: bool,
    ffmpeg: Option<PathBuf>,
    progress: Option<Py<PyAny>>,
) -> PyResult<Done> {
    let codec = codec.parse().map_err(PyRuntimeError::new_err)?;
    let only = only.into_iter().map(|(a, b)| (a, b.unwrap_or(f64::INFINITY))).collect();
    let o = Options { output, compare, start, duration, only, codec, quality, protect_motion, overwrite, ffmpeg };
    let mut trouble = None;
    let done = py.detach(|| {
        deflickerfy::clean_until(&input, &o, |n, total| {
            let told = Python::attach(|py| {
                py.check_signals()?;
                progress.as_ref().map_or(Ok(()), |p| p.call1(py, (n, total)).map(|_| ()))
            });
            told.map_err(|e| trouble = Some(e)).is_ok()
        })
    });
    match trouble {
        Some(e) => Err(e),
        None => done.map(|d| (d.output, d.frames, d.changed, d.cuts)).map_err(PyRuntimeError::new_err),
    }
}

/// frames: height x width x 3 bytes each, one after another
#[pyfunction]
fn fix<'p>(py: Python<'p>, frames: &[u8], width: usize, height: usize) -> PyResult<Bound<'p, PyBytes>> {
    let (out, _) = py.detach(|| deflickerfy_engine::fix(frames, width, height)).map_err(PyRuntimeError::new_err)?;
    Ok(PyBytes::new(py, &out))
}

#[pyfunction]
fn command(py: Python<'_>, words: Vec<OsString>) -> u8 {
    py.detach(|| deflickerfy::command::code(words))
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add_function(wrap_pyfunction!(clean, m)?)?;
    m.add_function(wrap_pyfunction!(fix, m)?)?;
    m.add_function(wrap_pyfunction!(command, m)?)
}
