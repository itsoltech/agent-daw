//! Undoable editing session over a [`Project`].

use crate::apply::{apply, apply_all};
use crate::command::Command;
use crate::error::ModelError;
use crate::project::{FORMAT_VERSION, Project};

#[derive(Debug, Clone, PartialEq)]
struct Entry {
	label: String,
	change: Change,
}

#[derive(Debug, Clone, PartialEq)]
enum Change {
	Commands {
		forward: Command,
		inverse: Vec<Command>,
	},
	/// Only the other side of a restore is kept. Both undo and redo swap it in.
	Snapshot(Project),
}

impl Change {
	fn undo(&mut self, project: &mut Project) -> Result<(), ModelError> {
		match self {
			Self::Commands { inverse, .. } => {
				apply_all(project, inverse)?;
			}
			Self::Snapshot(other) => std::mem::swap(project, other),
		}
		Ok(())
	}

	fn redo(&mut self, project: &mut Project) -> Result<(), ModelError> {
		match self {
			Self::Commands { forward, inverse } => *inverse = apply(project, forward)?,
			Self::Snapshot(other) => std::mem::swap(project, other),
		}
		Ok(())
	}
}

/// An open undo group (see [`Document::begin_group`]).
#[derive(Debug, Clone, PartialEq)]
struct Group {
	label: String,
	/// Undo entries below this index predate the group.
	undo_len: usize,
	/// Redo stack size when the group began.
	redo_len: usize,
	/// Nested `begin_group` calls; only the outermost one folds.
	depth: u32,
}

/// Owns a [`Project`] and records every [`Command`] or snapshot restore with its inverse.
///
/// Undo groups fold everything executed between [`Document::begin_group`] and
/// [`Document::end_group`] into ONE undo step (a `Batch` labelled with the group's label),
/// e.g. all the edits the AI makes for one request. Inside a group `undo` only reverts the
/// group's own steps.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
	project: Project,
	undo: Vec<Entry>,
	redo: Vec<Entry>,
	group: Option<Group>,
	/// Bumped by every change to the project or the history (observers poll it).
	revision: u64,
}

impl Document {
	pub fn new(project: Project) -> Self {
		Self {
			project,
			undo: Vec::new(),
			redo: Vec::new(),
			group: None,
			revision: 0,
		}
	}

	/// Counter bumped by every successful edit/restore/undo/redo, group fold or abort, and
	/// history clear: cheap change detection for observers sharing the document.
	pub fn revision(&self) -> u64 {
		self.revision
	}

	pub fn project(&self) -> &Project {
		&self.project
	}

	pub fn into_project(self) -> Project {
		self.project
	}

	/// Validates and applies `cmd` atomically. On success the command becomes undoable and
	/// the redo stack is cleared; on error nothing changes.
	pub fn execute(&mut self, cmd: Command) -> Result<(), ModelError> {
		let inverse = apply(&mut self.project, &cmd)?;
		self.record(Entry {
			label: cmd.label(),
			change: Change::Commands {
				forward: cmd,
				inverse,
			},
		});
		Ok(())
	}

	/// Validates and restores a snapshot as one undo step in this document. Supply an
	/// in-memory project or a normalized project from [`Project::from_json_str`].
	/// Restores stay outside the serialized command API and cannot join command groups.
	pub fn restore_snapshot(
		&mut self,
		project: Project,
		label: impl Into<String>,
	) -> Result<(), ModelError> {
		if self.in_group() {
			return Err(ModelError::invalid(
				"snapshot restore",
				"open undo group",
				"finish the group first",
			));
		}
		if !(1..=FORMAT_VERSION).contains(&project.format_version) {
			return Err(ModelError::UnsupportedFormatVersion {
				found: project.format_version.into(),
				supported: FORMAT_VERSION,
			});
		}
		project.validate()?;
		if project != self.project {
			let label = label.into();
			let previous = std::mem::replace(&mut self.project, project);
			self.record(Entry {
				label,
				change: Change::Snapshot(previous),
			});
		}
		Ok(())
	}

