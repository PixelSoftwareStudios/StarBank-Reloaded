//! Publish each admitted batch member through its platform-specific destination.

use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(not(windows))]
use starbank_fs::BackupPlacement;
#[cfg(windows)]
use starbank_fs::WindowsDefaultBackupDirectory;
use starbank_fs::{BackupId, NativeBackupCatalog, NativeBackupError, backup_source};
use tauri::{AppHandle, Manager as _};

use super::{
	BatchBackupPlacement, BatchOutcome, EntryResult, ExecutedBatch, SharedDirectories, execute,
	leaf_name, review_policy_error,
};
use crate::{
	backup,
	commands::DesktopEngine,
	inventory::{InventoryBatch, InventoryBatchMember, InventoryService},
};

pub(super) fn publish(
	app: &AppHandle,
	plan: InventoryBatch,
	placement: BatchBackupPlacement,
	cancellation: &AtomicBool,
) -> ExecutedBatch {
	let inventory = app.state::<InventoryService>();
	let engine = app.state::<DesktopEngine>();
	let generation = plan.generation;
	#[cfg(not(windows))]
	let mut managed = None;
	#[cfg(windows)]
	let mut destination = WindowsBatchDestination::new(placement, app);
	execute(
		plan.members,
		|| {
			if cancellation.load(Ordering::Acquire) {
				Some(BatchOutcome::Cancelled)
			} else if inventory.validate_batch_generation(generation).is_err() {
				Some(BatchOutcome::InventoryChanged)
			} else {
				None
			}
		},
		|member, directories| {
			let Ok(mut session) = engine.engine.lock() else {
				return EntryResult::plain(BatchOutcome::Rejected);
			};
			// Recheck after the engine lock, before authorizing any backup output.
			if cancellation.load(Ordering::Acquire) {
				return EntryResult::plain(BatchOutcome::Cancelled);
			}
			if inventory.validate_batch_generation(generation).is_err() {
				return EntryResult::plain(BatchOutcome::InventoryChanged);
			}
			#[cfg(not(windows))]
			if member.authority.validate().is_err() {
				return EntryResult::plain(BatchOutcome::SourceUnavailable);
			}
			let Ok(catalog) = backup::catalog(&mut session) else {
				return EntryResult::plain(BatchOutcome::Rejected);
			};
			#[cfg(not(windows))]
			{
				let destination = match placement {
					BatchBackupPlacement::Adjacent => {
						catalog.set_managed_directory(None);
						BackupPlacement::Adjacent
					}
					BatchBackupPlacement::Managed => {
						match managed
							.get_or_insert_with(|| crate::backup_location::backup_folder(app, true))
						{
							Ok(folder) => {
								folder.authorize(catalog);
								BackupPlacement::Managed(folder.path())
							}
							Err(_) => return EntryResult::plain(BatchOutcome::Rejected),
						}
					}
				};
				create_one(catalog, member, destination, directories)
			}
			#[cfg(windows)]
			{
				destination.create_one(catalog, member, directories)
			}
		},
	)
}

#[cfg(not(windows))]
pub(super) fn create_one(
	catalog: &mut NativeBackupCatalog,
	member: &InventoryBatchMember,
	placement: BackupPlacement<'_>,
	directories: &mut SharedDirectories,
) -> EntryResult {
	let Ok(source) = backup_source(member.authority.path()) else {
		return EntryResult::plain(BatchOutcome::SourceUnavailable);
	};
	report_result(catalog.create(&source, placement), directories)
}

#[cfg(windows)]
pub(super) enum WindowsBatchDestination<'app, R: tauri::Runtime> {
	Adjacent,
	DefaultManaged {
		app: &'app AppHandle<R>,
		directory: Option<Result<WindowsDefaultBackupDirectory, BatchOutcome>>,
	},
}

#[cfg(windows)]
impl<'app, R: tauri::Runtime> WindowsBatchDestination<'app, R> {
	pub(super) fn new(placement: BatchBackupPlacement, app: &'app AppHandle<R>) -> Self {
		match placement {
			BatchBackupPlacement::Adjacent => Self::Adjacent,
			BatchBackupPlacement::Managed => Self::DefaultManaged {
				app,
				directory: None,
			},
		}
	}

	pub(super) fn create_one(
		&mut self,
		catalog: &mut NativeBackupCatalog,
		member: &InventoryBatchMember,
		directories: &mut SharedDirectories,
	) -> EntryResult {
		// Hold the frozen source and its admitted root before provisioning a destination.
		let Ok(guard) = member.authority.hold_current() else {
			return EntryResult::plain(BatchOutcome::SourceUnavailable);
		};
		let Ok(source) = backup_source(member.authority.path()) else {
			return EntryResult::plain(BatchOutcome::SourceUnavailable);
		};
		let result = match self {
			Self::Adjacent => catalog.create_guarded_adjacent(&source, &guard),
			Self::DefaultManaged { app, directory } => {
				let directory = directory.get_or_insert_with(|| {
					let host = app
						.path()
						.app_data_dir()
						.map_err(|_| BatchOutcome::Rejected)?;
					WindowsDefaultBackupDirectory::prepare(&host)
						.map_err(|_| BatchOutcome::Rejected)
				});
				let grant = match directory {
					Ok(grant) => grant,
					Err(outcome) => return EntryResult::plain(*outcome),
				};
				catalog.create_guarded_default(&source, &guard, grant)
			}
		};
		report_result(result, directories)
	}
}

fn report_result(
	result: Result<BackupId, NativeBackupError>,
	directories: &mut SharedDirectories,
) -> EntryResult {
	match result {
		Ok(id) => EntryResult {
			outcome: BatchOutcome::Created,
			backup_name: leaf_name(id.path()),
			review: None,
		},
		Err(NativeBackupError::Policy(error)) => review_policy_error(*error, directories),
		Err(_) => EntryResult::plain(BatchOutcome::Rejected),
	}
}
