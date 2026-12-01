use super::BackupPresence;
use crate::inventory::{InventoryError, InventoryService, ScanMode};
use starbank_fs::{NativeBackupCatalog, WindowsSourceReadGuard, backup_source};
use std::{error::Error, fs, num::NonZeroUsize};

const BANK: &[u8] = b"<Bank/>";
const MAX_BYTES: usize = 4_096;
const GENERATION: u64 = 1;

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_bulk_status_ignores_managed_history_and_refuses_replaced_root()
-> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let sandbox = temporary.path().canonicalize()?;
	let root = sandbox.join("Collection");
	let parent = root.join("Banks");
	fs::create_dir_all(&parent)?;
	let source = parent.join("Recorded.SC2Bank");
	let empty = parent.join("Empty.SC2Bank");
	fs::write(&source, BANK)?;
	fs::write(&empty, BANK)?;
	let guard = WindowsSourceReadGuard::open(&source)?;
	let mut catalog = NativeBackupCatalog::new(NonZeroUsize::new(MAX_BYTES).expect("test bound"));
	let id = catalog.create_guarded_adjacent(&backup_source(&source)?, &guard)?;
	let sidecar = id.path().with_extension("bak.json");
	let metadata = fs::read(&sidecar)?;
	drop(guard);
	let service = InventoryService::default();
	service
		.scan_with_roots(ScanMode::Manual(root.clone()), &[])
		.expect("publish collection");
	let statuses = service
		.recorded_backups(
			GENERATION,
			crate::backup_status::windows_default::DefaultBackupStatus::Disabled,
		)
		.expect("status");
	assert_eq!(statuses.len(), 2);
	assert_eq!(
		statuses
			.iter()
			.filter(|row| row.state == BackupPresence::Recorded)
			.count(),
		1
	);
	assert_eq!(
		statuses
			.iter()
			.filter(|row| row.state == BackupPresence::Unknown)
			.count(),
		1
	);
	assert!(!serde_json::to_string(&statuses)?.contains(sandbox.to_string_lossy().as_ref()));
	assert!(matches!(
		service.recorded_backups(
			GENERATION - 1,
			crate::backup_status::windows_default::DefaultBackupStatus::Disabled
		),
		Err(InventoryError::StaleBank)
	));
	let active = service.start_scan(ScanMode::Refresh).expect("active scan");
	let current_generation = active.generation;
	assert!(matches!(
		service.recorded_backups(
			active.generation,
			crate::backup_status::windows_default::DefaultBackupStatus::Disabled
		),
		Err(InventoryError::StaleBank)
	));
	drop(active);
	assert!(matches!(
		service.recorded_backups(
			GENERATION,
			crate::backup_status::windows_default::DefaultBackupStatus::Disabled
		),
		Err(InventoryError::StaleBank)
	));
	assert!(
		service
			.recorded_backups(
				current_generation,
				crate::backup_status::windows_default::DefaultBackupStatus::Disabled
			)
			.expect("current status after releasing the scan lease")
			.iter()
			.any(|row| row.state == BackupPresence::Recorded)
	);
	fs::write(&sidecar, b"invalid metadata")?;
	assert!(
		service
			.recorded_backups(
				current_generation,
				crate::backup_status::windows_default::DefaultBackupStatus::Disabled
			)
			.expect("suspect status")
			.iter()
			.all(|row| row.state == BackupPresence::Unknown)
	);
	fs::write(&sidecar, &metadata)?;
	let displaced = sandbox.join("Original collection");
	fs::rename(&root, &displaced)?;
	fs::create_dir(&root)?;
	// Keep the same bank and immediate parent beneath a different authorized-root identity.
	fs::rename(displaced.join("Banks"), &parent)?;
	assert!(
		service
			.recorded_backups(
				current_generation,
				crate::backup_status::windows_default::DefaultBackupStatus::Disabled
			)
			.expect("retired-root status")
			.iter()
			.all(|row| row.state == BackupPresence::Unknown)
	);
	assert_eq!(fs::read(&source)?, BANK);
	assert_eq!(fs::read(&empty)?, BANK);
	assert_eq!(fs::read(&sidecar)?, metadata);
	eprintln!(
		"Windows bulk status: no managed provider, adjacent recorded/unknown, stale/active refusal, suspect sidecar and retired authorized root verified"
	);
	temporary.close()?;
	Ok(())
}

mod default;
