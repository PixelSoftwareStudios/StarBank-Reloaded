//! Read-only post-reap observations and pinned fixture recovery copies.
use super::{DirectoryScope, Identity, MAX_BYTES, TxTarget, at, snapshot_file};
use crate::{CommitIntent, CommitOutcome, FileSnapshot, StorageError, commit};
use cap_primitives::fs::{OpenOptions, OpenOptionsExt as _};
use std::{
	ffi::OsStr,
	fs::File,
	io,
	path::Path,
	thread,
	time::{Duration, Instant},
};
use windows_sys::Win32::{
	Foundation::{ERROR_SHARING_VIOLATION, ERROR_TRANSACTIONAL_CONFLICT},
	Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE},
};

const OBSERVATION_TIMEOUT: Duration = Duration::from_secs(10);
const OBSERVATION_POLL: Duration = Duration::from_millis(10);

pub(super) struct Artifact {
	name: &'static str,
	held: File,
	snapshot: FileSnapshot,
}
impl Artifact {
	pub(super) fn create(
		root: &Path,
		scope: &DirectoryScope,
		name: &'static str,
		bytes: &[u8],
	) -> io::Result<Self> {
		let receipt = match commit(&root.join(name), bytes, CommitIntent::CreateNew, MAX_BYTES) {
			CommitOutcome::CommittedVerified(receipt) => receipt,
			other => {
				return Err(io::Error::other(format!(
					"fixture artifact create failed: {other:?}"
				)));
			}
		};
		let held = at(
			"artifact relative open for pin",
			scope.open_file(OsStr::new(name)),
		)?;
		let snapshot = at(
			"artifact pinned snapshot read",
			snapshot_file(&held, scope, OsStr::new(name), MAX_BYTES),
		)?;
		assert_eq!(snapshot.bytes(), bytes);
		assert_eq!(snapshot.fingerprint(), receipt.fingerprint());
		Ok(Self {
			name,
			held,
			snapshot,
		})
	}
	pub(super) fn verify(&self, scope: &DirectoryScope) -> io::Result<()> {
		let named = scope
			.open_file(OsStr::new(self.name))
			.map_err(io::Error::other)?;
		assert_eq!(
			Identity::read(&named).map_err(io::Error::other)?,
			Identity::read(&self.held).map_err(io::Error::other)?
		);
		let current = snapshot_file(&named, scope, OsStr::new(self.name), MAX_BYTES)
			.map_err(io::Error::other)?;
		assert_eq!(current.bytes(), self.snapshot.bytes());
		assert_eq!(current.fingerprint(), self.snapshot.fingerprint());
		Ok(())
	}
}

pub(super) fn observe_after_reap(target: &TxTarget) -> Result<(File, FileSnapshot), StorageError> {
	let deadline = Instant::now() + OBSERVATION_TIMEOUT;
	let mut conflicts = 0_usize;
	loop {
		match target.scope.open_file(&target.leaf) {
			Ok(file) => {
				// Any readable wrong bytes/unstable snapshot fail; only lock failures retry.
				let snapshot = target.snapshot(&file)?;
				eprintln!("TxF cleanup read became available after {conflicts} lock observations");
				return Ok((file, snapshot));
			}
			Err(error) if sharing_conflict(&error) => {
				if Instant::now() >= deadline {
					return Err(error);
				}
				conflicts += 1;
				thread::sleep(OBSERVATION_POLL);
			}
			Err(error) => return Err(error),
		}
	}
}

fn sharing_conflict(error: &StorageError) -> bool {
	matches!(error, StorageError::Io { source, .. }
		if source.raw_os_error().is_some_and(|code| code == ERROR_SHARING_VIOLATION.cast_signed()
			|| code == ERROR_TRANSACTIONAL_CONFLICT.cast_signed()))
}

pub(super) fn assert_transaction_locked(target: &TxTarget) -> Result<(), StorageError> {
	match target.scope.open_file(&target.leaf) {
		Err(error) if sharing_conflict(&error) => Ok(()),
		Err(error) => Err(error),
		Ok(_) => Err(StorageError::Conflict),
	}
}

pub(super) fn assert_data_write_released(target: &TxTarget) -> Result<(), StorageError> {
	let mut options = OpenOptions::new();
	options
		.write(true)
		.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
		.custom_flags(super::super::NO_REPARSE_OR_RECALL);
	let file = cap_primitives::fs::open(&target.scope.parent, Path::new(&target.leaf), &options)
		.map_err(|error| StorageError::io("observe released child data-write exclusion", error))?;
	assert_eq!(Identity::read(&file)?, Identity::read(&target.bridge)?);
	drop(file);
	Ok(())
}
