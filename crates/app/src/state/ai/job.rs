//! Worker-side write-ahead record. A checkpoint is a restorable project, not proof
//! that a particular tool was acknowledged. Preserve intent until acknowledgement.
#[cfg(test)]
mod tests;

use super::{ChatItem, archive, checkpoint};
use crate::i18n::tr;
use crate::state::activity::Activity;
use cadenza_agent::observer::Subagent;
use cadenza_agent::{observer::clip, session::EXPLAIN_TOOLS, types::ToolCall};
use cadenza_mcp::SharedSession;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Receipt {
	seq: u64,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	agent: Option<Subagent>,
	call_id: String,
	revision: (u64, u64),
	name: String,
	args: String,
	signature: u64,
	result: Option<String>,
	ok: bool,
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ledger {
	task: String,
	sequence: u64,
	pub(super) fingerprint: String,
	pub(super) plan: Vec<String>,
	pub(super) completed: usize,
	pub(super) pending: Option<Receipt>,
	pub(super) uncertain: bool,
	receipts: Vec<Receipt>,
	// Receipts before this index are already committed to the conversation.
	since: u64,
}

impl Ledger {
	pub(super) fn new() -> Self {
		Self {
			task: archive::Conversation::new().id,
			..Default::default()
		}
	}

	pub(super) fn recover(&mut self, root: &Path, id: &str) -> Result<(), String> {
		let path = root.join(format!("job-{id}.json"));
		let bytes = match std::fs::read(path) {
			Ok(b) => b,
			Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
			Err(e) => return Err(e.to_string()),
		};
		let latest: Self = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
		if self.task == latest.task && self.sequence <= latest.sequence {
			*self = latest;
		}
		Ok(())
	}

	pub(super) fn rebuild(&self, items: &mut Vec<ChatItem>) {
		let start = items
			.iter()
			.rposition(|r| matches!(r, ChatItem::User(_)))
			.map_or(0, |i| i + 1);
		let mut cursor = start;
		for r in self
			.receipts
			.iter()
			.chain(&self.pending)
			.filter(|r| r.seq > self.since)
		{
			let item = ChatItem::Tool {
				agent: r.agent.clone(),
				name: r.name.clone(),
				args: r.args.clone(),
				targets: vec![],
				ok: r.result.as_ref().map(|_| r.ok),
				summary: r.result.clone().unwrap_or_default(),
				result: None,
			};
			if let Some(i) = items[cursor..].iter().position(
				|row| matches!(row,ChatItem::Tool{name,agent,..} if name == &r.name && agent == &r.agent),
			) {
				cursor += i;
				if matches!(&items[cursor], ChatItem::Tool { ok: None, .. }) {
					items[cursor] = item;
				}
				cursor += 1;
			} else {
				items.push(item);
				cursor = items.len();
			}
		}
	}

	pub(super) fn summary(&self) -> String {
		self.receipts
			.iter()
			.rev()
			.take(24)
			.rev()
			.map(|r| {
				format!(
					"#{} {} {} {}: {}\n",
					r.seq,
					r.name,
					clip(archive::safe_text(&r.args), 160),
					if r.ok { "done" } else { "error" },
					clip(
						archive::safe_text(r.result.as_deref().unwrap_or_default()),
						200
					)
				)
			})
			.collect()
	}
}

pub struct Job {
	root: Option<PathBuf>,
	id: String,
	pub(super) ledger: Ledger,
	pub(super) lock: Option<std::sync::Arc<File>>,
	needs_refresh: bool,
	previous: u64,
	revision: Option<(u64, u64)>,
	rolling: Option<checkpoint::Checkpoint>,
	pub(super) error: Option<String>,
	// Retain the already-cloned checkpoint for precise per-tool attribution,
	// even if several calls finish before the next editor frame.
	snapshot: Option<cadenza_model::Project>,
}

impl Job {
	pub(super) fn new(root: Option<PathBuf>, id: String, mut ledger: Ledger, resume: bool) -> Self {
		ledger.since = ledger.sequence;
		Self {
			root,
			id,
			previous: ledger.sequence,
			ledger,
			lock: None,
			needs_refresh: resume,
			revision: None,
			rolling: None,
			error: None,
			snapshot: None,
		}
	}

	/// Held by both the controller and worker until the final manifest is durable.
	pub(super) fn acquire(root: &Path) -> Result<std::sync::Arc<File>, String> {
		archive::prepare(root).map_err(|e| e.to_string())?;
		if root.join(".active").is_symlink() {
			return Err(tr("Invalid conversation data.").into());
		}
		let file = File::options()
			.create(true)
			.truncate(false)
			.read(true)
			.write(true)
			.open(root.join(".active"))
			.map_err(|e| e.to_string())?;
		file.try_lock()
			.map_err(|_| tr("Another agent is working on this project.").to_owned())?;
		Ok(std::sync::Arc::new(file))
	}

	pub(super) fn start(&mut self, session: &SharedSession, label: &str) -> Result<(), String> {
		if self.lock.is_none()
			&& let Some(root) = &self.root
		{
			self.lock = Some(Self::acquire(root)?);
		}
		self.stage(session, label)?;
		self.save()
	}

	fn save(&self) -> Result<(), String> {
		let Some(root) = self.root.as_ref() else {
			return Ok(());
		};
		let mut data = serde_json::to_value(&self.ledger).map_err(|e| e.to_string())?;
		archive::scrub_work(&mut data);
		let mut tmp = tempfile::NamedTempFile::new_in(root).map_err(|e| e.to_string())?;
		serde_json::to_writer(&mut tmp, &data).map_err(|e| e.to_string())?;
		tmp.as_file().sync_all().map_err(|e| e.to_string())?;
		tmp.persist(root.join(format!("job-{}.json", self.id)))
			.map_err(|e| e.to_string())?;
		#[cfg(unix)]
		File::open(root)
			.and_then(|f| f.sync_all())
			.map_err(|e| e.to_string())?;
		Ok(())
	}

	fn stage(&mut self, session: &SharedSession, label: &str) -> Result<(), String> {
		let (key, project) = {
			let guard = session.lock().unwrap_or_else(|e| e.into_inner());
			let key = guard.change_key();
			if self.revision == Some(key) {
				return Ok(());
			}
			(key, guard.document().project().clone())
		};
		let fingerprint = checkpoint::fingerprint(&project);
		if let Some(root) = &self.root
			&& self.ledger.fingerprint != fingerprint
			&& checkpoint::list(root)
				.first()
				.is_none_or(|latest| latest.fingerprint != fingerprint)
		{
			checkpoint::save(root, &project, &clip(label, 140))?;
		}
		self.ledger.fingerprint = fingerprint;
		self.snapshot = Some(project);
		self.revision = Some(key);
		Ok(())
	}

	/// Commit the project before closing the pending operation. Only one
	/// intermediate image is retained per stage regardless of its tool count.
	pub(super) fn capture_edit(
		&mut self,
		session: &SharedSession,
		name: &str,
	) -> Result<Option<Activity>, String> {
		if self.ledger.pending.is_none() {
			return Ok(None);
		}
		let (key, project) = {
			let guard = session.lock().unwrap_or_else(|e| e.into_inner());
			if Some(guard.change_key()) == self.revision {
				return Ok(None);
			}
			(guard.change_key(), guard.document().project().clone())
		};
		if let Some(root) = &self.root {
			let label = self
				.ledger
				.plan
				.get(self.ledger.completed)
				.map(String::as_str)
				.unwrap_or(name);
			let image = checkpoint::save(root, &project, label)?;
			self.ledger.fingerprint.clone_from(&image.fingerprint);
			if let Some(old) = self.rolling.replace(image) {
				checkpoint::retire(root, &old);
			}
		} else {
			self.ledger.fingerprint = checkpoint::fingerprint(&project);
		}
		self.revision = Some(key);
		let edit = self
			.snapshot
			.as_ref()
			.and_then(|before| Activity::between(before, &project, std::time::Instant::now()));
		self.snapshot = Some(project);
		Ok(edit)
	}

	pub(super) fn plan(
		&mut self,
		session: &SharedSession,
		steps: &[String],
		completed: usize,
	) -> Result<(), String> {
		if completed > self.ledger.completed
			&& let Some(step) = steps.get(completed - 1)
		{
			self.stage(session, step)?;
			self.rolling = None;
		}
		self.ledger.plan = steps.to_owned();
		self.ledger.completed = completed;
		self.save()
	}

	pub(super) fn before(
		&mut self,
		session: &SharedSession,
		call: &ToolCall,
		agent: Option<&Subagent>,
	) -> Result<(), String> {
		if let Some(e) = &self.error {
			return Err(e.clone());
		}
		if EXPLAIN_TOOLS.contains(&call.name.as_str()) {
			return Ok(());
		}
		if self.needs_refresh {
			return Err("Read get_project before any new changes after resuming.".into());
		}
		let args = serde_json::from_str::<serde_json::Value>(&call.arguments)
			.map(|v| v.to_string())
			.unwrap_or_else(|_| call.arguments.clone());
		let signature = args.bytes().fold(0xcbf29ce484222325_u64, |h, b| {
			(h ^ u64::from(b)).wrapping_mul(0x100000001b3)
		});
		if let Some(r) = self.ledger.receipts.iter().find(|r| {
			r.seq <= self.previous && r.name == call.name && r.signature == signature && r.ok
		}) {
			return Err(format!(
				"Already completed before interruption (#{}). Verify current state, do not replay. {}",
				r.seq,
				r.result.as_deref().unwrap_or_default()
			));
		}
		self.ledger.sequence += 1;
		self.ledger.pending = Some(Receipt {
			seq: self.ledger.sequence,
			agent: agent.cloned(),
			revision: session
				.lock()
				.unwrap_or_else(|e| e.into_inner())
				.change_key(),
			call_id: clip(&call.id, 128),
			name: call.name.clone(),
			args: clip(&args, 4096),
			signature,
			ok: false,
			result: None,
		});
		if let Err(e) = self.save() {
			self.ledger.pending = None;
			self.error = Some(e.clone());
			return Err(e);
		}
		Ok(())
	}

	pub(super) fn after(&mut self, name: &str, summary: &str, ok: bool) -> Result<(), String> {
		if name == "get_project" && ok {
			self.needs_refresh = false;
		}
		let Some(mut r) = self.ledger.pending.take() else {
			return Ok(());
		};
		r.result = Some(clip(summary, 768));
		r.ok = ok;
		self.ledger.receipts.push(r);
		if self.ledger.receipts.len() > 256 {
			self.ledger.receipts.remove(0);
		}
		self.save()
	}

	pub(super) fn finish(&mut self, session: &SharedSession) -> Result<(), String> {
		self.stage(session, tr("After agent edits"))?;
		self.save()
	}
}
