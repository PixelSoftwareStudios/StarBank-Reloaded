use std::{
	collections::BTreeSet,
	error::Error,
	ffi::OsString,
	fs::{self, FileTimes, OpenOptions},
	io,
	num::NonZeroUsize,
	os::windows::fs::FileTimesExt as _,
	path::{Path, PathBuf},
};

use starbank_backup::BackupIntegrity;
use starbank_fs::{
	BackupHealth, BackupPlacement, BackupVerification, CommitIntent, CommitOutcome, FileSnapshot,
	NativeBackupCatalog, backup_source, commit, read_snapshot,
};
use tauri::test::MockRuntime;

use super::publication::WindowsBatchDestination;
use super::*;
use crate::inventory::scan_batch_fixture;

mod managed;

const FIXTURE_LIMIT: usize = 16 * 1024;
const FIXTURE_BANKS: [(&str, &[u8]); 3] = [
	("One.SC2Bank", b"<Bank version='1'/>\r\n"),
	("Two.sc2bank", b"<Bank version='2'/>\n"),
	("Three.SC2BANK", b"<Bank version='3'/>\r\n"),
];
const AUDIT_STREAM: &str = ":audit";

#[test]
fn adjacent_batch_publishes_verified_pairs_and_preserves_sources_and_existing_pairs()
-> Result<(), Box<dyn Error>> {
	let fixture = tempfile::tempdir()?;
	let root = fixture.path().canonicalize()?;
	write_banks(&root)?;
	let audited = root.join(FIXTURE_BANKS[0].0);
	let audit_bytes = b"synthetic stream retained on the source";
	fs::write(stream_path(&audited), audit_bytes)?;
	let before = source_snapshots(&root)?;
	let expected_sources = directory_names(&root)?;
	let plan = scan_batch_fixture(&root).expect("freeze adjacent NTFS sources");
	assert_eq!(plan.members.len(), FIXTURE_BANKS.len());
	let sources = plan
		.members
		.iter()
		.map(|member| (member.id.clone(), member.authority.path().to_owned()))
		.collect::<Vec<_>>();
	let mut writer = catalog();
	let mut destination = WindowsBatchDestination::<MockRuntime>::Adjacent;
	let report = execute(
		plan.members,
		|| None,
		|bank, directories| destination.create_one(&mut writer, bank, directories),
	)
	.report;
	drop(writer);
	assert_eq!((report.created, report.failed, report.skipped), (3, 0, 0));
	assert_eq!(report.entries.len(), sources.len());
	let mut expected_names = expected_sources;
	for (entry, (id, source)) in report.entries.iter().zip(sources) {
		assert_eq!(entry.bank_id, id);
		assert_eq!(entry.outcome, BatchOutcome::Created);
		let original = before
			.iter()
			.find(|(path, _)| *path == source)
			.expect("frozen source belongs to fixture");
		let (backup, sidecar) = verify_pair(&root, entry, &source, original.1.bytes())?;
		for path in [&backup, &sidecar] {
			assert!(expected_names.insert(path.file_name().expect("output leaf").to_owned()));
			assert_collision_preserves(path)?;
		}
		if source == audited {
			assert_eq!(
				fs::read(stream_path(&backup)).unwrap_err().kind(),
				io::ErrorKind::NotFound
			);
		}
	}
	assert_eq!(directory_names(&root)?, expected_names);
	assert_sources_unchanged(&before)?;
	assert_eq!(fs::read(stream_path(&audited))?, audit_bytes);
	Ok(())
}

#[test]
fn cancelling_after_a_verified_adjacent_pair_skips_remaining_members_and_releases_lease()
-> Result<(), Box<dyn Error>> {
	let fixture = tempfile::tempdir()?;
	let root = fixture.path().canonicalize()?;
	write_banks(&root)?;
	let before = source_snapshots(&root)?;
	let mut expected_names = directory_names(&root)?;
	let plan = scan_batch_fixture(&root).expect("freeze cancellation fixture");
	assert_eq!(plan.members.len(), FIXTURE_BANKS.len());
	let first = plan.members.first().expect("first frozen member");
	let first_source = first.authority.path().to_owned();
	let first_id = first.id.clone();
	let service = BatchBackupService::default();
	let lease = service.begin().expect("start batch");
	assert!(matches!(service.begin(), Err(BatchBackupError::Busy)));
	let mut writer = catalog();
	let mut destination = WindowsBatchDestination::<MockRuntime>::Adjacent;
	let mut attempts = 0;
	let executed = execute(
		plan.members,
		|| {
			lease
				.cancellation
				.load(Ordering::Acquire)
				.then_some(BatchOutcome::Cancelled)
		},
		|bank, directories| {
			attempts += 1;
			let entry = destination.create_one(&mut writer, bank, directories);
			assert_eq!(entry.outcome, BatchOutcome::Created);
			service
				.cancel()
				.expect("cancel live batch after committed pair");
			entry
		},
	);
	let report = lease
		.complete("main".to_owned(), executed)
		.expect("complete cancelled batch");
	assert_eq!(attempts, 1);
	assert_eq!((report.created, report.failed, report.skipped), (1, 0, 2));
	assert!(report.run_id.is_none());
	assert_eq!(report.entries.len(), FIXTURE_BANKS.len());
	assert_eq!(report.entries[0].bank_id, first_id);
	assert!(
		report.entries[1..].iter().all(|entry| {
			entry.outcome == BatchOutcome::Cancelled && entry.backup_name.is_none()
		})
	);
	let (_, original) = before
		.iter()
		.find(|(path, _)| *path == first_source)
		.expect("first frozen source belongs to fixture");
	let (backup, sidecar) =
		verify_pair(&root, &report.entries[0], &first_source, original.bytes())?;
	for path in [&backup, &sidecar] {
		assert!(expected_names.insert(path.file_name().expect("output leaf").to_owned()));
	}
	assert_eq!(directory_names(&root)?, expected_names);
	assert_sources_unchanged(&before)?;
	let next = service.begin().expect("lease handed to next batch");
	assert!(!next.cancellation.load(Ordering::Acquire));
	Ok(())
}

