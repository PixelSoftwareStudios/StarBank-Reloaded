use std::{io, path::Path};

use starbank_backup::{
	BackupRecord, BackupStorage, CommitState, ReadFailure, RecordFailure, Snapshot, StorageIntent,
};

use crate::{
	BackupDirectory, CommitIntent, CommitIssue, CommitOutcome, CommitReceipt, FileSnapshot,
	Fingerprint, StorageError,
	backup_metadata::{MAX_METADATA_BYTES, Metadata, sidecar_path},
	commit, read_snapshot,
};

#[cfg(windows)]
use crate::{WindowsDefaultBackupDirectory, WindowsSourceReadGuard};
#[cfg(windows)]
use guarded_default::GuardedDefault;

#[cfg(windows)]
mod guarded_default;

#[derive(Clone, Copy)]
pub(super) struct NativeStorage<'a> {
	access: Access<'a>,
	read_limit: usize,
}

#[derive(Clone, Copy)]
enum Access<'a> {
	Native {
		destination: Option<&'a BackupDirectory>,
		selected: Option<&'a BackupDirectory>,
	},
	#[cfg(windows)]
	GuardedCreate(GuardedSource<'a>),
	#[cfg(windows)]
	GuardedRead(GuardedSource<'a>),
	#[cfg(windows)]
	GuardedDefaultCreate(GuardedDefault<'a>),
	#[cfg(windows)]
	GuardedDefaultRead(GuardedDefault<'a>),
}

#[cfg(windows)]
#[derive(Clone, Copy)]
struct GuardedSource<'a> {
	path: &'a Path,
	guard: &'a WindowsSourceReadGuard,
}

impl<'a> NativeStorage<'a> {
	pub(super) fn new(destination: Option<&'a BackupDirectory>) -> Self {
		Self::between(destination, None)
	}

	pub(super) fn between(
		destination: Option<&'a BackupDirectory>,
		selected: Option<&'a BackupDirectory>,
	) -> Self {
		Self {
			access: Access::Native {
				destination,
				selected,
			},
			read_limit: usize::MAX,
		}
	}

	#[cfg(windows)]
	pub(super) fn guarded_adjacent(
		path: &'a Path,
		guard: &'a crate::WindowsSourceReadGuard,
	) -> Self {
		Self {
			access: Access::GuardedCreate(GuardedSource { path, guard }),
			read_limit: usize::MAX,
		}
	}

	#[cfg(windows)]
	pub(super) fn read_guarded_adjacent(
		path: &'a Path,
		guard: &'a crate::WindowsSourceReadGuard,
	) -> Self {
		Self {
			access: Access::GuardedRead(GuardedSource { path, guard }),
			read_limit: usize::MAX,
		}
	}

	#[cfg(windows)]
	pub(super) fn guarded_default(
		path: &'a Path,
		guard: &'a WindowsSourceReadGuard,
		directory: &'a WindowsDefaultBackupDirectory,
	) -> Result<Self, StorageError> {
		Ok(Self {
			access: Access::GuardedDefaultCreate(GuardedDefault::new(path, guard, directory)?),
			read_limit: usize::MAX,
		})
	}

	#[cfg(windows)]
	pub(super) fn read_guarded_default(
		path: &'a Path,
		guard: &'a WindowsSourceReadGuard,
		directory: &'a WindowsDefaultBackupDirectory,
	) -> Result<Self, StorageError> {
		Ok(Self {
			access: Access::GuardedDefaultRead(GuardedDefault::new(path, guard, directory)?),
			read_limit: usize::MAX,
		})
	}

	pub(super) fn with_read_limit(mut self, limit: usize) -> Self {
		self.read_limit = limit;
		self
	}

	pub(super) fn read_file(
		&self,
		path: &Path,
		max_bytes: usize,
	) -> Result<FileSnapshot, StorageError> {
		match self.access {
			#[cfg(windows)]
			Access::GuardedCreate(source) => {
				if path != source.path {
					return Err(StorageError::Conflict);
				}
				source.guard.require_source_path(path)?;
				crate::windows::read_guarded_snapshot(path, max_bytes, source.guard)
			}
			#[cfg(windows)]
			Access::GuardedRead(source) => source
				.guard
				.read_adjacent_snapshot(source.path, path, max_bytes),
			#[cfg(windows)]
			Access::GuardedDefaultCreate(scope) => scope.read_source_or_child(path, max_bytes),
			#[cfg(windows)]
			Access::GuardedDefaultRead(scope) => scope.read_child(path, max_bytes),
			Access::Native {
				destination,
				selected,
			} => {
				match [selected, destination]
					.into_iter()
					.flatten()
					.find(|directory| path.parent() == Some(directory.path()))
				{
					Some(directory) => directory.read(path, max_bytes),
					None => read_snapshot(path, max_bytes),
				}
			}
		}
	}

	fn write_file(
		&self,
		path: &Path,
		bytes: &[u8],
		intent: CommitIntent<'_>,
		max_bytes: usize,
	) -> CommitOutcome {
		match self.access {
			#[cfg(windows)]
			Access::GuardedRead(_) | Access::GuardedDefaultRead(_) => {
				CommitOutcome::RejectedUnchanged(StorageError::Conflict)
			}
			#[cfg(windows)]
			Access::GuardedCreate(source) => {
				if path.parent() != source.path.parent()
					|| !matches!(intent, CommitIntent::CreateNew)
				{
					return CommitOutcome::RejectedUnchanged(StorageError::Conflict);
				}
				crate::windows::commit_guarded_adjacent(path, bytes, max_bytes, source.guard)
			}
			#[cfg(windows)]
			Access::GuardedDefaultCreate(scope) => scope.create_child(path, bytes, intent, max_bytes),
			Access::Native { destination, .. } => {
				match destination.filter(|directory| path.parent() == Some(directory.path())) {
					Some(directory) => directory.commit(path, bytes, intent, max_bytes),
					None => commit(path, bytes, intent, max_bytes),
				}
			}
		}
	}
}

impl BackupStorage for NativeStorage<'_> {
	type Fingerprint = Fingerprint;
	type Receipt = CommitReceipt;
	type Error = StorageError;
	type Issue = CommitIssue;

	fn read(
		&mut self,
		path: &Path,
		max_bytes: usize,
	) -> Result<Snapshot<Self::Fingerprint>, ReadFailure<Self::Error>> {
		match self.read_file(path, max_bytes.min(self.read_limit)) {
			Ok(snapshot) => Ok(Snapshot {
				fingerprint: snapshot.fingerprint().clone(),
				bytes: snapshot.into_bytes(),
			}),
			Err(error) if error.kind() == io::ErrorKind::NotFound => Err(ReadFailure::Missing),
			Err(error) => Err(ReadFailure::Failed(error)),
		}
	}

	fn commit(
		&mut self,
		path: &Path,
		bytes: &[u8],
		intent: StorageIntent<'_, Self::Fingerprint>,
		max_bytes: usize,
	) -> CommitState<Self::Receipt, Self::Error, Self::Issue> {
		let intent = match intent {
			StorageIntent::CreateNew => CommitIntent::CreateNew,
			StorageIntent::ReplaceExpected(expected) => CommitIntent::ReplaceExpected(expected),
		};
		match self.write_file(path, bytes, intent, max_bytes) {
			CommitOutcome::CommittedVerified(receipt) => CommitState::Verified(receipt),
			CommitOutcome::RejectedUnchanged(error)
				if matches!(intent, CommitIntent::CreateNew)
					&& error.kind() == io::ErrorKind::AlreadyExists =>
			{
				CommitState::AlreadyExists
			}
			CommitOutcome::RejectedUnchanged(error) => CommitState::Rejected(error),
			CommitOutcome::CommitUncertain(issue) => CommitState::Uncertain(issue),
		}
	}

	fn record_backup(
		&mut self,
		record: &BackupRecord,
	) -> Result<(), RecordFailure<Self::Error, Self::Issue>> {
		#[cfg(windows)]
		match self.access {
			Access::GuardedRead(_) | Access::GuardedDefaultRead(_) => {
				return Err(RecordFailure::Rejected(StorageError::Conflict));
			}
			Access::GuardedDefaultCreate(scope) => {
				scope
					.require_record(record)
					.map_err(RecordFailure::Rejected)?;
			}
			Access::Native { .. } | Access::GuardedCreate(_) => {}
		}
		let metadata = Metadata::from_record(record).map_err(RecordFailure::Rejected)?;
		let bytes = serde_json::to_vec(&metadata).map_err(|error| {
			RecordFailure::Rejected(StorageError::Io {
				operation: "serialize backup record",
				source: error.into(),
			})
		})?;
		let path = sidecar_path(record.id().path());
		match self.write_file(&path, &bytes, CommitIntent::CreateNew, MAX_METADATA_BYTES) {
			CommitOutcome::CommittedVerified(_) => Ok(()),
			CommitOutcome::RejectedUnchanged(error) => Err(RecordFailure::Rejected(error)),
			CommitOutcome::CommitUncertain(issue) => Err(RecordFailure::Uncertain(issue)),
		}
	}
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests;

#[cfg(all(test, windows))]
mod guarded_tests;

#[cfg(all(test, windows))]
mod guarded_default_tests;
