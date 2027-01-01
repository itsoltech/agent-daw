//! Mix analysis of renders: per-track and master [`LevelStats`] (measured by
//! `cadenza-analysis`) plus the engine's report types.

pub use cadenza_analysis::{Analyzer, BandEnergy, LevelStats, bands, levels, loudness};

use cadenza_core::TrackId;
use cadenza_model::{Project, TrackKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{EngineError, QUANTUM, RenderOptions, render::prepare_range};

/// Stream the master and selected post-fader channels (in request order) in one
/// offline pass. The callback sees simultaneous timeline frames, including when
/// plugins on different paths have different latencies. Only the delay difference
/// is buffered. The returned warnings include plugin failures during rendering.
pub fn visit_render_taps(
	project: &Project,
	opts: &RenderOptions,
	channels: &[TrackId],
	mut visit: impl FnMut([f32; 2], &[[f32; 2]]),
) -> Result<Vec<String>, EngineError> {
	let (mut graph, len) = prepare_range(project, opts, opts.end.is_none())?;
	let latency = graph.latency_samples() as usize;
	let mut taps = Vec::with_capacity(channels.len());
	for id in channels {
		let index = graph
			.nodes
			.iter()
			.position(|node| node.track_id == *id)
			.ok_or_else(|| EngineError::InvalidOptions(format!("unknown audio channel {id}")))?;
		let delay = latency
			.checked_sub(graph.nodes[index].out_latency as usize)
			.ok_or_else(|| EngineError::InvalidOptions(format!("unaligned channel {id}")))?;
		taps.push((index, vec![[0.0; 2]; delay]));
	}
	let mut samples = vec![[0.0; 2]; channels.len()];
	let total = len + latency;
	for offset in (0..total).step_by(QUANTUM) {
		graph.render_quantum();
		graph.note_plugin_crashes();
		for i in 0..QUANTUM.min(total - offset) {
			let frame = offset + i;
			for ((index, ring), out) in taps.iter_mut().zip(&mut samples) {
				let buf = &graph.nodes[*index].buf;
				let sample = [buf.l[i], buf.r[i]];
				*out = if ring.is_empty() {
					sample
				} else {
					let pos = frame % ring.len();
					std::mem::replace(&mut ring[pos], sample)
				};
			}
			if frame >= latency {
				let buf = &graph.master.buf;
				let master = [buf.l[i], buf.r[i]];
				if master
					.iter()
					.chain(samples.iter().flatten())
					.any(|x| !x.is_finite())
				{
					return Err(EngineError::Audio(
						"non-finite sample in analysis render".into(),
					));
				}
				visit(master, &samples);
			}
		}
	}
	Ok(graph
		.warnings()
		.iter()
		.cloned()
		.chain(graph.crash_warnings())
		.collect())
}

/// Levels of one track's post-fader output (what it contributes to the mix).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TrackLevel {
	pub track_id: TrackId,
	pub name: String,
	/// Lets consumers (e.g. the AI's mix analysis) tell source tracks apart from bus returns,
	/// which legitimately sit far quieter or louder than the rest of the mix.
	pub kind: TrackKind,
	pub stats: LevelStats,
}

/// Result of a render/analysis: master levels, per-track levels and compile warnings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MixReport {
	pub sample_rate: u32,
	pub duration_seconds: f64,
	/// Plugin latency compensated by the engine (output is already time-aligned).
	pub latency_samples: u32,
	/// Problems found while building the graph (unknown devices, missing files...).
	pub warnings: Vec<String>,
	pub master: LevelStats,
	/// In project display order.
	pub tracks: Vec<TrackLevel>,
}
