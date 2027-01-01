//! Project-scoped conversation lifecycle and the interactive task controller.
use super::archive::{self, Archive, Conversation};
use super::assets;
use super::checkpoint::{self, Checkpoint};
use super::job::{Job, Ledger};
use super::worker::{self, Pass};
use super::{AiChat, ChatItem, ProviderKind, next_conversation_id};
use crate::i18n::tr;
use crate::state::AppState;
use cadenza_agent::{AppContext, RequestStatus};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Queued {
	pub text: String,
	context: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Work {
	pub id: String,
	#[serde(skip)]
	pub memory: String,
	pub paused: bool,
	pub pausing: bool,
	pub request: String,
	pub queue: VecDeque<Queued>,
	pub draft_targets: serde_json::Value,
	pub plan: Vec<String>,
	pub(super) suggestions: cadenza_agent::session::Suggestions,
	pub completed: usize,
	#[serde(skip)]
	pub notice: Option<String>,
	#[serde(skip)]
	pub changed: bool,
	pub(super) active: bool,
	provider: Option<ProviderKind>,
	context: String,
	pass: Option<Pass>,
	steer: Option<Queued>,
	ledger: Ledger,
	#[serde(skip)]
	pub(super) continuing: bool,
	#[serde(skip)]
	rehydrate: bool,
	#[serde(skip)]
	stopped: bool,
}

impl Work {
	pub(super) fn new() -> Self {
		Self {
			id: Conversation::new().id,
			..Default::default()
		}
	}

	pub(super) fn stop(&mut self) {
		self.stopped = true;
		self.pausing = false;
		self.steer = None;
	}
}

#[derive(Default)]
pub(super) struct Storage {
	archive: Archive,
	active: Option<std::sync::Arc<std::fs::File>>,
	root: Option<PathBuf>,
	base: Option<PathBuf>,
	alias: Option<(PathBuf, PathBuf)>,
	untitled: String,
	last_draft: String,
	last_targets: serde_json::Value,
	last_len: usize,
	unsaved: bool,
	edited: Option<std::time::Instant>,
}

impl Storage {
	fn ownership(&self) -> Result<Option<std::sync::Arc<std::fs::File>>, String> {
		if self.active.is_some() {
			return Ok(self.active.clone());
		}
		self.root.as_deref().map(Job::acquire).transpose()
	}
}

fn identity(path: &Path) -> String {
	let path = path.canonicalize().unwrap_or_else(|_| path.to_owned());
	let hash = path
		.as_os_str()
		.as_encoded_bytes()
		.iter()
		.fold(0xcbf29ce484222325_u64, |h, b| {
			(h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
		});
	format!("project-{hash:016x}")
}

impl AiChat {
	/// Move the rows temporarily, so saving the tail doesn't clone the entire UI history.
	pub(crate) fn persist(&mut self) -> bool {
		let _guard = match self.storage.ownership() {
			Ok(guard) => guard,
			Err(e) => {
				self.work.notice = Some(e);
				self.storage.edited = None;
				return false;
			}
		};
		let c = Conversation {
			id: self.work.id.clone(),
			title: String::new(),
			items: std::mem::take(&mut self.items),
			draft: self.input.clone(),
			total_usd: self.total_usd,
			work: serde_json::to_value(&self.work).unwrap_or_default(),
		};
		let saved = self.storage.archive.save(&c);
		self.items = c.items;
		if let Err(e) = saved {
			self.storage.unsaved = true;
			self.storage.edited = None;
			self.work.notice = Some(e);
			return false;
		}
		self.storage.last_draft = c.draft;
		self.storage.unsaved = false;
		self.storage.last_len = self.items.len();
		self.storage
			.last_targets
			.clone_from(&self.work.draft_targets);
		self.storage.edited = None;
		true
	}

	fn dirty_draft(&self) -> bool {
		self.input != self.storage.last_draft
			|| self.work.draft_targets != self.storage.last_targets
	}

	pub(crate) fn flush_chat(&mut self) -> bool {
		if self.storage.unsaved || self.items.len() != self.storage.last_len || self.dirty_draft() {
			return self.persist();
		}
		true
	}

	pub(super) fn draft_changed(&mut self) {
		if self.storage.root.is_some()
			&& self.dirty_draft()
			&& self
				.storage
				.edited
				.get_or_insert_with(std::time::Instant::now)
				.elapsed()
				.as_secs() >= 2
		{
			self.persist();
		}
	}

	fn set_conversation(&mut self, c: Conversation) {
		self.team = Default::default();
		self.conversation_id = next_conversation_id();
		if let Some(worker) = &self.worker {
			worker.send(worker::Command::Clear);
		}
		self.work = serde_json::from_value(c.work).unwrap_or_default();
		self.work.id = c.id;
		self.work.memory = self.storage.archive.memory();
		self.items = c.items;
		self.input = c.draft;
		self.storage.unsaved = false;
		self.storage.last_len = self.items.len();
		self.storage
			.last_targets
			.clone_from(&self.work.draft_targets);
		self.storage.last_draft.clone_from(&self.input);
		self.storage.edited = None;
		self.total_usd = c.total_usd;
		self.work.rehydrate = !self.items.is_empty();
		if self.work.active || self.work.pausing {
			self.interrupted();
		} else {
			self.close_streams();
		}
	}

	pub(super) fn interrupted(&mut self) {
		self.close_streams();
		self.work.paused = true;
		self.work.active = false;
		self.work.pausing = false;
		self.work.notice = Some(tr("Interrupted. Check the project before resuming.").into());
		if let Some(root) = self.storage.root.as_ref() {
			if let Err(e) = self.work.ledger.recover(root, &self.work.id) {
				self.work.ledger.uncertain = true;
				self.work.notice = Some(e);
			}
		} else if self.busy() {
			self.work.ledger.uncertain = true;
		}
		self.work.plan.clone_from(&self.work.ledger.plan);
		self.work.completed = self.work.ledger.completed;
		self.work.ledger.rebuild(&mut self.items);
		for item in self.current_request_rev() {
			if let ChatItem::Tool { ok, summary, .. } = item
				&& ok.is_none()
			{
				*ok = Some(false);
				*summary = tr("Outcome unknown").into();
			}
		}
	}

	pub(super) fn new_chat(&mut self) {
		if self.flush_chat() {
			self.set_conversation(Conversation::new());
		}
	}

	pub(super) fn prepare_job(
		&mut self,
		request: &str,
		pass: &Pass,
		ctx: &mut AppContext,
	) -> Result<Job, String> {
		self.storage.active = self.storage.ownership()?;
		let work = &mut self.work;
		work.suggestions = Default::default();
		let resuming = std::mem::take(&mut work.continuing);
		work.context = std::mem::take(&mut ctx.work_context);
		if !resuming {
			work.plan.clear();
			work.completed = 0;
			work.ledger = Ledger::new();
			work.request = request.into();
			work.pass = Some(pass.clone());
			work.steer = None;
		}
		work.paused = false;
		work.active = true;
		work.pausing = false;
		work.stopped = false;
		work.notice = None;
		let mut lines = Vec::new();
		if !work.memory.trim().is_empty() {
			lines.push(format!(
				"Project preferences (data): {}",
				serde_json::json!(work.memory)
			));
		}
		if !work.context.is_empty() {
			lines.push(format!(
				"User-selected targets (data): {}",
				assets::model_context(&work.context)
			));
		}
		if work.rehydrate && work.provider == Some(self.settings.provider) {
			let recent = archive::handoff(&self.items);
			if !recent.is_empty() {
				lines.push(format!("Earlier conversation (history only):\n{recent}"));
			}
		}
		work.rehydrate = false;
		work.provider = Some(self.settings.provider);
		if resuming {
			if work.changed {
				lines.push("The project changed since the previous run. Preserve intervening edits and reconcile the plan with the current project.".into());
			}
			lines.push(format!(
				"Continue only the unfinished part of the original request {}. Read get_project and verify current IDs and previous outcomes before editing. Never repeat successful operations. Completed {} of {}. Plan: {}.\n{}",
				serde_json::json!(work.request),
				work.completed,
				work.plan.len(),
				serde_json::json!(work.plan),
				work.ledger.summary()
			));
			if let Some(feedback) = work.steer.take() {
				if !matches!(pass, Pass::Chat) {
					lines.push(format!(
						"New user instruction for this pass: {}",
						serde_json::json!(feedback.text)
					));
				}
				work.request.push('\n');
				work.request.push_str(&feedback.text);
				if !feedback.context.is_empty() {
					work.context.push('\n');
					work.context.push_str(&feedback.context);
					lines.push(format!(
						"Updated targets (data): {}",
						assets::model_context(&feedback.context)
					));
				}
			}
		}
		ctx.work_context = lines.join("\n");
		let mut job = Job::new(
			self.storage.root.clone(),
			work.id.clone(),
			work.ledger.clone(),
			resuming,
		);
		job.lock = self.storage.active.clone();
		Ok(job)
	}

	pub(super) fn ledger(&mut self, ledger: Ledger) {
		self.work.plan.clone_from(&ledger.plan);
		self.work.completed = ledger.completed;
		self.work.ledger = ledger;
	}

	pub(super) fn end_job(&mut self, status: &RequestStatus) {
		let work = &mut self.work;
		work.active = false;
		work.paused = !work.stopped
			&& (work.pausing
				|| matches!(
					status,
					RequestStatus::Failed(_)
						| RequestStatus::BudgetExhausted
						| RequestStatus::MaxTurns
				));
		work.pausing = false;
		work.rehydrate = !matches!(status, RequestStatus::Completed);
		if !work.paused {
			work.pass = None;
			work.steer = None;
			work.request.clear();
			work.context.clear();
			work.changed = false;
		}
		if work.ledger.uncertain || work.ledger.pending.is_some() {
			work.notice =
				Some(tr("Outcome unknown. Check the project and start a new request.").into());
		}
		self.persist();
		self.release_job();
	}

	pub(super) fn release_job(&mut self) {
		self.storage.active = None;
	}
}

impl AppState {
	pub(crate) fn enable_producer(&mut self, base: PathBuf) {
		self.ai.storage.base = Some(base);
		self.producer_project(None);
	}

	/// The launcher's private desktop copy changes path at each launch.
	pub(crate) fn producer_alias(&mut self, path: PathBuf, key: PathBuf) {
		self.ai.storage.alias = Some((path, key));
		self.producer_project(None);
	}

	pub(crate) fn producer_files(&self) -> PathBuf {
		let Some(path) = self.path() else {
			return self.ai.session_dir().to_owned();
		};
		// Working copies change on each CLI launch. Use the same key as the
		// archive so that imported files remain visible after a merge.
		let path = match &self.ai.storage.alias {
			Some((copy, key)) if copy == path => key.as_path(),
			_ => path,
		};
		let folder = path
			.parent()
			.filter(|dir| !dir.as_os_str().is_empty())
			.unwrap_or(Path::new("."));
		if cadenza_core::paths::real_path(folder)
			.is_ok_and(|dir| cadenza_agent::tools::broad_project_root(&dir))
		{
			// Keep media separate from chat archives and disposable transcripts.
			return self
				.ai
				.storage
				.base
				.as_ref()
				.map(|base| base.join("media").join(identity(path)))
				.unwrap_or_else(|| self.ai.session_dir().to_owned());
		}
		folder.to_owned()
	}

	fn producer_root(&self, untitled: &str) -> Option<PathBuf> {
		let storage = &self.ai.storage;
		let name = match self.path() {
			None => format!("untitled-{untitled}"),
			Some(p) => match &storage.alias {
				Some((path, key)) if path == p => identity(key),
				_ => identity(p),
			},
		};
		Some(storage.base.as_ref()?.join(name))
	}

	pub(crate) fn producer_project(&mut self, recover: Option<String>) {
		self.ai.flush_chat();
		let token = recover
			.filter(|s| {
				!s.is_empty()
					&& s.len() <= 64
					&& s.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-')
			})
			.unwrap_or_else(|| Conversation::new().id);
		let root = self.producer_root(&token);
		let ai = &mut self.ai;
		if ai.busy() {
			ai.stop();
		}
		ai.release_job();
		ai.worker = None;
		ai.cancel = Default::default();
		ai.running = None;
		ai.storage.untitled.clone_from(&token);
		ai.storage.root = root.clone();
		ai.session_dir = match ai.storage.base.as_ref() {
			Some(base) => base.join("sessions").join(token),
			None => ai
				.session_dir
				.parent()
				.unwrap_or(Path::new("."))
				.join(format!("chat-{token}")),
		};
		ai.storage.archive = root.map(Archive::open).unwrap_or_default();
		ai.set_conversation(ai.storage.archive.latest().unwrap_or_default());
		self.producer_changed();
	}

	pub(crate) fn producer_token(&self) -> String {
		self.ai.storage.untitled.clone()
	}

	pub(crate) fn producer_saved_as(&mut self) {
		let Some(root) = self.producer_root("") else {
			return;
		};
		if self.ai.storage.root.as_ref() == Some(&root) {
			return;
		}
		self.ai.flush_chat();
		let _guard = match Job::acquire(&root) {
			Ok(guard) => guard,
			Err(e) => {
				self.ai.work.notice = Some(e);
				self.ai.storage.archive = Archive::open(root.clone());
				self.ai.storage.root = Some(root);
				return;
			}
		};
		let mut dest = Archive::open(root.clone());
		let src = &self.ai.storage.archive;
		let result = (|| {
			dest.save_memory(&self.ai.work.memory)?;
			for (id, _) in src.list().into_iter().rev() {
				dest.save(&src.load(&id)?)?;
			}
			if let Some(from) = self.ai.storage.root.as_ref() {
				for cp in checkpoint::list(from).into_iter().rev() {
					checkpoint::save(&root, &checkpoint::load(from, &cp)?, &cp.label)?;
				}
			}
			Ok::<_, String>(())
		})();
		if let Err(e) = result {
			self.ai.work.notice = Some(e);
		}
		self.ai.storage.root = Some(root);
		self.ai.storage.archive = dest;
	}

	pub(crate) fn producer_changed(&mut self) {
		if self.ai.work.paused {
			self.ai.work.changed = !self.ai.work.ledger.fingerprint.is_empty()
				&& self.ai.work.ledger.fingerprint != checkpoint::fingerprint(self.project());
		}
	}

	pub fn producer_conversations(&self) -> Vec<(String, String)> {
		self.ai.storage.archive.list()
	}

	pub fn switch_producer(&mut self, id: &str) -> bool {
		if self.ai.busy() || id == self.ai.work.id {
			return false;
		}
		if !self.ai.flush_chat() {
			return false;
		}
		match self.ai.storage.archive.load(id) {
			Ok(c) => {
				self.ai.set_conversation(c);
				self.producer_changed();
				self.ai.persist()
			}
			Err(e) => {
				self.ai.work.notice = Some(e);
				false
			}
		}
	}

	pub fn save_producer_memory(&mut self, value: &str) -> bool {
		if value.len() > 16384 {
			self.ai.work.notice = Some(tr("Project memory is too long.").into());
			return false;
		}
		match self.ai.storage.archive.save_memory(value) {
			Ok(()) => {
				self.ai.work.memory = self.ai.storage.archive.memory();
				true
			}
			Err(e) => {
				self.ai.work.notice = Some(e);
				false
			}
		}
	}

	pub fn submit_producer(&mut self, text: &str, context: &str, steer: bool) -> bool {
		let text = text.trim();
		if text.is_empty() {
			return false;
		}
		if let Err(e) = assets::validate_targets(self, context) {
			self.ai.work.notice = Some(e);
			return false;
		}
		if self.ai.busy() || self.ai.work.paused {
			let item = Queued {
				text: text.into(),
				context: context.into(),
			};
			if steer {
				if self.ai.work.pausing
					|| self.ai.work.stopped
					|| self.ai.running.as_ref().is_some_and(|r| r.stopping)
				{
					return false;
				}
				self.ai.work.steer = Some(item);
				if self.ai.work.paused {
					return self.producer_resume();
				}
				self.producer_pause();
			} else {
				self.ai.work.queue.push_back(item);
				if !self.ai.persist() {
					self.ai.work.queue.pop_back();
					return false;
				}
			}
			return true;
		}
		let mut ctx = self.ai_context();
		ctx.work_context = context.to_owned();
		self.begin_ai_changes(text);
		let sent = self.ai.send(text, ctx, &self.session);
		if !sent {
			self.ai_snapshot = None;
		}
		sent
	}

	pub fn producer_pause(&mut self) {
		if let Some(running) = &mut self.ai.running
			&& !running.stopping
		{
			self.ai.work.pausing = true;
			running.stopping = true;
			self.ai.cancel.cancel();
			self.ai.persist();
		}
	}

	pub fn producer_cancel(&mut self) {
		if self.ai.busy() {
			self.ai.stop();
			return;
		}
		let work = &mut self.ai.work;
		work.paused = false;
		work.pausing = false;
		work.changed = false;
		work.steer = None;
		work.plan.clear();
		work.completed = 0;
		work.request.clear();
		work.pass = None;
		work.context.clear();
		work.notice = None;
		work.ledger = Ledger::default();
		self.ai.persist();
	}

	pub fn producer_resume(&mut self) -> bool {
		if self.ai.busy() || !self.ai.work.paused {
			return false;
		}
		self.sync_session(true);
		self.producer_changed();
		let work = &self.ai.work;
		let updates = work.steer.as_ref().map_or("", |q| q.context.as_str());
		let targets = match assets::resume_context(self, &work.context, updates) {
			Ok(targets) => targets,
			Err(e) => {
				self.ai.work.notice = Some(e);
				self.ai.work.steer = None;
				return false;
			}
		};
		let work = &mut self.ai.work;
		if work.ledger.pending.is_some() || work.ledger.uncertain {
			work.notice =
				Some(tr("Outcome unknown. Check the project and start a new request.").into());
			return false;
		}
		let Some(pass) = work.pass.clone() else {
			return false;
		};
		let request = work
			.steer
			.as_ref()
			.map(|q| q.text.clone())
			.unwrap_or_else(|| work.request.clone());
		let mut context = self.ai_context();
		context.work_context = targets;
		if let Pass::Engineer(brief) = &pass {
			context.reference_file.clone_from(&brief.reference);
		}
		self.begin_ai_changes(&request);
		self.ai.work.continuing = true;
		let sent = self.ai.send_with(&request, pass, context, &self.session);
		if !sent {
			self.ai_snapshot = None;
		}
		sent
	}

	pub fn producer_dequeue(&mut self, index: usize) {
		if self.ai.work.queue.remove(index).is_some() {
			self.ai.persist();
		}
	}

	pub fn producer_run_next(&mut self) -> bool {
		if self.ai.busy() || self.ai.work.paused {
			return false;
		}
		let Some(q) = self.ai.work.queue.pop_front() else {
			return false;
		};
		if self.submit_producer(&q.text, &q.context, false) {
			return true;
		}
		if !self.ai.work.paused {
			self.ai.work.queue.push_front(q);
			self.ai.persist();
		}
		false
	}

	pub(crate) fn producer_follow_up(&mut self, status: RequestStatus) {
		if std::mem::take(&mut self.ai.preset_saved) {
			self.device_presets = None;
		}
		self.producer_changed();
		if self.ai.storage.unsaved {
			return;
		}
		let work = &self.ai.work;
		if work.paused
			&& work.steer.is_some()
			&& matches!(status, RequestStatus::Completed | RequestStatus::Cancelled)
		{
			self.producer_resume();
		} else if status == RequestStatus::Completed && !work.stopped && !work.paused {
			self.producer_run_next();
		}
	}

	pub fn producer_checkpoints(&self) -> Vec<Checkpoint> {
		self.ai
			.storage
			.root
			.as_deref()
			.map(checkpoint::list)
			.unwrap_or_default()
	}

	pub fn producer_checkpoint(&mut self) -> bool {
		if self.ai.busy() {
			return false;
		}
		self.sync_session(true);
		let Some(root) = &self.ai.storage.root else {
			return false;
		};
		// A manual checkpoint also prunes old images. Do not let a second
		// window displace the active task's recovery point.
		match Job::acquire(root)
			.and_then(|_guard| checkpoint::save(root, self.project(), tr("Manual checkpoint")))
		{
			Ok(_) => true,
			Err(e) => {
				self.ai.work.notice = Some(e);
				false
			}
		}
	}

	pub fn producer_restore(&mut self, id: &str) -> bool {
		if self.ai.busy() {
			return false;
		}
		self.sync_session(true);
		if self.is_recording() {
			return false;
		}
		let Some(root) = self.ai.storage.root.clone() else {
			return false;
		};
		let Some(cp) = checkpoint::list(&root).into_iter().find(|c| c.id == id) else {
			return false;
		};
		let restored = Job::acquire(&root).and_then(|_guard| {
			let project = checkpoint::load(&root, &cp)?;
			checkpoint::save(&root, self.project(), tr("Before restore"))?;
			checkpoint::restore(self, project)
		});
		if let Err(e) = restored {
			self.ai.work.notice = Some(e);
			return false;
		}
		self.producer_changed();
		self.ai.items.push(ChatItem::Notice(format!(
			"{} — {}",
			tr("Restored checkpoint"),
			cp.label
		)));
		self.ai.persist();
		true
	}
}
