//! Request-local loop detection and structured progress for interactive hosts.
use super::{RequestStatus, SessionTools, ToolOutcome, ToolSpec, json};
use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};

pub(super) const PLAN: &str = "update_plan";

pub(super) fn spec() -> ToolSpec {
	ToolSpec {
        name: PLAN.into(),
        description: "Publish or update the task plan. Send all steps in order, and the number of successfully completed leading steps. Begin with 0. Keep completed steps unchanged.".into(),
        parameters: json!({"type":"object","properties":{
            "steps":{"type":"array","minItems":1,"maxItems":24,"items":{"type":"string","maxLength":160}},
            "completed":{"type":"integer","minimum":0,"maximum":24}
        },"required":["steps","completed"],"additionalProperties":false}),
    }
}

#[derive(Default)]
pub(super) struct Progress {
	recent: VecDeque<u64>,
	done: Vec<String>,
}

impl Progress {
	pub(super) fn untouched(&self) -> bool {
		self.recent.is_empty()
	}

	/// Detect simple cycles as well as a stuck single tool. Keep no large payloads.
	fn repeat(&mut self, tool: &str, args: &str) -> bool {
		let mut h = DefaultHasher::new();
		tool.hash(&mut h);
		match serde_json::from_str::<serde_json::Value>(args) {
			Ok(value) => value.hash(&mut h),
			Err(_) => args.hash(&mut h),
		}
		let max = 4;
		let repeats = 6;
		if self.recent.len() == max * repeats {
			self.recent.pop_back();
		}
		self.recent.push_front(h.finish());
		(1..=max).any(|n| {
			self.recent.len() >= n * repeats
				&& (n..n * repeats).all(|i| self.recent[i] == self.recent[i % n])
		})
	}
}

impl SessionTools<'_> {
	pub(crate) fn check_loop(&self, tool: &str, args: &str) -> Result<(), RequestStatus> {
		if self
			.progress
			.lock()
			.unwrap_or_else(|e| e.into_inner())
			.repeat(tool, args)
		{
			return Err(RequestStatus::Failed(format!(
				"Repeated tool cycle at {tool}. Review the project before continuing."
			)));
		}
		Ok(())
	}

	pub(super) fn update_plan(&self, args: &str) -> ToolOutcome {
		#[derive(serde::Deserialize)]
		#[serde(deny_unknown_fields)]
		struct Plan {
			steps: Vec<String>,
			completed: usize,
		}
		let Ok(Plan { steps, completed }) = serde_json::from_str(args) else {
			return self
				.bridge
				.refusal("Provide steps and a completed count.".into());
		};
		let mut progress = self.progress.lock().unwrap_or_else(|p| p.into_inner());
		if !(1..=24).contains(&steps.len())
			|| completed > steps.len()
			|| completed < progress.done.len()
			|| !steps.starts_with(&progress.done)
			|| steps.iter().any(|s| {
				s.trim().is_empty() || s.chars().count() > 160 || s.contains(char::is_control)
			}) {
			return self.bridge.refusal(
				"Provide 1 to 24 short single-line steps, preserving the completed prefix.".into(),
			);
		}
		if let Err(e) = self.observer.on_plan(&steps, completed) {
			return self.bridge.refusal(e);
		}
		progress.done = steps[..completed].to_vec();
		drop(progress);
		let summary = format!("{completed}/{} steps complete", steps.len());
		ToolOutcome {
			content: summary.clone(),
			summary,
			is_error: false,
			effect: crate::tools::Effect::None,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn loop_detection_normalizes_json_and_allows_progress() {
		let mut p = Progress::default();
		for n in 0..100 {
			assert!(!p.repeat("set", &n.to_string()));
		}
		for i in 0..6 {
			assert!(!p.repeat("a", "{}"));
			assert_eq!(p.repeat("b", if i % 2 == 0 { "[ ]" } else { "[]" }), i == 5);
		}
	}
}
