//! Bind one Windows source and its independent default backup directory.

use std::{ffi::OsStr, path::Path};

use starbank_backup::BackupRecord;

use super::GuardedSource;
use crate::{
	CommitIntent, CommitOutcome, FileSnapshot, StorageError, WindowsDefaultBackupDirectory,
	WindowsSourceReadGuard, windows::read_guarded_snapshot,
};

#[derive(Clone, Copy)]
pub(super) struct GuardedDefault<'a> {
	source: GuardedSource<'a>,
	directory: &'a WindowsDefaultBackupDirectory,
}

impl<'a> GuardedDefault<'a> {
	pub(super) fn new(
		path: &'a Path,
		guard: &'a WindowsSourceReadGuard,
		directory: &'a WindowsDefaultBackupDirectory,
	) -> Result<Self, StorageError> {
		if !path.is_absolute() {
			return Err(StorageError::UnsafePath(
				"the managed backup source must be absolute",
			));
		}
		guard.require_source_path(path)?;
		let parent = path.parent().ok_or(StorageError::Conflict)?;
		if guard.ancestor_identity(parent)? == directory.identity() {
			return Err(StorageError::Conflict);
		}
		directory.validate()?;
		Ok(Self {
			source: GuardedSource { path, guard },
			directory,
		})
	}

	pub(super) fn read_source_or_child(
		&self,
		path: &Path,
		max_bytes: usize,
	) -> Result<FileSnapshot, StorageError> {
		if path.as_os_str() == self.source.path.as_os_str() {
			self.source.guard.require_source_path(path)?;
			return read_guarded_snapshot(path, max_bytes, self.source.guard);
		}
		self.read_child(path, max_bytes)
	}

	pub(super) fn read_child(
		&self,
		path: &Path,
		max_bytes: usize,
	) -> Result<FileSnapshot, StorageError> {
		self.directory
			.read_snapshot(self.child_leaf(path)?, max_bytes)
	}

	pub(super) fn create_child(
		&self,
		path: &Path,
		bytes: &[u8],
		intent: CommitIntent<'_>,
		max_bytes: usize,
	) -> CommitOutcome {
		if !matches!(intent, CommitIntent::CreateNew) {
			return CommitOutcome::RejectedUnchanged(StorageError::Conflict);
		}
		match self.child_leaf(path) {
			Ok(leaf) => self.directory.create_new(leaf, bytes, max_bytes),
			Err(error) => CommitOutcome::RejectedUnchanged(error),
		}
	}

	pub(super) fn require_record(&self, record: &BackupRecord) -> Result<(), StorageError> {
		if record.source().path().as_os_str() != self.source.path.as_os_str() {
			return Err(StorageError::Conflict);
		}
		self.child_leaf(record.id().path()).map(|_| ())
	}

	fn child_leaf<'path>(&self, path: &'path Path) -> Result<&'path OsStr, StorageError> {
		// Path components can normalize separators and dot components. Compare the
		// raw parent first, and only accept the complete raw final component.
		let mut raw = path
			.as_os_str()
			.as_encoded_bytes()
			.rsplitn(2, |byte| matches!(byte, b'/' | b'\\'));
		let raw_leaf = raw.next();
		if raw.next() != Some(self.directory.path().as_os_str().as_encoded_bytes()) {
			return Err(StorageError::Conflict);
		}
		path.file_name()
			.filter(|leaf| Some(leaf.as_encoded_bytes()) == raw_leaf)
			.ok_or(StorageError::UnsafePath(
				"the managed backup path must end with a direct file name",
			))
	}
}
