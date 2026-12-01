#[cfg(any(not(windows), test))]
use std::path::Path;
use std::path::PathBuf;

use serde::Serialize;
#[cfg(any(not(windows), test))]
use starbank_fs::{BackupPlacement, BackupVerification, backup_source};
use starbank_fs::{BankSource, Fingerprint, NativeBackupCatalog};
use tauri::{AppHandle, Manager as _, WebviewWindow};

use crate::{
	commands::{CommandError, DesktopEngine},
	save::{ActiveTarget, trusted_fingerprint},
};

#[cfg(not(windows))]
use crate::backup_location::backup_history;
#[cfg(any(not(windows), test))]
use crate::{backup::fresh_catalog, backup_location::ManagedBackupHistory};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) mod windows_default;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActiveBackupStatus {
	state: Status,
	record_count: usize,
	rejected_metadata: usize,
	latest_timestamp_utc: Option<String>,
	incomplete: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
	NeverBackedUp,
	Recorded,
	Unknown,
}

#[derive(Debug, Eq, PartialEq)]
struct PinnedSelection {
	path: PathBuf,
	fingerprint: Fingerprint,
}

#[tauri::command]
pub(crate) async fn active_backup_status(
	window: WebviewWindow,
	target: ActiveTarget,
) -> Result<ActiveBackupStatus, CommandError> {
	let app = window.app_handle().clone();
	tauri::async_runtime::spawn_blocking(move || status_for_selection(&app, &target))
		.await
		.map_err(|_| CommandError::Unavailable)?
}

fn status_for_selection(
	app: &AppHandle,
	target: &ActiveTarget,
) -> Result<ActiveBackupStatus, CommandError> {
	#[cfg(windows)]
	{
		let app_data = crate::backup::windows_default_managed_backups_qualified()
			.then(|| app.path().app_data_dir());
		let default = match &app_data {
			None => windows_default::DefaultBackupStatus::Disabled,
			Some(Ok(path)) => windows_default::DefaultBackupStatus::Resolved(path),
			Some(Err(_)) => windows_default::DefaultBackupStatus::Unavailable,
		};
		windows::for_selection(
			&app.state::<DesktopEngine>(),
			&app.state::<crate::inventory::InventoryService>(),
			target,
			default,
		)
	}
	#[cfg(not(windows))]
	{
		let engine = app.state::<DesktopEngine>();
		let pinned = selected(&engine, target)?;
		let status = recorded_status(&pinned.path, &backup_history(app))?;
		if selected(&engine, target)? != pinned {
			return Err(CommandError::Unavailable);
		}
		Ok(status)
	}
}

fn selected(
	engine: &DesktopEngine,
	target: &ActiveTarget,
) -> Result<PinnedSelection, CommandError> {
	let session = engine
		.engine
		.lock()
		.map_err(|_| CommandError::Unavailable)?;
	let (bank, _) = session.selected_for(target)?;
	Ok(PinnedSelection {
		path: bank.path.clone(),
		fingerprint: trusted_fingerprint(bank)?.clone(),
	})
}

#[cfg(any(not(windows), test))]
fn recorded_status(
	path: &Path,
	managed: &ManagedBackupHistory,
) -> Result<ActiveBackupStatus, CommandError> {
	let Ok(source) = backup_source(path) else {
		return Ok(ActiveBackupStatus {
			state: Status::Unknown,
			record_count: 0,
			rejected_metadata: 0,
			latest_timestamp_utc: None,
			incomplete: true,
		});
	};
	let mut catalog = fresh_catalog()?;
	let adjacent = catalog.load(
		&source,
		BackupPlacement::Adjacent,
		BackupVerification::Recorded,
	);
	let mut incomplete = managed.unavailable > 0 || adjacent.is_err();
	let mut rejected_metadata = adjacent.unwrap_or_default();
	for folder in &managed.folders {
		if path.parent() == Some(folder.path()) {
			continue;
		}
		folder.authorize(&mut catalog);
		match catalog.load(
			&source,
			BackupPlacement::Managed(folder.path()),
			BackupVerification::Recorded,
		) {
			Ok(rejected) => rejected_metadata += rejected,
			Err(_) => incomplete = true,
		}
	}
	incomplete |= rejected_metadata != 0;
	Ok(summarize(&catalog, &source, rejected_metadata, incomplete))
}

fn summarize(
	catalog: &NativeBackupCatalog,
	source: &BankSource,
	rejected_metadata: usize,
	incomplete: bool,
) -> ActiveBackupStatus {
	let history = catalog.history(source);
	let record_count = history.len();
	let latest_timestamp_utc = history
		.first()
		.map(|(record, _)| record.timestamp().to_string());
	let state = match (record_count, incomplete) {
		(0, true) => Status::Unknown,
		(0, false) => Status::NeverBackedUp,
		_ => Status::Recorded,
	};
	ActiveBackupStatus {
		state,
		record_count,
		rejected_metadata,
		latest_timestamp_utc,
		incomplete,
	}
}

#[cfg(test)]
mod tests;
