//! Explicit recovery authority used only by the owned Windows transaction probes.
#![forbid(unsafe_code)]

use std::{
	ffi::{OsStr, OsString},
	path::{Path, PathBuf},
};

use windows_sys::Win32::Storage::FileSystem::READ_CONTROL;

use crate::{
	CommitOutcome, FileSnapshot, StorageError,
	windows::{
		DIRECTORY_ACCESS, DirectoryScope, Identity, check_directory, create,
		default_backup_directory::{attach_child, open_relative_handle, read_private_snapshot},
		read_directory,
		stage_security::PrivateStageSecurity,
		terminal_name,
	},
};

pub(super) mod evidence;
mod tests;

const RECOVERY_DIRECTORY: &str = "Recovery";

pub(super) struct RecoveryScope {
	path: PathBuf,
	directory: DirectoryScope,
	source_parent: Identity,
}

impl RecoveryScope {
	/// Opens only the existing private Recovery child of the explicitly owned scratch parent.
	pub(super) fn open_existing(
		scratch_parent: &Path,
		source_parent: &DirectoryScope,
	) -> Result<Self, StorageError> {
		let security = PrivateStageSecurity::current()?;
		let directory = open_scope(scratch_parent, &security)?;
		let grant = Self {
			path: scratch_parent.join(RECOVERY_DIRECTORY),
			directory,
			source_parent: source_parent.identity,
		};
		grant.require_source_parent(source_parent)?;
		Ok(grant)
	}

	/// Confirms this grant was opened for the actual held parent of the source.
	pub(super) fn require_source_parent(
		&self,
		source: &DirectoryScope,
	) -> Result<(), StorageError> {
		if source.identity != self.source_parent
			|| Identity::read(&source.parent)? != self.source_parent
			|| self.directory.identity == self.source_parent
		{
			return Err(StorageError::Conflict);
		}
		Ok(())
	}

	pub(super) fn validate(&self) -> Result<(), StorageError> {
		let parent = self.path.parent().ok_or(StorageError::Conflict)?;
		let security = PrivateStageSecurity::current()?;
		let fresh = open_scope(parent, &security)?;
		if fresh.identity != self.directory.identity
			|| Identity::read(&self.directory.parent)? != self.directory.identity
		{
			return Err(StorageError::Conflict);
		}
		check_directory(&self.directory.parent)?;
		create::require_case_insensitive(&self.directory.parent)?;
		security.verify(&self.directory.parent)
	}

	pub(super) fn create_new(&self, leaf: &OsStr, bytes: &[u8], max_bytes: usize) -> CommitOutcome {
		let admitted = create::validate_reopenable_leaf(leaf).and_then(|()| self.validate());
		if let Err(error) = admitted {
			return CommitOutcome::RejectedUnchanged(error);
		}
		create::commit_bound_candidate(
			&self.path.join(leaf),
			bytes,
			max_bytes,
			self.directory.identity,
		)
	}

	pub(super) fn read_snapshot(
		&self,
		leaf: &OsStr,
		max_bytes: usize,
	) -> Result<FileSnapshot, StorageError> {
		read_private_snapshot(&self.directory, leaf, max_bytes, || self.validate())
	}

	/// Lists raw leaf candidates in bounded native pages. The caller must cap the number
	/// consumed and validate the grant after the scan. Inclusion does not admit a file.
	pub(super) fn entries(
		&self,
	) -> Result<impl Iterator<Item = Result<OsString, StorageError>> + '_, StorageError> {
		self.validate()?;
		let entries = read_directory::entries(&self.directory, &self.path)?;
		Ok(entries.map(|entry| {
			entry?
				.file_name()
				.map(OsStr::to_os_string)
				.ok_or(StorageError::UnsafePath(
					"the Windows recovery directory entry has no leaf name",
				))
		}))
	}
}

fn open_scope(
	scratch_parent: &Path,
	security: &PrivateStageSecurity,
) -> Result<DirectoryScope, StorageError> {
	terminal_name(scratch_parent)?;
	let parent = DirectoryScope::open_parent(scratch_parent)?;
	create::require_ntfs(&parent.parent)?;
	create::require_case_insensitive(&parent.parent)?;
	let child = open_relative_handle(
		&parent.parent,
		OsStr::new(RECOVERY_DIRECTORY),
		DIRECTORY_ACCESS | READ_CONTROL,
	)?;
	check_directory(&child)?;
	create::require_ntfs(&child)?;
	create::require_case_insensitive(&child)?;
	security.verify(&child)?;
	attach_child(parent, child)
}
