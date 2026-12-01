use std::{error::Error, fs, num::NonZeroUsize};

use starbank_backup::{BackupPlacement, BackupRecord, BackupRequest};

use super::*;
use crate::{NativeBackupCatalog, WindowsSourceReadGuard, backup_source};

const MAX_BYTES: usize = 4_096;
const ORIGINAL: &[u8] = b"<Bank><!-- original synthetic bank --></Bank>\r\n";
const CHANGED: &[u8] = b"<Bank><!-- refused replacement --></Bank>\r\n";

#[test]
#[ignore = "requires a native Windows host with an ordinary local NTFS temporary directory"]
fn guarded_history_storage_rejects_all_trait_writes_without_effects() -> Result<(), Box<dyn Error>>
{
	let temporary = tempfile::tempdir()?;
	let root = temporary.path().canonicalize()?;
	let path = root.join("Fixture.SC2Bank");
	fs::write(&path, ORIGINAL)?;
	let source = backup_source(&path)?;
	let original = read_snapshot(&path, MAX_BYTES)?;
	let guard = WindowsSourceReadGuard::open_expected(&path, original.fingerprint())?;
	let mut catalog = NativeBackupCatalog::new(NonZeroUsize::new(MAX_BYTES).expect("test bound"));
	// This production create-only transaction also enforces the local NTFS profile.
	let id = catalog.create_guarded_adjacent(&source, &guard)?;
	let record = catalog.get(&id).expect("published record").0.clone();
	let sidecar = sidecar_path(id.path());
	let metadata = fs::read(&sidecar)?;
	let selected = read_snapshot(id.path(), MAX_BYTES)?;
	let next = BackupRecord::from_metadata(
		source.clone(),
		BackupRequest {
			timestamp: record.timestamp(),
			placement: BackupPlacement::Adjacent,
		},
		record.sequence().checked_add(1).expect("one test record"),
		record.reason(),
		record.integrity(),
	)?;
	let names_before = fs::read_dir(&root)?
		.map(|entry| entry.map(|entry| entry.file_name()))
		.collect::<Result<std::collections::BTreeSet<_>, _>>()?;
	let output = root.join("Refused.SC2Bank");
	let mut storage = NativeStorage::read_guarded_adjacent(&path, &guard);
	assert!(matches!(
		storage.commit(&output, CHANGED, StorageIntent::CreateNew, MAX_BYTES),
		CommitState::Rejected(StorageError::Conflict)
	));
	assert!(matches!(
		storage.commit(
			&path,
			CHANGED,
			StorageIntent::ReplaceExpected(original.fingerprint()),
			MAX_BYTES
		),
		CommitState::Rejected(StorageError::Conflict)
	));
	assert!(matches!(
		storage.commit(
			id.path(),
			CHANGED,
			StorageIntent::ReplaceExpected(selected.fingerprint()),
			MAX_BYTES
		),
		CommitState::Rejected(StorageError::Conflict)
	));
	for record in [&record, &next] {
		assert!(matches!(
			storage.record_backup(record),
			Err(RecordFailure::Rejected(StorageError::Conflict))
		));
	}
	assert!(matches!(
		storage.read_file(&path, MAX_BYTES),
		Err(StorageError::Conflict)
	));
	assert!(matches!(
		storage.read_file(&root.join("../Other.SC2Bank"), MAX_BYTES),
		Err(StorageError::Conflict | StorageError::UnsafePath(_))
	));
	assert!(!output.try_exists()?);
	assert!(!next.id().path().try_exists()?);
	assert!(!sidecar_path(next.id().path()).try_exists()?);
	assert_eq!(fs::read(&sidecar)?, metadata);
	assert_eq!(
		read_snapshot(&path, MAX_BYTES)?.fingerprint(),
		original.fingerprint()
	);
	assert_eq!(
		read_snapshot(id.path(), MAX_BYTES)?.fingerprint(),
		selected.fingerprint()
	);
	let names_after = fs::read_dir(&root)?
		.map(|entry| entry.map(|entry| entry.file_name()))
		.collect::<Result<std::collections::BTreeSet<_>, _>>()?;
	assert_eq!(names_before, names_after);
	Ok(())
}