#[test]
fn adjacent_batch_refuses_a_replacement_at_the_frozen_source_path() -> Result<(), Box<dyn Error>> {
	let fixture = tempfile::tempdir()?;
	let root = fixture.path().canonicalize()?;
	let source = root.join("Frozen.SC2Bank");
	let displaced = root.join("Displaced.bin");
	let original = b"<Bank version='1'/>\r\n";
	let replacement = b"<Bank version='2'/>\r\n";
	fs::write(&source, original)?;
	let plan = scan_batch_fixture(&root).expect("freeze source identity before replacement");
	assert_eq!(plan.members.len(), 1);
	fs::rename(&source, &displaced)?;
	fs::write(&source, replacement)?;
	let original_created = fs::metadata(&displaced)?.created()?;
	OpenOptions::new()
		.write(true)
		.open(&source)?
		.set_times(FileTimes::new().set_created(original_created))?;
	assert_eq!(fs::metadata(&source)?.created()?, original_created);
	let expected_names = directory_names(&root)?;
	let mut writer = catalog();
	let mut destination = WindowsBatchDestination::<MockRuntime>::Adjacent;
	let executed = execute(
		plan.members,
		|| None,
		|bank, directories| destination.create_one(&mut writer, bank, directories),
	);
	assert!(executed.reviews.is_empty());
	let report = executed.report;
	assert_eq!((report.created, report.failed, report.skipped), (0, 1, 0));
	assert_eq!(report.entries.len(), 1);
	assert_eq!(report.entries[0].outcome, BatchOutcome::SourceUnavailable);
	assert!(report.entries[0].backup_name.is_none());
	assert_eq!(directory_names(&root)?, expected_names);
	assert_eq!(fs::read(&source)?, replacement);
	assert_eq!(fs::read(&displaced)?, original);
	Ok(())
}

fn catalog() -> NativeBackupCatalog {
	NativeBackupCatalog::new(NonZeroUsize::new(FIXTURE_LIMIT).expect("nonzero fixture bound"))
}

fn write_banks(root: &Path) -> io::Result<()> {
	for (name, bytes) in FIXTURE_BANKS {
		fs::write(root.join(name), bytes)?;
	}
	Ok(())
}

fn source_snapshots(root: &Path) -> Result<Vec<(PathBuf, FileSnapshot)>, StorageError> {
	FIXTURE_BANKS
		.into_iter()
		.map(|(name, bytes)| {
			let path = root.join(name);
			let snapshot = read_snapshot(&path, FIXTURE_LIMIT)?;
			assert_eq!(snapshot.bytes(), bytes);
			Ok((path, snapshot))
		})
		.collect()
}

fn assert_sources_unchanged(before: &[(PathBuf, FileSnapshot)]) -> Result<(), StorageError> {
	for (path, snapshot) in before {
		let after = read_snapshot(path, FIXTURE_LIMIT)?;
		assert_eq!(after.bytes(), snapshot.bytes());
		assert_eq!(after.fingerprint(), snapshot.fingerprint());
	}
	Ok(())
}

fn stream_path(path: &Path) -> PathBuf {
	let mut leaf = path.file_name().expect("fixture bank leaf").to_owned();
	leaf.push(AUDIT_STREAM);
	path.with_file_name(leaf)
}

fn directory_names(root: &Path) -> io::Result<BTreeSet<OsString>> {
	fs::read_dir(root)?
		.map(|entry| Ok(entry?.file_name()))
		.collect()
}

fn verify_pair(
	root: &Path,
	entry: &BatchEntry,
	source: &Path,
	bytes: &[u8],
) -> Result<(PathBuf, PathBuf), Box<dyn Error>> {
	let backup = root.join(entry.backup_name.as_ref().expect("published backup leaf"));
	let sidecar = backup.with_extension("bak.json");
	assert_eq!(fs::read(&backup)?, bytes);
	assert!(fs::metadata(&sidecar)?.is_file());
	let mut reader = catalog();
	let source = backup_source(source)?;
	assert_eq!(
		reader.load(
			&source,
			BackupPlacement::Adjacent,
			BackupVerification::Verify
		)?,
		0
	);
	let history = reader.history(&source);
	assert_eq!(history.len(), 1);
	let (record, health) = history[0];
	assert_eq!(record.id().path(), backup);
	assert_eq!(record.integrity(), BackupIntegrity::measure(bytes));
	assert_eq!(health, BackupHealth::Verified);
	Ok((backup, sidecar))
}

fn assert_collision_preserves(path: &Path) -> Result<(), StorageError> {
	let before = read_snapshot(path, FIXTURE_LIMIT)?;
	let outcome = commit(
		path,
		b"competing synthetic bytes",
		CommitIntent::CreateNew,
		FIXTURE_LIMIT,
	);
	assert!(
		matches!(&outcome, CommitOutcome::RejectedUnchanged(error) if error.kind() == io::ErrorKind::AlreadyExists),
		"occupied pair component: {outcome:?}"
	);
	let after = read_snapshot(path, FIXTURE_LIMIT)?;
	assert_eq!(after.bytes(), before.bytes());
	assert_eq!(after.fingerprint(), before.fingerprint());
	Ok(())
}
