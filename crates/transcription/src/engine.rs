//! Pure-Rust YourMT3+ inference on `tract-onnx`: the encoder graph turns a
//! segment's spectrogram into cross-attention keys/values for 13 decoder channels,
//! then a single-step decoder graph is run greedily with a growing self-attention
//! KV cache (64 → 128 → 256 slots) and finished rows compacted out of the batch.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tract_onnx::prelude::*;

use crate::TranscribeError;
use crate::frontend::{BINS, FRAMES, SEGMENT_SAMPLES, SpectrogramPlan, segment_count};
use crate::model_file::ModelPaths;
use crate::vocab::EOS;

/// Decoder layers, attention heads and per-head width of the exported graphs.
const LAYERS: usize = 8;
const HEADS: usize = 6;
const D_KV: usize = 64;
/// Decoder channels (instrument groups) per segment.
pub const CHANNELS: usize = 13;
/// Longest token row the model produces per channel and segment.
pub const MAX_TOKENS: usize = 256;
const INITIAL_CACHE: usize = 64;
/// Upper bound on concurrent segment workers (each holds ~0.5 GB of activations).
pub const MAX_WORKERS: usize = 4;

/// Progress units per segment: the encoder pass, then decoder steps.
const SEGMENT_UNITS: u64 = 1000;
const ENCODER_UNITS: u64 = 150;

type Plan = Arc<TypedRunnableModel>;

/// The two optimised graphs, ready to run from any thread.
pub struct Models {
    paths: ModelPaths,
    encoder: Plan,
    decoder: Plan,
}

static LOADED: Mutex<Option<Arc<Models>>> = Mutex::new(None);

fn model_error(stage: &str, e: impl std::fmt::Display) -> TranscribeError {
    TranscribeError::Model(format!("{stage}: {e}"))
}

/// Load and optimise both graphs, reusing the process-wide copy when the same
/// files were loaded before (optimising the ~190 MB of graphs takes seconds).
pub fn load_models(paths: &ModelPaths) -> Result<Arc<Models>, TranscribeError> {
    let mut slot = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(models) = slot.as_ref().filter(|m| &m.paths == paths) {
        return Ok(models.clone());
    }
    let started = std::time::Instant::now();
    let encoder = tract_onnx::onnx()
        .model_for_path(&paths.encoder)
        .and_then(|m| m.with_input_fact(0, f32::fact([1, FRAMES, BINS]).into()))
        .and_then(|m| m.into_optimized())
        .and_then(|m| m.into_runnable())
        .map_err(|e| model_error("encoder", e))?;
    let decoder = tract_onnx::onnx()
        .model_for_path(&paths.decoder)
        .and_then(|m| m.into_optimized())
        .and_then(|m| m.into_runnable())
        .map_err(|e| model_error("decoder", e))?;
    log::info!(
        "transcription: loaded YourMT3+ graphs in {:.1}s",
        started.elapsed().as_secs_f64()
    );
    let models = Arc::new(Models {
        paths: paths.clone(),
        encoder,
        decoder,
    });
    *slot = Some(models.clone());
    Ok(models)
}

/// Drop the process-wide graphs (they are reloaded on next use).
pub fn unload_models() {
    LOADED.lock().unwrap_or_else(PoisonError::into_inner).take();
}

/// Rows `keep` of a tensor along axis 0.
fn select_rows(t: &TValue, keep: &[usize]) -> Result<TValue, TranscribeError> {
    let view = t
        .to_plain_array_view::<f32>()
        .map_err(|e| model_error("cache", e))?;
    Ok(view
        .select(tract_ndarray::Axis(0), keep)
        .into_tensor()
        .into())
}

/// Copy of `t` with `axis` grown to `len`, new slots zeroed.
fn grow(t: &TValue, axis: usize, len: usize) -> Result<TValue, TranscribeError> {
    let mut shape = t.shape().to_vec();
    let old = shape[axis];
    shape[axis] = len;
    let mut out = Tensor::zero::<f32>(&shape).map_err(|e| model_error("cache", e))?;
    {
        let src = t
            .to_plain_array_view::<f32>()
            .map_err(|e| model_error("cache", e))?;
        let mut dst = out
            .to_plain_array_view_mut::<f32>()
            .map_err(|e| model_error("cache", e))?;
        dst.slice_axis_mut(tract_ndarray::Axis(axis), (0..old).into())
            .assign(&src);
    }
    Ok(out.into())
}