	fn record(&mut self, entry: Entry) {
		self.undo.push(entry);
		self.redo.clear();
		if let Some(g) = &mut self.group {
			g.redo_len = 0;
		}
		self.revision += 1;
	}

	/// Reverts the last executed command and returns its label.
	pub fn undo(&mut self) -> Result<String, ModelError> {
		let floor = self.group.as_ref().map_or(0, |g| g.undo_len);
		if self.undo.len() <= floor {
			return Err(ModelError::NothingToUndo);
		}
		let mut entry = self.undo.pop().ok_or(ModelError::NothingToUndo)?;
		match entry.change.undo(&mut self.project) {
			Ok(()) => {
				let label = entry.label.clone();
				self.redo.push(entry);
				self.revision += 1;
				Ok(label)
			}
			Err(e) => {
				self.undo.push(entry);
				Err(e)
			}
		}
	}

	/// Re-applies the last undone command and returns its label.
	pub fn redo(&mut self) -> Result<String, ModelError> {
		if let Some(g) = &self.group
			&& self.redo.len() <= g.redo_len
		{
			// The steps undone before the group are not the group's to redo.
			return Err(ModelError::NothingToRedo);
		}
		let mut entry = self.redo.pop().ok_or(ModelError::NothingToRedo)?;
		match entry.change.redo(&mut self.project) {
			Ok(()) => {
				let label = entry.label.clone();
				self.undo.push(entry);
				self.revision += 1;
				Ok(label)
			}
			Err(e) => {
				self.redo.push(entry);
				Err(e)
			}
		}
	}

	pub fn can_undo(&self) -> bool {
		!self.undo.is_empty()
	}

	pub fn can_redo(&self) -> bool {
		!self.redo.is_empty()
	}

	/// Labels of undoable steps, oldest first.
	pub fn history_labels(&self) -> Vec<&str> {
		self.undo.iter().map(|e| e.label.as_str()).collect()
	}

	/// Labels of redoable steps, next redo first.
	pub fn redo_labels(&self) -> Vec<&str> {
		self.redo.iter().rev().map(|e| e.label.as_str()).collect()
	}

	pub fn clear_history(&mut self) {
		self.undo.clear();
		self.redo.clear();
		if let Some(g) = &mut self.group {
			g.undo_len = 0;
			g.redo_len = 0;
		}
		self.revision += 1;
	}

	/// Starts folding the following commands into one undo step labelled `label`. Groups
	/// nest: inner `begin_group`/`end_group` pairs only count depth, the outermost label
	/// wins.
	pub fn begin_group(&mut self, label: impl Into<String>) {
		match &mut self.group {
			Some(g) => g.depth += 1,
			None => {
				self.group = Some(Group {
					label: label.into(),
					undo_len: self.undo.len(),
					redo_len: self.redo.len(),
					depth: 1,
				})
			}
		}
	}

	/// Whether an undo group is open.
	pub fn in_group(&self) -> bool {
		self.group.is_some()
	}

	/// Closes the innermost group. Closing the outermost one folds every step executed
	/// in it into a single undo entry (nothing happens for an empty group). Returns true
	/// when a step was folded; calling it without an open group does nothing.
	pub fn end_group(&mut self) -> bool {
		let Some(g) = &mut self.group else {
			return false;
		};
		if g.depth > 1 {
			g.depth -= 1;
			return false;
		}
		let g = self.group.take().expect("checked above");
		if self.undo.len() < g.undo_len {
			return false;
		}
		let steps: Vec<Entry> = self.undo.drain(g.undo_len..).collect();
		// Steps the group undid and did not redo were its own scratch work.
		self.redo.truncate(g.redo_len);
		if steps.is_empty() {
			return false;
		}
		let mut commands = Vec::with_capacity(steps.len());
		let mut inverse = Vec::new();
		for step in steps.into_iter().rev() {
			let Change::Commands {
				forward,
				inverse: undo,
			} = step.change
			else {
				unreachable!("restore_snapshot rejects open groups");
			};
			commands.push(forward);
			inverse.extend(undo);
		}
		commands.reverse();
		let forward = Command::Batch {
			label: g.label.clone(),
			commands,
		};
		self.undo.push(Entry {
			label: g.label,
			change: Change::Commands { forward, inverse },
		});
		self.revision += 1;
		true
	}

