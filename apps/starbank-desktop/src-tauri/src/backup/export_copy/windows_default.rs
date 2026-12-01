//! Reviewed Windows default-directory copy export, without retaining grants across a picker.

use std::path::Path;

use sc2bank::{Limits, parse};
use starbank_fs::{FileSnapshot, WindowsDefaultBackupDirectory};

use crate::{
	backup::{Location, SelectedBackup, fresh_catalog, windows_history::hold_source},
	commands::CommandError,
	export::commit_new_copy,
	inventory::InventoryService,
	recovery::RecoveryOperation,
	save::{ActiveTarget, DesktopSession, write_rejected},
	selection::bank_name,
};

/// The trusted host path comes only from native app-data resolution or an owned test fixture.
pub(super) fn validate_export(
	session: &DesktopSession,
	target: &ActiveTarget,
	backup: &SelectedBackup,
	inventory: &InventoryService,
	host_app_data: &Path,
) -> Result<(), CommandError> {
	let source = hold_source(session, target, inventory)?;
	let directory = open_reviewed_directory(backup, host_app_data)?;
	read_selected(session, target, backup, &source, &directory).map(drop)
}

pub(super) fn publish(
	session: &DesktopSession,
	target: &ActiveTarget,
	backup: &SelectedBackup,
	destination: &Path,
	inventory: &InventoryService,
	host_app_data: &Path,
) -> Result<String, CommandError> {
	let name = bank_name(destination).map_err(CommandError::File)?;
	let source = hold_source(session, target, inventory)?;
	let directory = open_reviewed_directory(backup, host_app_data)?;
	let snapshot = read_selected(session, target, backup, &source, &directory)?;
	commit_new_copy(destination, snapshot.bytes(), RecoveryOperation::BackupCopy)?;
	Ok(name)
}

fn open_reviewed_directory(
	backup: &SelectedBackup,
	host_app_data: &Path,
) -> Result<WindowsDefaultBackupDirectory, CommandError> {
	let Location::WindowsDefaultManaged { directory_id } = &backup.location else {
		return Err(CommandError::InvalidControl);
	};
	let directory = WindowsDefaultBackupDirectory::open_existing(host_app_data)
		.map_err(write_rejected)?
		.ok_or(CommandError::InvalidControl)?;
	if directory.identity() != *directory_id {
		return Err(CommandError::InvalidControl);
	}
	Ok(directory)
}

fn read_selected(
	session: &DesktopSession,
	target: &ActiveTarget,
	backup: &SelectedBackup,
	source: &starbank_fs::WindowsSourceReadGuard,
	directory: &WindowsDefaultBackupDirectory,
) -> Result<FileSnapshot, CommandError> {
	let (selected, _) = session.selected_for(target)?;
	if selected.path.as_os_str() != backup.record.source().path().as_os_str() {
		return Err(CommandError::InvalidControl);
	}
	let snapshot = fresh_catalog()?
		.read_verified_guarded_default(&backup.record, source, directory)
		.map_err(write_rejected)?;
	parse(snapshot.bytes(), Limits::default()).map_err(write_rejected)?;
	Ok(snapshot)
}
