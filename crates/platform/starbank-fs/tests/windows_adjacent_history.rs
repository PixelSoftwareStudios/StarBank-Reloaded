#![cfg(windows)]

use std::{error::Error, ffi::OsString, fs, num::NonZeroUsize, path::Path};

use starbank_backup::{BackupRecord, BackupRequest};
use starbank_fs::{
	BackupHealth, BackupPlacement, BackupVerification, CommitIntent, CommitOutcome,
	NativeBackupCatalog, WindowsSourceReadGuard, backup_source, commit, read_snapshot,
};

const MAX_BYTES: usize = 4_096;
const ORIGINAL_XML: &str =
	"<Bank><Section name='Player'><Key name='Gold'><Value int='001'/></Key></Section></Bank>\r\n";
const LIVE_XML: &str =
	"<Bank><Section name='Player'><Key name='Gold'><Value int='007'/></Key></Section></Bank>\r\n";
const SOURCE_STREAM: &str = "synthetic-stream";
const STREAM_BYTES: &[u8] = b"unchanged synthetic named stream";
const SIDECAR_SUFFIX: &str = ".json";

fn utf16(text: &str) -> Vec<u8> {
	std::iter::once(0xfeff)
		.chain(text.encode_utf16())
		.flat_map(u16::to_le_bytes)
		.collect()
}

fn catalog() -> NativeBackupCatalog {
	NativeBackupCatalog::new(NonZeroUsize::new(MAX_BYTES).expect("test bound"))
}

fn appended(path: &Path, suffix: &str) -> std::path::PathBuf {
	let mut name = OsString::from(path);
	name.push(suffix);
	name.into()
}

