//! Windows adjacent history is read under a newly admitted held source each phase.

use std::path::Path;

use sc2bank::{Limits, parse};
use starbank_fs::{BackupVerification, WindowsSourceReadGuard, backup_source};

use super::{
	BackupChoices, BackupHistoryScope, LoadedBackups, Location, SelectedBackup, adopt_history,
	fresh_catalog,
};
use crate::{
	commands::CommandError,
	export::commit_new_copy,
	inventory::InventoryService,
	recovery::RecoveryOperation,
	save::{ActiveTarget, DesktopSession, trusted_fingerprint, write_rejected},
	selection::bank_name,
};

fn hold_source(
	session: &DesktopSession,
	target: &ActiveTarget,
	inventory: &InventoryService,
) -> Result<WindowsSourceReadGuard, CommandError> {
	let (selected, _) = session.selected_for(target)?;
	let expected = trusted_fingerprint(selected)?;
	let guard =
		WindowsSourceReadGuard::open_expected(&selected.path, expected).map_err(write_rejected)?;
	inventory
		.validate_held_bank_source(&selected.path, &guard)
		.map_err(|_| CommandError::Unavailable)?;
	Ok(guard)
}

pub(super) fn list(
	session: &mut DesktopSession,
	target: &ActiveTarget,
	inventory: &InventoryService,
) -> Result<BackupChoices, CommandError> {
	let guard = hold_source(session, target, inventory)?;
	let (selected, revision) = session.selected_for(target)?;
	let source = backup_source(&selected.path).map_err(write_rejected)?;
	let mut catalog = fresh_catalog()?;
	let rejected_metadata = catalog
		.load_guarded_adjacent(&source, &guard, BackupVerification::Verify)
		.map_err(write_rejected)?;
	let entries = catalog
		.history(&source)
		.into_iter()
		.map(|(record, health)| {
			(
				SelectedBackup {
					record: record.clone(),
					location: Location::Adjacent,
				},
				health,
			)
		})
		.collect();
	adopt_history(
		session,
		target,
		revision,
		LoadedBackups {
			scope: BackupHistoryScope::AdjacentOnly,
			entries,
			rejected_metadata,
			unavailable_locations: 0,
		},
	)
}

/// Preflight owns its guard locally; no source handle crosses the native picker.
pub(super) fn validate_export(
	session: &DesktopSession,
	target: &ActiveTarget,
	backup: &SelectedBackup,
	inventory: &InventoryService,
) -> Result<(), CommandError> {
	let guard = hold_source(session, target, inventory)?;
	read_selected(backup, &guard).map(drop)
}

pub(super) fn publish(
	session: &DesktopSession,
	target: &ActiveTarget,
	backup: &SelectedBackup,
	destination: &Path,
	inventory: &InventoryService,
) -> Result<String, CommandError> {
	let name = bank_name(destination).map_err(CommandError::File)?;
	let guard = hold_source(session, target, inventory)?;
	let snapshot = read_selected(backup, &guard)?;
	commit_new_copy(destination, snapshot.bytes(), RecoveryOperation::BackupCopy)?;
	Ok(name)
}

fn read_selected(
	backup: &SelectedBackup,
	guard: &WindowsSourceReadGuard,
) -> Result<starbank_fs::FileSnapshot, CommandError> {
	if !matches!(backup.location, Location::Adjacent) {
		return Err(CommandError::InvalidControl);
	}
	let snapshot = fresh_catalog()?
		.read_verified_guarded_adjacent(&backup.record, guard)
		.map_err(|error| CommandError::WriteRejected(error.to_string()))?;
	parse(snapshot.bytes(), Limits::default())
		.map_err(|error| CommandError::WriteRejected(error.to_string()))?;
	Ok(snapshot)
}

#[cfg(test)]
mod tests;
