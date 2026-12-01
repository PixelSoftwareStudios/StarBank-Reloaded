//! Windows backup history reads are bound to a newly admitted held source.

use std::path::Path;

use sc2bank::{Limits, parse};
use starbank_fs::{
	BackupHealth, BackupVerification, BankSource, NativeBackupCatalog,
	WindowsDefaultBackupDirectory, WindowsSourceReadGuard, backup_source,
};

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

pub(super) enum DefaultHistory<'a> {
	Excluded,
	Unavailable,
	AppData(&'a Path),
}

struct LocationHistory {
	entries: Vec<(SelectedBackup, BackupHealth)>,
	rejected_metadata: usize,
}

pub(super) fn hold_source(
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
	default: DefaultHistory<'_>,
) -> Result<BackupChoices, CommandError> {
	let guard = hold_source(session, target, inventory)?;
	let (selected, revision) = session.selected_for(target)?;
	let source = backup_source(&selected.path).map_err(write_rejected)?;
	let adjacent = load_adjacent(&source, &guard);
	let (scope, adjacent, managed) = match default {
		DefaultHistory::Excluded => (BackupHistoryScope::AdjacentOnly, Ok(adjacent?), Ok(None)),
		DefaultHistory::Unavailable => (
			BackupHistoryScope::AdjacentAndDefaultManaged,
			adjacent,
			Err(CommandError::Unavailable),
		),
		DefaultHistory::AppData(path) => (
			BackupHistoryScope::AdjacentAndDefaultManaged,
			adjacent,
			load_default(&source, &guard, path),
		),
	};
	let mut loaded = LoadedBackups {
		scope,
		entries: Vec::new(),
		rejected_metadata: 0,
		unavailable_locations: 0,
	};
	for result in [adjacent.map(Some), managed] {
		match result {
			Ok(Some(history)) => {
				loaded.entries.extend(history.entries);
				loaded.rejected_metadata += history.rejected_metadata;
			}
			Ok(None) => {}
			Err(_) => loaded.unavailable_locations += 1,
		}
	}
	loaded.entries.sort_unstable_by(|(left, _), (right, _)| {
		let left = &left.record;
		let right = &right.record;
		(right.timestamp(), right.sequence(), right.id()).cmp(&(
			left.timestamp(),
			left.sequence(),
			left.id(),
		))
	});
	adopt_history(session, target, revision, loaded)
}

fn load_adjacent(
	source: &BankSource,
	guard: &WindowsSourceReadGuard,
) -> Result<LocationHistory, CommandError> {
	let mut catalog = fresh_catalog()?;
	let rejected_metadata = catalog
		.load_guarded_adjacent(source, guard, BackupVerification::Verify)
		.map_err(write_rejected)?;
	Ok(LocationHistory {
		entries: selected_records(&catalog, source, || Location::Adjacent),
		rejected_metadata,
	})
}

fn load_default(
	source: &BankSource,
	guard: &WindowsSourceReadGuard,
	host_app_data: &Path,
) -> Result<Option<LocationHistory>, CommandError> {
	let Some(directory) =
		WindowsDefaultBackupDirectory::open_existing(host_app_data).map_err(write_rejected)?
	else {
		return Ok(None);
	};
	let mut catalog = fresh_catalog()?;
	let rejected_metadata = catalog
		.load_guarded_default(source, guard, &directory, BackupVerification::Verify)
		.map_err(write_rejected)?;
	let directory_id = directory.identity();
	Ok(Some(LocationHistory {
		entries: selected_records(&catalog, source, || Location::WindowsDefaultManaged {
			directory_id,
		}),
		rejected_metadata,
	}))
}

fn selected_records(
	catalog: &NativeBackupCatalog,
	source: &BankSource,
	location: impl Fn() -> Location,
) -> Vec<(SelectedBackup, BackupHealth)> {
	catalog
		.history(source)
		.into_iter()
		.map(|(record, health)| {
			(
				SelectedBackup {
					record: record.clone(),
					location: location(),
				},
				health,
			)
		})
		.collect()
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