#[test]
#[ignore = "requires a native Windows host with an ordinary local NTFS temporary directory"]
fn guarded_adjacent_history_reads_and_copies_reviewed_bytes_without_changing_live_source()
-> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = temporary.path().canonicalize()?;
	let source_path = root.join("Fixture.SC2Bank");
	let original = utf16(ORIGINAL_XML);
	let live = utf16(LIVE_XML);
	fs::write(&source_path, &original)?;
	let stream_path = appended(&source_path, &format!(":{SOURCE_STREAM}"));
	fs::write(&stream_path, STREAM_BYTES)?;
	let source = backup_source(&source_path)?;
	let first = read_snapshot(&source_path, MAX_BYTES)?;
	let guard = WindowsSourceReadGuard::open_expected(&source_path, first.fingerprint())?;
	let mut created = catalog();
	let id = created.create_guarded_adjacent(&source, &guard)?;
	let record = created.get(&id).expect("created record").0.clone();
	assert_eq!(fs::read(id.path())?, original);
	let sidecar = appended(id.path(), SIDECAR_SUFFIX);
	let sidecar_bytes = fs::read(&sidecar)?;
	drop(guard);

	fs::write(&source_path, &live)?;
	let current = read_snapshot(&source_path, MAX_BYTES)?;
	let guard = WindowsSourceReadGuard::open_expected(&source_path, current.fingerprint())?;
	let mut restarted = catalog();
	assert_eq!(
		restarted.load_guarded_adjacent(&source, &guard, BackupVerification::Recorded)?,
		0
	);
	assert_eq!(restarted.history(&source).len(), 1);
	assert_eq!(
		restarted.get(&id).expect("recorded").1,
		BackupHealth::Unverified
	);
	assert_eq!(
		restarted.load_guarded_adjacent(&source, &guard, BackupVerification::Verify)?,
		0
	);
	let (loaded, health) = restarted.get(&id).expect("verified record");
	assert_eq!(loaded, &record);
	assert_eq!(health, BackupHealth::Verified);
	let selected = restarted.read_verified_guarded_adjacent(loaded, &guard)?;
	assert_eq!(selected.bytes(), original);
	let copy = root.join("Selected copy.SC2Bank");
	let outcome = commit(&copy, selected.bytes(), CommitIntent::CreateNew, MAX_BYTES);
	let CommitOutcome::CommittedVerified(receipt) = outcome else {
		panic!("copy was not verified: {outcome:?}");
	};
	assert_eq!(
		receipt.fingerprint(),
		read_snapshot(&copy, MAX_BYTES)?.fingerprint()
	);
	assert_eq!(fs::read(&copy)?, original);
	let copied = read_snapshot(&copy, MAX_BYTES)?;
	assert!(matches!(
		commit(&copy, &live, CommitIntent::CreateNew, MAX_BYTES),
		CommitOutcome::RejectedUnchanged(_)
	));
	assert_eq!(
		read_snapshot(&copy, MAX_BYTES)?.fingerprint(),
		copied.fingerprint()
	);
	assert_eq!(fs::read(&sidecar)?, sidecar_bytes);
	assert_eq!(fs::read(id.path())?, original);
	assert_eq!(fs::read(&stream_path)?, STREAM_BYTES);
	assert_eq!(
		read_snapshot(&source_path, MAX_BYTES)?.fingerprint(),
		current.fingerprint()
	);

	let foreign = backup_source(&root.join("Other/Fixture.SC2Bank"))?;
	assert!(
		restarted
			.load_guarded_adjacent(&foreign, &guard, BackupVerification::Verify)
			.is_err()
	);
	let foreign_record = BackupRecord::from_metadata(
		foreign,
		BackupRequest {
			timestamp: record.timestamp(),
			placement: BackupPlacement::Adjacent,
		},
		record.sequence(),
		record.reason(),
		record.integrity(),
	)?;
	assert!(
		restarted
			.read_verified_guarded_adjacent(&foreign_record, &guard)
			.is_err()
	);
	let other_path = root.join("Other.SC2Bank");
	fs::write(&other_path, &live)?;
	let other_snapshot = read_snapshot(&other_path, MAX_BYTES)?;
	let other_guard =
		WindowsSourceReadGuard::open_expected(&other_path, other_snapshot.fingerprint())?;
	assert!(
		restarted
			.read_verified_guarded_adjacent(&record, &other_guard)
			.is_err()
	);
	assert!(WindowsSourceReadGuard::open_expected(&source_path, first.fingerprint()).is_err());

	// A still-valid sidecar with a different reason must not authorize an old review.
	let mut changed: serde_json::Value = serde_json::from_slice(&sidecar_bytes)?;
	changed["reason"] = serde_json::json!("explicit_save");
	fs::write(&sidecar, serde_json::to_vec(&changed)?)?;
	assert!(
		restarted
			.read_verified_guarded_adjacent(&record, &guard)
			.is_err()
	);
	fs::write(&sidecar, &sidecar_bytes)?;
	fs::write(id.path(), &live)?;
	assert!(
		restarted
			.read_verified_guarded_adjacent(&record, &guard)
			.is_err()
	);
	let mut suspect = catalog();
	assert_eq!(
		suspect.load_guarded_adjacent(&source, &guard, BackupVerification::Verify)?,
		0
	);
	assert_eq!(
		suspect.get(&id).expect("suspect record").1,
		BackupHealth::Unverified
	);
	fs::write(id.path(), &original)?;

	fs::write(&sidecar, b"{}")?;
	let mut rejected = catalog();
	assert_eq!(
		rejected.load_guarded_adjacent(&source, &guard, BackupVerification::Verify)?,
		1
	);
	assert!(rejected.history(&source).is_empty());
	assert!(
		restarted
			.read_verified_guarded_adjacent(&record, &guard)
			.is_err()
	);
	fs::write(&sidecar, &sidecar_bytes)?;
	assert_eq!(
		restarted
			.read_verified_guarded_adjacent(&record, &guard)?
			.bytes(),
		original
	);
	assert_eq!(fs::read(&stream_path)?, STREAM_BYTES);
	assert_eq!(
		read_snapshot(&source_path, MAX_BYTES)?.fingerprint(),
		current.fingerprint()
	);
	assert_eq!(fs::read(&sidecar)?, sidecar_bytes);
	Ok(())
}