impl Models {
    /// Cross-attention keys (first 8) and values (last 8) for one segment.
    fn encode(&self, spectrogram: Vec<f32>) -> Result<TVec<TValue>, TranscribeError> {
        let input = Tensor::from_shape(&[1, FRAMES, BINS], &spectrogram)
            .map_err(|e| model_error("encoder input", e))?;
        self.encoder
            .run(tvec!(input.into()))
            .map_err(|e| model_error("encoder", e))
    }

    /// Greedy decoding of all 13 channels of one segment. `on_step(pos)` is
    /// called after every step; `stop()` is polled before each step.
    fn decode(
        &self,
        kv: TVec<TValue>,
        stop: &dyn Fn() -> bool,
        on_step: &mut dyn FnMut(usize),
    ) -> Result<Vec<Vec<i64>>, TranscribeError> {
        let rows = kv[0].shape()[0];
        let mut cross_k: Vec<TValue> = kv[..LAYERS].to_vec();
        let mut cross_v: Vec<TValue> = kv[LAYERS..2 * LAYERS].to_vec();
        drop(kv);
        let zeros = |shape: &[usize]| -> Result<TValue, TranscribeError> {
            Ok(Tensor::zero::<f32>(shape)
                .map_err(|e| model_error("cache", e))?
                .into())
        };
        let mut capacity = INITIAL_CACHE;
        let mut self_k: Vec<TValue> = (0..LAYERS)
            .map(|_| zeros(&[rows, HEADS, D_KV, capacity]))
            .collect::<Result<_, _>>()?;
        let mut self_v: Vec<TValue> = (0..LAYERS)
            .map(|_| zeros(&[rows, HEADS, capacity, D_KV]))
            .collect::<Result<_, _>>()?;
        let mut alive: Vec<usize> = (0..rows).collect();
        let mut ids = vec![0i64; rows];
        let mut out: Vec<Vec<i64>> = vec![Vec::new(); rows];

        for pos in 0..MAX_TOKENS {
            if stop() {
                return Err(TranscribeError::Cancelled);
            }
            if pos >= capacity {
                let grown = capacity * 2;
                for layer in 0..LAYERS {
                    self_k[layer] = grow(&self_k[layer], 3, grown)?;
                    self_v[layer] = grow(&self_v[layer], 2, grown)?;
                }
                capacity = grown;
            }
            let n = alive.len();
            let mut inputs: TVec<TValue> = TVec::with_capacity(2 + 4 * LAYERS);
            inputs.push(
                Tensor::from_shape(&[n], &ids)
                    .map_err(|e| model_error("decoder input", e))?
                    .into(),
            );
            inputs.push(
                Tensor::from_shape(&[1], &[pos as i64])
                    .map_err(|e| model_error("decoder input", e))?
                    .into(),
            );
            inputs.extend(self_k.iter().cloned());
            inputs.extend(self_v.iter().cloned());
            inputs.extend(cross_k.iter().cloned());
            inputs.extend(cross_v.iter().cloned());
            let result = self
                .decoder
                .run(inputs)
                .map_err(|e| model_error("decoder", e))?;

            let next: Vec<i64> = result[0]
                .to_plain_array_view::<i64>()
                .map_err(|e| model_error("decoder output", e))?
                .iter()
                .copied()
                .collect();
            for layer in 0..LAYERS {
                let new_k = result[2 + layer]
                    .to_plain_array_view::<f32>()
                    .map_err(|e| model_error("decoder output", e))?;
                let new_v = result[2 + LAYERS + layer]
                    .to_plain_array_view::<f32>()
                    .map_err(|e| model_error("decoder output", e))?;
                let placeholder = || Tensor::zero::<f32>(&[0]).map(TValue::from);
                let mut k = std::mem::replace(
                    &mut self_k[layer],
                    placeholder().map_err(|e| model_error("cache", e))?,
                )
                .into_tensor();
                let mut v = std::mem::replace(
                    &mut self_v[layer],
                    placeholder().map_err(|e| model_error("cache", e))?,
                )
                .into_tensor();
                {
                    let mut kk = k
                        .to_plain_array_view_mut::<f32>()
                        .map_err(|e| model_error("cache", e))?;
                    kk.index_axis_mut(tract_ndarray::Axis(3), pos)
                        .assign(&new_k);
                    let mut vv = v
                        .to_plain_array_view_mut::<f32>()
                        .map_err(|e| model_error("cache", e))?;
                    vv.index_axis_mut(tract_ndarray::Axis(2), pos)
                        .assign(&new_v);
                }
                self_k[layer] = k.into();
                self_v[layer] = v.into();
            }
            drop(result);

            let mut keep = Vec::with_capacity(n);
            for (j, &row) in alive.iter().enumerate() {
                out[row].push(next[j]);
                // The first prediction after BOS is never treated as EOS.
                if !(pos >= 1 && next[j] == EOS) {
                    keep.push(j);
                }
            }
            on_step(pos);
            if keep.is_empty() {
                break;
            }
            if keep.len() < n {
                alive = keep.iter().map(|&j| alive[j]).collect();
                ids = keep.iter().map(|&j| next[j]).collect();
                for layer in 0..LAYERS {
                    self_k[layer] = select_rows(&self_k[layer], &keep)?;
                    self_v[layer] = select_rows(&self_v[layer], &keep)?;
                    cross_k[layer] = select_rows(&cross_k[layer], &keep)?;
                    cross_v[layer] = select_rows(&cross_v[layer], &keep)?;
                }
            } else {
                ids = next;
            }
        }
        Ok(out)
    }

