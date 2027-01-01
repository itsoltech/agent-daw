//! Timeline peak events. Keep exact sample locations and interpolated
//! estimates separate. Tap values are signed readings at the sample instant.

use crate::levels::{PHASES, TAPS_PER_PHASE, TruePeak};

const AHEAD: usize = TAPS_PER_PHASE / 2;

#[derive(Debug, Clone, Copy, Default)]
pub struct InterSample {
	pub frame: f64,
	pub amplitude: f32,
}

#[derive(Debug)]
pub struct PeakEvent {
	pub frame: u64,
	pub master: [f32; 2],
	/// The strongest interpolated reading in the two neighboring intervals.
	pub intersample: Option<InterSample>,
	/// Post-fader samples at the exact integer frame, in input order.
	pub taps: Vec<[f32; 2]>,
}

impl PeakEvent {
	pub fn amplitude(&self) -> f32 {
		magnitude(self.master)
	}
}

#[derive(Debug)]
pub struct PeakReport {
	pub events: Vec<PeakEvent>,
	/// Independent of sample-event count, threshold and separation.
	pub strongest_intersample: Option<InterSample>,
}

fn magnitude(x: [f32; 2]) -> f32 {
	x[0].abs().max(x[1].abs())
}

#[derive(Default)]
struct Frame {
	master: [f32; 2],
	taps: Vec<[f32; 2]>,
}

pub struct PeakLocator {
	threshold: f32,
	separation: u64,
	limit: usize,
	count: u64,
	filter: TruePeak,
	history: [Frame; AHEAD + 1],
	prev_peak: f32,
	prev_interval: Option<InterSample>,
	report: PeakReport,
}

impl PeakLocator {
	/// Threshold is linear amplitude. Nearby sample maxima compete for one slot.
	pub fn new(threshold: f32, separation: u64, limit: usize) -> Self {
		Self {
			threshold,
			separation,
			limit,
			count: 0,
			filter: TruePeak::new(),
			history: Default::default(),
			prev_peak: 0.0,
			prev_interval: None,
			report: PeakReport {
				events: Vec::new(),
				strongest_intersample: None,
			},
		}
	}

	pub fn push(&mut self, master: [f32; 2], taps: &[[f32; 2]]) {
		self.step(master, taps, false);
	}

	fn step(&mut self, master: [f32; 2], taps: &[[f32; 2]], last: bool) {
		let n = self.count;
		self.count += 1;
		let size = self.history.len();
		let write = &mut self.history[n as usize % size];
		write.master = master;
		write.taps.clear();
		write.taps.extend_from_slice(taps);
		let phases = self.filter.interpolate(master);
		let Some(frame) = n.checked_sub(AHEAD as u64) else {
			return;
		};
		// At input n the four estimates belong at n-8 + {1,3,5,7}/8.
		// Ignore the padded interval beyond the requested last sample.
		let mut current = None;
		if !last {
			for (p, sample) in phases.into_iter().enumerate() {
				let v = InterSample {
					frame: frame as f64 + (p as f64 + 0.5) / PHASES as f64,
					amplitude: magnitude(sample),
				};
				if current.is_none_or(|x: InterSample| v.amplitude > x.amplitude) {
					current = Some(v);
				}
			}
		}
		let max = &mut self.report.strongest_intersample;
		if current.is_some_and(|v| v.amplitude > max.map_or(0.0, |x| x.amplitude)) {
			*max = current;
		}
		let intersample = self
			.prev_interval
			.into_iter()
			.chain(current)
			.max_by(|a, b| a.amplitude.total_cmp(&b.amplitude));
		self.prev_interval = current;
		let here = &self.history[frame as usize % size];
		let value = magnitude(here.master);
		let next = magnitude(self.history[(frame as usize + 1) % size].master);
		let local = value > self.prev_peak && value >= next;
		self.prev_peak = value;
		if !local || value < self.threshold || self.limit == 0 {
			return;
		}
		let events = &mut self.report.events;
		if events.len() == self.limit && value <= events.last().unwrap().amplitude() {
			return;
		}
		let close = |e: &PeakEvent| frame - e.frame < self.separation;
		if events.iter().any(|e| close(e) && e.amplitude() >= value) {
			return;
		}
		events.retain(|e| !close(e));
		let index = events.partition_point(|e| e.amplitude() >= value);
		events.insert(
			index,
			PeakEvent {
				frame,
				master: here.master,
				intersample,
				taps: here.taps.clone(),
			},
		);
		events.truncate(self.limit);
	}

	/// Flush the interpolation delay, retaining events up to the final input frame.
	pub fn finish(mut self) -> PeakReport {
		for i in 0..AHEAD {
			self.step([0.0; 2], &[], i + 1 == AHEAD);
		}
		self.report.events.sort_by_key(|e| e.frame);
		self.report
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::f64::consts::TAU;

	#[test]
	fn exact_events_across_quantum_and_range_edges() {
		let mut locator = PeakLocator::new(0.1, 5, 3);
		for i in 0..80 {
			let v = match i {
				0 => 0.7,
				31 => 0.6,
				33 => 0.99,
				60 => 0.2,
				79 => 0.89,
				_ => 0.0,
			};
			locator.push([v, -v], &[[v + 0.1, 0.0], [-0.1, -v]]);
		}
		let r = locator.finish();
		assert_eq!(
			r.events.iter().map(|e| e.frame).collect::<Vec<_>>(),
			[0, 33, 79]
		);
		for e in r.events {
			assert_eq!(e.taps[1][1], e.master[1]);
			assert!((e.taps[0][0] + e.taps[1][0] - e.master[0]).abs() < 1e-6);
			assert!((e.intersample.unwrap().frame - e.frame as f64).abs() < 1.0);
		}
	}

	#[test]
	fn intersample_scan_is_independent_of_sample_threshold() {
		let mut locator = PeakLocator::new(0.9, 2, 1);
		for i in 0..1000 {
			let x = (TAU * (i as f64 + 0.5) / 4.0).sin() as f32;
			locator.push([x, 0.0], &[]);
		}
		let r = locator.finish();
		assert!(r.events.is_empty());
		let peak = r.strongest_intersample.unwrap();
		assert!(peak.amplitude > 0.97);
		assert!(peak.frame.fract() > 0.0 && peak.frame < 999.0);
	}
}