	/// Closes the group (whatever its depth) and reverts every step executed in it, as
	/// if it never happened. Returns how many steps were reverted.
	pub fn abort_group(&mut self) -> Result<usize, ModelError> {
		let Some(g) = self.group.take() else {
			return Ok(0);
		};
		let mut reverted = 0;
		while self.undo.len() > g.undo_len {
			let mut entry = self.undo.pop().expect("length checked");
			if let Err(e) = entry.change.undo(&mut self.project) {
				self.undo.push(entry);
				self.revision += 1;
				return Err(e);
			}
			reverted += 1;
		}
		self.redo.truncate(g.redo_len);
		self.revision += 1;
		Ok(reverted)
	}
}

impl From<Project> for Document {
	fn from(project: Project) -> Self {
		Self::new(project)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use cadenza_core::Tick;

	fn tempo(bpm: f64) -> Command {
		Command::SetTempo {
			tick: Tick::ZERO,
			bpm,
		}
	}

	#[test]
	fn snapshot_is_one_reversible_edit_between_command_groups() {
		let original = Project::new("Song");
		let mut doc = Document::new(original.clone());
		doc.begin_group("Earlier");
		doc.execute(tempo(90.0)).unwrap();
		doc.end_group();
		let earlier = doc.project().clone();
		doc.execute(tempo(80.0)).unwrap();
		doc.undo().unwrap();
		let revision = doc.revision();
		let snapshot = Project::new("Original name");
		doc.restore_snapshot(snapshot.clone(), "Restore").unwrap();
		assert_eq!(doc.revision(), revision + 1);
		assert_eq!(doc.history_labels(), ["Earlier", "Restore"]);
		assert!(!doc.can_redo());
		doc.begin_group("Later");
		doc.execute(tempo(150.0)).unwrap();
		doc.end_group();
		let later = doc.project().clone();
		doc.undo().unwrap();
		assert_eq!(doc.project(), &snapshot);
		assert_eq!(doc.undo().unwrap(), "Restore");
		assert_eq!(doc.project(), &earlier);
		doc.begin_group("Intervening group");
		assert_eq!(doc.redo(), Err(ModelError::NothingToRedo));
		assert_eq!(doc.undo(), Err(ModelError::NothingToUndo));
		assert!(!doc.end_group());
		doc.undo().unwrap();
		assert_eq!(doc.project(), &original);
		doc.redo().unwrap();
		assert_eq!(doc.redo().unwrap(), "Restore");
		assert_eq!(doc.project(), &snapshot);
		doc.redo().unwrap();
		assert_eq!(doc.project(), &later);
	}

	#[test]
	fn rejected_and_redundant_restores_leave_history_intact() {
		let mut doc = Document::new(Project::new("Original"));
		doc.execute(tempo(90.0)).unwrap();
		doc.undo().unwrap();
		let before = doc.clone();
		doc.restore_snapshot(doc.project().clone(), "Same").unwrap();
		let mut invalid = Project::new("Broken");
		invalid.master.pan = 2.0;
		assert!(doc.restore_snapshot(invalid, "Invalid").is_err());
		let mut future = Project::new("Future");
		future.format_version = FORMAT_VERSION + 1;
		assert!(doc.restore_snapshot(future, "Invalid").is_err());
		doc.begin_group("AI");
		assert!(
			doc.restore_snapshot(Project::new("Other"), "Restore")
				.is_err()
		);
		assert!(!doc.end_group());
		assert_eq!(doc, before);
	}
}
