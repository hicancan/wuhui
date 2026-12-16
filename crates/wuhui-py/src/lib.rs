//! The kernel as the trainer sees it: training positions from `.games` files, their features in
//! the model file's own indexing, the model's shape and the only weights reader and writer.
//! Python optimizes numbers; every fact about the game and the model comes from here.

use numpy::{IntoPyArray, PyArray1, PyArrayMethods, PyReadonlyArray1, PyReadonlyArrayDyn};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict};
use std::path::PathBuf;
use wuhui::model::{self, ACTIVE, HIDDEN, PACKED_STRIDE, STAGES};
use wuhui::{MpcEntry, OthelloState, Side, Weights, game};

/// A Multi-ProbCut entry as Python sees it: `(stage, depth, shallow_depth, a, b, sigma)`.
type MpcRow = (u8, u8, u8, f32, f32, f32);

fn value_error(e: impl std::fmt::Display) -> PyErr {
    PyValueError::new_err(e.to_string())
}

fn ply_of(me: u64, opp: u64) -> u16 {
    OthelloState::from_planes(me, opp, Side::Black).ply()
}

/// Every position of a `.games` file whose mover reported a value, in game order, from games that
/// reached their end: `me`, `opp` (mover-relative planes), `ply`, `value` (mover's view,
/// centi-discs), `exact`, `outcome` (final disc difference in centi-discs from the mover's view)
/// and `game` (index of the game in the file); plus the file's `provenance` text.
#[pyfunction]
fn read_games(py: Python<'_>, path: PathBuf) -> PyResult<Bound<'_, PyDict>> {
    let bytes = std::fs::read(&path)?;
    let mut me = Vec::new();
    let mut opp = Vec::new();
    let mut ply = Vec::new();
    let mut value = Vec::new();
    let mut exact = Vec::new();
    let mut outcome = Vec::new();
    let mut index = Vec::new();
    let provenance = py.detach(|| -> Result<String, String> {
        let (provenance, games) = game::read(&bytes)?;
        for (g, record) in games.iter().enumerate() {
            let Some(black_discs) = record.black_discs() else {
                continue;
            };
            for (p, state) in record.plies.iter().zip(record.positions()) {
                let Some(v) = p.value else { continue };
                let (m, o) = state.me_opp();
                let sign = if state.turn == Side::Black { 1 } else { -1 };
                me.push(m);
                opp.push(o);
                ply.push(state.ply() as u8);
                value.push(v as i16);
                exact.push(p.exact);
                outcome.push((sign * black_discs * 100) as i16);
                index.push(g as u32);
            }
        }
        Ok(provenance)
    });
    let d = PyDict::new(py);
    d.set_item("provenance", provenance.map_err(value_error)?)?;
    d.set_item("me", me.into_pyarray(py))?;
    d.set_item("opp", opp.into_pyarray(py))?;
    d.set_item("ply", ply.into_pyarray(py))?;
    d.set_item("value", value.into_pyarray(py))?;
    d.set_item("exact", exact.into_pyarray(py))?;
    d.set_item("outcome", outcome.into_pyarray(py))?;
    d.set_item("game", index.into_pyarray(py))?;
    Ok(d)
}

/// Stage of a position `ply` plies into the game.
#[pyfunction]
fn stage(ply: u16) -> usize {
    model::stage(ply)
}

/// Per position its stage (`uint8[n]`) and the parameter classes of its `ACTIVE` features
/// (`int32[n, ACTIVE]`): rows of a stage of `lin` and rows of `emb`. The stage bias, class
/// `PACKED_STRIDE - 1`, is active in every position and not listed.
#[pyfunction]
#[allow(clippy::type_complexity)]
fn features<'py>(
    py: Python<'py>,
    me: PyReadonlyArray1<'py, u64>,
    opp: PyReadonlyArray1<'py, u64>,
) -> PyResult<(Bound<'py, PyArray1<u8>>, Bound<'py, PyAny>)> {
    let (me, opp) = (me.as_slice()?, opp.as_slice()?);
    if me.len() != opp.len() {
        return Err(value_error("me and opp differ in length"));
    }
    let (stages, classes) = py.detach(|| {
        let mut stages = Vec::with_capacity(me.len());
        let mut classes = Vec::with_capacity(me.len() * ACTIVE);
        for (&m, &o) in me.iter().zip(opp) {
            stages.push(model::stage(ply_of(m, o)) as u8);
            classes.extend(model::active_classes(m, o).map(|c| c as i32));
        }
        (stages, classes)
    });
    let classes = classes.into_pyarray(py).reshape([me.len(), ACTIVE])?;
    Ok((stages.into_pyarray(py), classes.into_any()))
}

/// One D4 representative per mover-relative position (two uint64 planes).
#[pyfunction]
fn canonical<'py>(
    py: Python<'py>,
    me: PyReadonlyArray1<'py, u64>,
    opp: PyReadonlyArray1<'py, u64>,
) -> PyResult<Bound<'py, PyAny>> {
    let (me, opp) = (me.as_slice()?, opp.as_slice()?);
    if me.len() != opp.len() {
        return Err(value_error("me and opp differ in length"));
    }
    let rows: Vec<u64> = py.detach(|| {
        me.iter()
            .zip(opp)
            .flat_map(|(&m, &o)| {
                let (a, b) = OthelloState::from_planes(m, o, Side::Black).canonical();
                [a, b]
            })
            .collect()
    });
    Ok(rows.into_pyarray(py).reshape([me.len(), 2])?.into_any())
}

