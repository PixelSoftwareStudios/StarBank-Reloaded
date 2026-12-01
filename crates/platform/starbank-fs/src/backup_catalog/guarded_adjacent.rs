//! Adjacent history reads remain bound to a retained Windows source and parent.

use crate::{
	BackupPlacement, BackupRecord, BankSource, FileSnapshot, WindowsSourceReadGuard,
	backup_storage::NativeStorage,
};

use super::{
	BackupVerification, NativeBackupCatalog, NativeBackupError, snapshot::read_verified_snapshot,
};

impl NativeBackupCatalog {
	/// Loads only adjacent history under the guard's retained source parent.
	///
	/// The caller must first admit this guard against its expected source fingerprint
	/// and authorized root. No managed directory or ambient directory read is used.
	/// The return value counts rejected sidecars, as with [`Self::load`]. Snapshot
	/// verification records missing/suspect health without inventing valid contents.
	///
	/// # Errors
	///
	/// Rejects a different source, unsafe held directory enumeration, entry limits,
	/// or directory I/O failure. The guard must remain alive throughout the call.
	pub fn load_guarded_adjacent(
		&mut self,
		source: &BankSource,
		guard: &WindowsSourceReadGuard,
		verification: BackupVerification,
	) -> Result<usize, NativeBackupError> {
		guard.require_source_path(source.path())?;
		let entries = guard
			.adjacent_entries(source.path())?
			.map(|entry| entry.map_err(NativeBackupError::from));
		let mut storage = NativeStorage::read_guarded_adjacent(source.path(), guard);
		self.load_entries(
			source,
			BackupPlacement::Adjacent,
			verification,
			&mut storage,
			entries,
		)
	}

	/// Reads a reviewed adjacent backup without reopening its source or parent path.
	///
	/// The sidecar must still describe exactly `record`; the selected snapshot must
	/// still match its recorded length and digest. The guard must have been admitted
	/// for the current source and authorized root and remain alive through this call.
	/// Displayed paths do not grant access, and this operation cannot publish files.
	///
	/// # Errors
	///
	/// Rejects a different source, non-adjacent selection, unsafe sibling, changed
	/// sidecar, oversized snapshot, unreadable contents or digest mismatch.
	pub fn read_verified_guarded_adjacent(
		&self,
		record: &BackupRecord,
		guard: &WindowsSourceReadGuard,
	) -> Result<FileSnapshot, NativeBackupError> {
		let source = record.source();
		guard.require_source_path(source.path())?;
		let storage = NativeStorage::read_guarded_adjacent(source.path(), guard);
		let (_, snapshot) = read_verified_snapshot(
			source,
			record.id().path(),
			BackupPlacement::Adjacent,
			Some(record),
			&storage,
			self.max_bytes,
		)?;
		Ok(snapshot)
	}
}
