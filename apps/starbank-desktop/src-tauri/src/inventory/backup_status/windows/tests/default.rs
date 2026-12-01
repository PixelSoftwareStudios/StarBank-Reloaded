use super::*;
use crate::backup_status::windows_default::DefaultBackupStatus;
use starbank_fs::WindowsDefaultBackupDirectory;
use std::os::windows::fs::OpenOptionsExt as _;

const APP_ID: &str = "org.starbank-reloaded.inventory-status-fixture";

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_bulk_default_status_is_partial_metadata_only_and_root_bound()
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
	let mut stream = source.as_os_str().to_os_string();
	stream.push(":status-stream");
	fs::write(std::path::PathBuf::from(&stream), b"unchanged stream")?;
	let data = sandbox.join("Data");
	fs::create_dir(&data)?;
	let host = data.join(APP_ID);
	let service = InventoryService::default();
	service
		.scan_with_roots(ScanMode::Manual(root.clone()), &[])
		.expect("collection");
	let absent = service
		.recorded_backups(GENERATION, DefaultBackupStatus::Resolved(&host))
		.expect("absent default");
	assert!(
		absent
			.iter()
			.all(|row| row.state == BackupPresence::Unknown)
	);
	assert!(!host.exists(), "status must not create default directories");
	let directory = WindowsDefaultBackupDirectory::prepare(&host)?;
	let guard = WindowsSourceReadGuard::open(&source)?;
	let mut catalog = NativeBackupCatalog::new(NonZeroUsize::new(MAX_BYTES).expect("test bound"));
	let id = catalog.create_guarded_default(&backup_source(&source)?, &guard, &directory)?;
	let sidecar = id.path().with_extension("bak.json");
	let metadata = fs::read(&sidecar)?;
	drop(guard);
	drop(directory);
	let payload = fs::OpenOptions::new()
		.read(true)
		.share_mode(0)
		.open(id.path())?;
	let observed = service
		.recorded_backups(GENERATION, DefaultBackupStatus::Resolved(&host))
		.expect("managed status");
	assert_eq!(
		observed
			.iter()
			.filter(|row| row.state == BackupPresence::Recorded)
			.count(),
		1
	);
	assert_eq!(
		observed
			.iter()
			.filter(|row| row.state == BackupPresence::Unknown)
			.count(),
		1
	);
	assert!(!serde_json::to_string(&observed)?.contains(sandbox.to_string_lossy().as_ref()));
	for admission in [
		DefaultBackupStatus::Disabled,
		DefaultBackupStatus::Unavailable,
	] {
		assert!(
			service
				.recorded_backups(GENERATION, admission)
				.expect("partial unavailable")
				.iter()
				.all(|row| row.state == BackupPresence::Unknown)
		);
	}
	assert!(matches!(
		service.recorded_backups(GENERATION - 1, DefaultBackupStatus::Resolved(&host)),
		Err(InventoryError::StaleBank)
	));
	drop(payload);
	fs::remove_file(id.path())?;
	assert!(
		service
			.recorded_backups(GENERATION, DefaultBackupStatus::Resolved(&host))
			.expect("metadata only")
			.iter()
			.any(|row| row.state == BackupPresence::Recorded)
	);
	fs::write(&sidecar, b"invalid record")?;
	assert!(
		service
			.recorded_backups(GENERATION, DefaultBackupStatus::Resolved(&host))
			.expect("suspect")
			.iter()
			.all(|row| row.state == BackupPresence::Unknown)
	);
	fs::write(&sidecar, &metadata)?;
	let moved = sandbox.join("Old collection");
	fs::rename(&root, &moved)?;
	fs::create_dir(&root)?;
	fs::rename(moved.join("Banks"), &parent)?;
	assert!(
		service
			.recorded_backups(GENERATION, DefaultBackupStatus::Resolved(&host))
			.expect("retired root")
			.iter()
			.all(|row| row.state == BackupPresence::Unknown)
	);
	assert_eq!(fs::read(&source)?, BANK);
	assert_eq!(fs::read(&empty)?, BANK);
	assert_eq!(
		fs::read(std::path::PathBuf::from(stream))?,
		b"unchanged stream"
	);
	assert_eq!(fs::read(&sidecar)?, metadata);
	eprintln!(
		"Windows bulk default status: guarded metadata only, no payload read/provision, partial negative semantics, stale generation and retired-root refusal, source/ADS/record preservation verified"
	);
	temporary.close()?;
	Ok(())
}
