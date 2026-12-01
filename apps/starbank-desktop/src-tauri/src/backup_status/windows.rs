//! Recorded status stays inside freshly admitted Windows source and default grants.

use starbank_fs::{
	BackupVerification, WindowsDefaultBackupDirectory, WindowsSourceReadGuard, backup_source,
};

use super::{
	ActiveBackupStatus, Status, selected, summarize, windows_default::DefaultBackupStatus,
};
use crate::{
	backup::fresh_catalog,
	commands::{CommandError, DesktopEngine},
	inventory::InventoryService,
	save::{ActiveTarget, write_rejected},
};

pub(super) fn for_selection(
	engine: &DesktopEngine,
	inventory: &InventoryService,
	target: &ActiveTarget,
	default: DefaultBackupStatus<'_>,
) -> Result<ActiveBackupStatus, CommandError> {
	let pinned = selected(engine, target)?;
	let guard = WindowsSourceReadGuard::open_expected(&pinned.path, &pinned.fingerprint)
		.map_err(write_rejected)?;
	inventory
		.validate_held_bank_source(&pinned.path, &guard)
		.map_err(|_| CommandError::Unavailable)?;
	let mut default_observation = None;
	let mut status = match backup_source(&pinned.path) {
		Ok(source) => {
			let mut catalog = fresh_catalog()?;
			let rejected = catalog
				.load_guarded_adjacent(&source, &guard, BackupVerification::Recorded)
				.unwrap_or_default();
			if let DefaultBackupStatus::Resolved(path) = default
				&& let Ok(Some(directory)) = WindowsDefaultBackupDirectory::open_existing(path)
			{
				let mut managed = fresh_catalog()?;
				if let Ok(rejected) = managed.load_guarded_default(
					&source,
					&guard,
					&directory,
					BackupVerification::Recorded,
				) {
					default_observation =
						Some((directory, summarize(&managed, &source, rejected, true)));
				}
			}
			// Custom managed folders are outside this Windows scope even when default
			// observation succeeded. Incomplete absence is never NeverBackedUp.
			summarize(&catalog, &source, rejected, true)
		}
		Err(_) => ActiveBackupStatus {
			state: Status::Unknown,
			record_count: 0,
			rejected_metadata: 0,
			latest_timestamp_utc: None,
			incomplete: true,
		},
	};
	// Keep the source and retained ancestor handles alive through this final check.
	if selected(engine, target)? != pinned {
		return Err(CommandError::Unavailable);
	}
	if let Some((directory, extra)) = default_observation
		&& directory.validate().is_ok()
	{
		status.record_count = status
			.record_count
			.checked_add(extra.record_count)
			.ok_or(CommandError::Unavailable)?;
		status.rejected_metadata = status
			.rejected_metadata
			.checked_add(extra.rejected_metadata)
			.ok_or(CommandError::Unavailable)?;
		// BackupTimestamp emits the canonical fixed-width UTC form, so lexical order
		// matches the native timestamp order used by each catalog's history.
		status.latest_timestamp_utc = status.latest_timestamp_utc.max(extra.latest_timestamp_utc);
		if status.record_count != 0 {
			status.state = Status::Recorded;
		}
	}
	Ok(status)
}

#[cfg(test)]
mod tests;
