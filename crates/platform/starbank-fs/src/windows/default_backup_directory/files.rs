//! Create-only publication and verified inspection of direct grant children.

use std::{
	ffi::{OsStr, OsString},
	fs::File,
	io::{self, Read as _},
};

use sha2::{Digest as _, Sha256};

use super::WindowsDefaultBackupDirectory;
use crate::{
	CommitOutcome, FileSnapshot, StorageError,
	windows::{
		DirectoryScope, Observation, create, file_snapshot, read_directory, read_file_bytes,
		stage_security::PrivateStageSecurity,
	},
};

const REBIND_BUFFER_BYTES: usize = 8 * 1024;

impl WindowsDefaultBackupDirectory {
	/// Reads and independently verifies a private direct child of this directory.
	///
	/// The file must be an ordinary one-link disk file with the effective user's
	/// owner, primary group and protected owner-only DACL. Verification covers the
	/// bounded unnamed data stream and native change stamp. Catalog record and
	/// source association checks belong to the caller.
	///
	/// # Errors
	///
	/// Rejects unsafe leaves, absent files, size or access limits, differing
	/// security metadata, and changed directory or file observations.
	pub fn read_snapshot(
		&self,
		leaf: &OsStr,
		max_bytes: usize,
	) -> Result<FileSnapshot, StorageError> {
		read_private_snapshot(&self.scope, leaf, max_bytes, || self.validate())
	}

	/// Publishes a new private direct child under the held directory identity.
	///
	/// Uses the qualified NTFS exclusive publication transaction, including its
	/// verified, unchanged rejection and uncertain outcomes.
	pub fn create_new(&self, leaf: &OsStr, bytes: &[u8], max_bytes: usize) -> CommitOutcome {
		let admitted = create::validate_reopenable_leaf(leaf).and_then(|()| self.validate());
		if let Err(error) = admitted {
			return CommitOutcome::RejectedUnchanged(error);
		}
		create::commit_bound_candidate(&self.path.join(leaf), bytes, max_bytes, self.scope.identity)
	}

	/// Enumerates native direct child names through bounded pages of the held directory.
	///
	/// Names are directory observations. Callers must cap the total entries consumed
	/// and use scoped reads to admit a file. The iterator borrows the grant.
	/// Revalidate the grant after consuming a listing before publishing its results.
	///
	/// # Errors
	///
	/// Rejects a changed binding or unavailable listing handle. The iterator reports
	/// native enumeration and malformed directory record errors.
	pub fn entries(
		&self,
	) -> Result<impl Iterator<Item = Result<OsString, StorageError>> + '_, StorageError> {
		self.validate()?;
		let entries = read_directory::entries(&self.scope, &self.path)?;
		Ok(entries.map(|entry| {
			entry?
				.file_name()
				.map(OsStr::to_os_string)
				.ok_or(StorageError::UnsafePath(
					"the Windows directory entry has no leaf name",
				))
		}))
	}
}

/// Reads a private file and revalidates its grant while both strict handles are held.
pub(in crate::windows) fn read_private_snapshot(
	scope: &DirectoryScope,
	leaf: &OsStr,
	max_bytes: usize,
	validate: impl Fn() -> Result<(), StorageError>,
) -> Result<FileSnapshot, StorageError> {
	create::validate_reopenable_leaf(leaf)?;
	validate()?;
	let security = PrivateStageSecurity::current()?;
	let file = scope.open_file(leaf)?;
	let before = Observation::read(&file)?;
	if before.identity.volume != scope.identity.volume {
		return Err(StorageError::Conflict);
	}
	security.verify(&file)?;
	let bytes = read_file_bytes(&file, &before, max_bytes)?;
	security.verify(&file)?;
	let snapshot = file_snapshot(bytes, before.clone(), scope.identity, leaf);

	let rebound = scope.open_file(leaf).map_err(|_| StorageError::Conflict)?;
	if Observation::read(&rebound)? != before {
		return Err(StorageError::Conflict);
	}
	security.verify(&rebound)?;
	let digest = rebound_digest(&rebound, snapshot.bytes().len())?;
	if &digest != snapshot.fingerprint().sha256() {
		return Err(StorageError::Conflict);
	}
	validate()?;
	security.verify(&rebound)?;
	security.verify(&file)?;
	if Observation::read(&rebound)? != before || Observation::read(&file)? != before {
		return Err(StorageError::Conflict);
	}
	Ok(snapshot)
}

fn rebound_digest(mut file: &File, expected_len: usize) -> Result<[u8; 32], StorageError> {
	let mut digest = Sha256::new();
	let mut buffer = [0; REBIND_BUFFER_BYTES];
	let mut remaining = expected_len;
	while remaining != 0 {
		let length = remaining.min(buffer.len());
		let chunk = &mut buffer[..length];
		file.read_exact(chunk).map_err(|error| {
			if error.kind() == io::ErrorKind::UnexpectedEof {
				StorageError::Conflict
			} else {
				StorageError::io("read rebound Windows backup file", error)
			}
		})?;
		digest.update(chunk);
		remaining -= length;
	}
	if file
		.read(&mut buffer[..1])
		.map_err(|error| StorageError::io("check end of rebound Windows backup file", error))?
		!= 0
	{
		return Err(StorageError::Conflict);
	}
	Ok(digest.finalize().into())
}