    /// Encoder + greedy decoding for one segment of up to [`SEGMENT_SAMPLES`]
    /// 16 kHz samples: `[channel] = tokens`.
    pub fn transcribe_segment(
        &self,
        plan: &SpectrogramPlan,
        samples: &[f32],
        stop: &dyn Fn() -> bool,
        on_progress: &mut dyn FnMut(u64),
    ) -> Result<Vec<Vec<i64>>, TranscribeError> {
        let kv = self.encode(plan.compute(samples))?;
        on_progress(ENCODER_UNITS);
        let mut reported = ENCODER_UNITS;
        let rows = self.decode(kv, stop, &mut |pos| {
            let units = ENCODER_UNITS
                + (SEGMENT_UNITS - ENCODER_UNITS) * (pos as u64 + 1) / MAX_TOKENS as u64;
            if units > reported {
                on_progress(units - reported);
                reported = units;
            }
        })?;
        on_progress(SEGMENT_UNITS - reported);
        Ok(rows)
    }
}

/// Default parallel segment workers: up to [`MAX_WORKERS`], one per core.
pub fn default_workers() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .clamp(1, MAX_WORKERS)
}

/// Run every segment of 16 kHz mono `samples` through the model on up to `workers`
/// threads. Returns `[segment][channel] = tokens`. Progress is written to
/// `progress_permille` (`0..=1000`); `cancel` is honoured between decoder steps.
pub fn transcribe_segments(
    models: &Models,
    samples: &[f32],
    workers: usize,
    progress_permille: &AtomicU32,
    cancel: &AtomicBool,
) -> Result<Vec<Vec<Vec<i64>>>, TranscribeError> {
    let segments = segment_count(samples.len());
    let workers = workers.clamp(1, MAX_WORKERS).min(segments);
    let next = AtomicUsize::new(0);
    let units = AtomicU64::new(0);
    let failed = AtomicBool::new(false);
    let results: Mutex<Vec<Option<Vec<Vec<i64>>>>> = Mutex::new(vec![None; segments]);
    let first_error: Mutex<Option<TranscribeError>> = Mutex::new(None);
    let total_units = segments as u64 * SEGMENT_UNITS;
    let stop = || cancel.load(Ordering::Relaxed) || failed.load(Ordering::Relaxed);

    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                let plan = SpectrogramPlan::new();
                loop {
                    if stop() {
                        break;
                    }
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    if index >= segments {
                        break;
                    }
                    let start = index * SEGMENT_SAMPLES;
                    let end = (start + SEGMENT_SAMPLES).min(samples.len());
                    let segment = samples.get(start..end).unwrap_or(&[]);
                    let outcome = models.transcribe_segment(&plan, segment, &stop, &mut |add| {
                        let done = units.fetch_add(add, Ordering::Relaxed) + add;
                        let permille = (done * 1000 / total_units.max(1)).min(1000) as u32;
                        progress_permille.fetch_max(permille, Ordering::Relaxed);
                    });
                    match outcome {
                        Ok(rows) => {
                            results.lock().unwrap_or_else(PoisonError::into_inner)[index] =
                                Some(rows);
                        }
                        Err(e) => {
                            failed.store(true, Ordering::Relaxed);
                            let mut slot =
                                first_error.lock().unwrap_or_else(PoisonError::into_inner);
                            if slot.is_none() && !matches!(e, TranscribeError::Cancelled) {
                                *slot = Some(e);
                            }
                            break;
                        }
                    }
                }
            });
        }
    });

    if let Some(e) = first_error
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
    {
        return Err(e);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(TranscribeError::Cancelled);
    }
    results
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .into_iter()
        .map(|rows| rows.ok_or(TranscribeError::Cancelled))
        .collect()
}

/// Where the process-wide graphs came from, if loaded.
pub fn loaded_from() -> Option<PathBuf> {
    LOADED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map(|m| m.paths.encoder.clone())
}
