use std::path::Path;

#[cfg(not(windows))]
use sc2bank::{Limits, parse};
use tauri::{AppHandle, Manager as _, State, WebviewWindow};

#[cfg(not(windows))]
use super::fresh_catalog;
#[cfg(windows)]
use super::{Location, windows_default_managed_backups_qualified};
use super::{SelectedBackup, can_browse_bank_backups, take_backup};
use crate::{
	commands::{CommandError, DesktopEngine},
	save::{ActiveTarget, trusted_fingerprint},
	selection::{BANK_EXTENSION, BANK_FILTER, bank_name},
};
#[cfg(not(windows))]
use crate::{export::commit_new_copy, recovery::RecoveryOperation};

#[cfg(windows)]
mod windows_default;

#[tauri::command]
pub(crate) async fn export_active_backup(
	window: WebviewWindow,
	state: State<'_, DesktopEngine>,
	target: ActiveTarget,
	backup_id: usize,
) -> Result<Option<String>, CommandError> {
	if !can_browse_bank_backups() {
		return Err(CommandError::Unavailable);
	}
	let _dialog = state.dialog()?;
	let (suggested, backup) = {
		let mut session = state.engine.lock().map_err(|_| CommandError::Unavailable)?;
		let (selected, revision) = session.selected_for(&target)?;
		trusted_fingerprint(selected)?;
		let suggested = bank_name(&selected.path).map_err(CommandError::File)?;
		(
			suggested,
			take_backup(&mut session, &target, revision, backup_id)?,
		)
	};
	#[cfg(windows)]
	let (target, suggested, backup) = {
		let app = window.app_handle().clone();
		tauri::async_runtime::spawn_blocking(move || -> Result<_, CommandError> {
			let state = app.state::<DesktopEngine>();
			let session = state.engine.lock().map_err(|_| CommandError::Unavailable)?;
			let inventory = app.state::<crate::inventory::InventoryService>();
			match backup.location {
				Location::Adjacent => {
					super::windows_history::validate_export(&session, &target, &backup, &inventory)?
				}
				Location::WindowsDefaultManaged { .. } => {
					let host = default_export_host(&app)?;
					windows_default::validate_export(
						&session, &target, &backup, &inventory, &host,
					)?;
				}
			}
			Ok((target, suggested, backup))
		})
		.await
		.map_err(|_| CommandError::Unavailable)??
	};
	let Some(destination) = crate::native_picker::save_file(
		crate::native_picker::FileDialog::new()
			.set_parent(&window)
			.set_title("Save Bank Backup Copy")
			.set_file_name(&suggested)
			.add_filter(BANK_FILTER, &[BANK_EXTENSION]),
	)
	.await
	.map_err(|_| CommandError::Unavailable)?
	else {
		return Ok(None);
	};
	let destination = destination.path().to_path_buf();
	let app = window.app_handle().clone();
	tauri::async_runtime::spawn_blocking(move || publish(&app, &target, &backup, &destination))
		.await
		.map_err(|_| CommandError::Unavailable)?
		.map(Some)
}

fn publish(
	app: &AppHandle,
	target: &ActiveTarget,
	backup: &SelectedBackup,
	destination: &Path,
) -> Result<String, CommandError> {
	let state = app.state::<DesktopEngine>();
	let session = state.engine.lock().map_err(|_| CommandError::Unavailable)?;
	let (selected, _) = session.selected_for(target)?;
	trusted_fingerprint(selected)?;
	if selected.path != backup.record.source().path() {
		return Err(CommandError::InvalidControl);
	}
	#[cfg(windows)]
	{
		let inventory = app.state::<crate::inventory::InventoryService>();
		match backup.location {
			Location::Adjacent => {
				super::windows_history::publish(&session, target, backup, destination, &inventory)
			}
			Location::WindowsDefaultManaged { .. } => {
				let host = default_export_host(app)?;
				windows_default::publish(&session, target, backup, destination, &inventory, &host)
			}
		}
	}
	#[cfg(not(windows))]
	{
		save_copy(backup, destination)
	}
}

#[cfg(windows)]
fn default_export_host(app: &AppHandle) -> Result<std::path::PathBuf, CommandError> {
	if !windows_default_managed_backups_qualified() {
		return Err(CommandError::Unavailable);
	}
	app.path()
		.app_data_dir()
		.map_err(|_| CommandError::Unavailable)
}

#[cfg(not(windows))]
fn save_copy(backup: &SelectedBackup, destination: &Path) -> Result<String, CommandError> {
	let name = bank_name(destination).map_err(CommandError::File)?;
	let mut catalog = fresh_catalog()?;
	let placement = backup.placement(&mut catalog)?;
	let snapshot = catalog
		.read_verified_backup(&backup.record, placement)
		.map_err(|error| CommandError::WriteRejected(error.to_string()))?;
	parse(snapshot.bytes(), Limits::default())
		.map_err(|error| CommandError::WriteRejected(error.to_string()))?;
	commit_new_copy(destination, snapshot.bytes(), RecoveryOperation::BackupCopy)?;
	Ok(name)
}

#[cfg(test)]
mod tests;
#[cfg(all(test, windows))]
mod windows_tests;