/// Static evaluation before rounding, mover's view in centi-discs. Training
/// supplies its serialized candidate. Otherwise measure the embedded model.
#[pyfunction]
#[pyo3(signature = (me, opp, data=None))]
fn evaluate<'py>(
    py: Python<'py>,
    me: PyReadonlyArray1<'py, u64>,
    opp: PyReadonlyArray1<'py, u64>,
    data: Option<&[u8]>,
) -> PyResult<Bound<'py, PyArray1<i32>>> {
    let (me, opp) = (me.as_slice()?, opp.as_slice()?);
    if me.len() != opp.len() {
        return Err(value_error("me and opp differ in length"));
    }
    let candidate = data.map(Weights::read).transpose().map_err(value_error)?;
    let values: Vec<i32> = py.detach(|| {
        let evaluate = model::evaluator(candidate);
        me.iter().zip(opp).map(|(&m, &o)| evaluate(m, o)).collect()
    });
    Ok(values.into_pyarray(py))
}

fn weights_dict<'py>(py: Python<'py>, w: Weights) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item(
        "lin",
        w.lin.into_pyarray(py).reshape([STAGES, PACKED_STRIDE])?,
    )?;
    d.set_item(
        "emb",
        w.emb
            .into_pyarray(py)
            .reshape([PACKED_STRIDE - 1, HIDDEN])?,
    )?;
    d.set_item(
        "st_bias",
        w.st_bias.into_pyarray(py).reshape([STAGES, HIDDEN])?,
    )?;
    d.set_item("out_w", w.out_w.into_pyarray(py).reshape([STAGES, HIDDEN])?)?;
    d.set_item("out_b", w.out_b.into_pyarray(py))?;
    let mpc: Vec<MpcRow> = w
        .mpc
        .iter()
        .map(|&(st, d, e)| (st, d, e.shallow_depth, e.a, e.b, e.sigma))
        .collect();
    d.set_item("mpc", mpc)?;
    Ok(d)
}

/// Decode a model file into its parameters: `lin` `int16[STAGES, PACKED_STRIDE]`, `emb`
/// `int8[PACKED_STRIDE - 1, HIDDEN]`, `st_bias` and `out_w` `int16[STAGES, HIDDEN]`, `out_b`
/// `int16[STAGES]` and `mpc`, a list of `(stage, depth, shallow_depth, a, b, sigma)`.
#[pyfunction]
fn read_weights<'py>(py: Python<'py>, data: &[u8]) -> PyResult<Bound<'py, PyDict>> {
    weights_dict(py, Weights::read(data).map_err(value_error)?)
}

/// The parameters of the model compiled into the kernel, as `read_weights` returns them.
#[pyfunction]
fn model_weights(py: Python<'_>) -> PyResult<Bound<'_, PyDict>> {
    read_weights(py, model::EMBEDDED)
}

fn flat<T: numpy::Element + Copy>(
    name: &str,
    a: &PyReadonlyArrayDyn<'_, T>,
    len: usize,
) -> PyResult<Vec<T>> {
    let s = a.as_slice()?;
    if s.len() != len {
        return Err(value_error(format!(
            "{name} has {} values, not {len}",
            s.len()
        )));
    }
    Ok(s.to_vec())
}

/// Encode parameters (shaped as `read_weights` returns them, any C-contiguous shape of the same
/// size) into the bytes of a model file.
#[pyfunction]
#[allow(clippy::too_many_arguments)]
fn write_weights<'py>(
    py: Python<'py>,
    lin: PyReadonlyArrayDyn<'py, i16>,
    emb: PyReadonlyArrayDyn<'py, i8>,
    st_bias: PyReadonlyArrayDyn<'py, i16>,
    out_w: PyReadonlyArrayDyn<'py, i16>,
    out_b: PyReadonlyArrayDyn<'py, i16>,
    mpc: Vec<MpcRow>,
) -> PyResult<Bound<'py, PyBytes>> {
    let w = Weights {
        lin: flat("lin", &lin, STAGES * PACKED_STRIDE)?,
        emb: flat("emb", &emb, (PACKED_STRIDE - 1) * HIDDEN)?,
        st_bias: flat("st_bias", &st_bias, STAGES * HIDDEN)?,
        out_w: flat("out_w", &out_w, STAGES * HIDDEN)?,
        out_b: flat("out_b", &out_b, STAGES)?,
        mpc: mpc
            .into_iter()
            .map(|(st, d, shallow_depth, a, b, sigma)| {
                let e = MpcEntry {
                    shallow_depth,
                    a,
                    b,
                    sigma,
                };
                (st, d, e)
            })
            .collect(),
    };
    Ok(PyBytes::new(py, &w.write().map_err(value_error)?))
}

#[pymodule]
#[pyo3(name = "wuhui")]
fn wuhui_py(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("STAGES", STAGES)?;
    m.add("HIDDEN", HIDDEN)?;
    m.add("PACKED_STRIDE", PACKED_STRIDE)?;
    m.add("ACTIVE", ACTIVE)?;
    m.add("MPC_DEPTHS", model::MPC_DEPTHS.collect::<Vec<_>>())?;
    m.add("ACT_SCALE", model::ACT_SCALE)?;
    m.add("ACT_MAX", model::ACT_MAX)?;
    m.add("OUT_SCALE", model::OUT_SCALE)?;
    m.add("OUT_SHIFT", model::OUT_SHIFT)?;
    m.add_function(wrap_pyfunction!(read_games, m)?)?;
    m.add_function(wrap_pyfunction!(stage, m)?)?;
    m.add_function(wrap_pyfunction!(features, m)?)?;
    m.add_function(wrap_pyfunction!(canonical, m)?)?;
    m.add_function(wrap_pyfunction!(evaluate, m)?)?;
    m.add_function(wrap_pyfunction!(read_weights, m)?)?;
    m.add_function(wrap_pyfunction!(model_weights, m)?)?;
    m.add_function(wrap_pyfunction!(write_weights, m)?)?;
    Ok(())
}
