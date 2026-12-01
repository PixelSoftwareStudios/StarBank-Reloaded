//! Windows backup catalog operations tied to separate held source and default directory grants.

use starbank_backup::BackupRequest;

use crate::{
	BackupId, BackupPlacement, BackupRecord, BankSource, FileSnapshot,
	WindowsDefaultBackupDirectory, WindowsSourceReadGuard, backup_storage::NativeStorage,
};

use super::{
	BackupVerification, NativeBackupCatalog, NativeBackupError, now,
	snapshot::read_verified_snapshot,
};

impl NativeBackupCatalog {
	/// Publishes a verified snapshot and sidecar under the held Windows default directory.
	///
	/// The caller admits the source guard against the expected bank and authorized root.
	/// The source and directory grants stay live through both exclusive publications.
	///
	/// # Errors
	/// Rejects a mismatched source, the source's own directory, invalid grants, unsafe
	/// reads and size limits. Failed publications retain available recovery evidence.
	pub fn create_guarded_default(
		&mut self,
		source: &BankSource,
		guard: &WindowsSourceReadGuard,
		directory: &WindowsDefaultBackupDirectory,
	) -> Result<BackupId, NativeBackupError> {
		let mut storage = NativeStorage::guarded_default(source.path(), guard, directory)?;
		let request = BackupRequest {
			timestamp: now()?,
			placement: BackupPlacement::Managed(directory.path()),
		};
		Ok(self.catalog.create(&mut storage, source, request)?)
	}

	/// Loads records for the admitted Windows source from the held default directory.
	///
	/// The caller admits the source guard against the expected bank and authorized root.
	/// The return value counts rejected sidecars, as with [`Self::load`].
	///
	/// # Errors
	/// Rejects invalid grants, unsafe directory enumeration or excess directory entries.
	/// An error may leave earlier observations in the catalog. Discard the failed
	/// scan before presenting this directory's history as current.
	pub fn load_guarded_default(
		&mut self,
		source: &BankSource,
		guard: &WindowsSourceReadGuard,
		directory: &WindowsDefaultBackupDirectory,
		verification: BackupVerification,
	) -> Result<usize, NativeBackupError> {
		let mut storage = NativeStorage::read_guarded_default(source.path(), guard, directory)?;
		let entries = directory.entries()?.map(|entry| {
			entry
				.map(|leaf| directory.path().join(leaf))
				.map_err(NativeBackupError::from)
		});
		let rejected = self.load_entries(
			source,
			BackupPlacement::Managed(directory.path()),
			verification,
			&mut storage,
			entries,
		)?;
		directory.validate()?;
		Ok(rejected)
	}

	/// Reads the exact bytes of a reviewed record from the held Windows default directory.
	///
	/// The caller admits the source guard against the expected bank and authorized root.
	/// The current sidecar must match the reviewed record and the private snapshot must
	/// match its recorded length and digest.
	///
	/// # Errors
	/// Rejects invalid grants, out-of-scope records, changed sidecars and unreadable,
	/// oversized, or mismatched snapshots.
	pub fn read_verified_guarded_default(
		&self,
		record: &BackupRecord,
		guard: &WindowsSourceReadGuard,
		directory: &WindowsDefaultBackupDirectory,
	) -> Result<FileSnapshot, NativeBackupError> {
		let source = record.source();
		let storage = NativeStorage::read_guarded_default(source.path(), guard, directory)?;
		let (_, snapshot) = read_verified_snapshot(
			source,
			record.id().path(),
			BackupPlacement::Managed(directory.path()),
			Some(record),
			&storage,
			self.max_bytes,
		)?;
		directory.validate()?;
		Ok(snapshot)
	}
}
