//! Adjacent recorded status stays inside a freshly admitted Windows source scope.

use starbank_fs::{BackupVerification, WindowsSourceReadGuard, backup_source};

use super::{ActiveBackupStatus, Status, selected, summarize};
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
) -> Result<ActiveBackupStatus, CommandError> {
	let pinned = selected(engine, target)?;
	let guard = WindowsSourceReadGuard::open_expected(&pinned.path, &pinned.fingerprint)
		.map_err(write_rejected)?;
	inventory
		.validate_held_bank_source(&pinned.path, &guard)
		.map_err(|_| CommandError::Unavailable)?;
	let status = match backup_source(&pinned.path) {
		Ok(source) => {
			let mut catalog = fresh_catalog()?;
			let rejected = catalog
				.load_guarded_adjacent(&source, &guard, BackupVerification::Recorded)
				.unwrap_or_default();
			// Managed history was deliberately not searched. This is partial coverage,
			// not an observed missing folder or a complete negative backup finding.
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
	Ok(status)
}

#[cfg(test)]
mod tests;
