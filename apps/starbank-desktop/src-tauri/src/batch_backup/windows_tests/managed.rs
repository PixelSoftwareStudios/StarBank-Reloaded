//! Headless Windows managed batch acceptance on disposable app-data and bank folders.

use std::{
	collections::BTreeSet,
	error::Error,
	ffi::OsStr,
	fs, io,
	path::{Path, PathBuf},
	sync::atomic::{AtomicBool, Ordering},
};

use starbank_fs::{
	BackupHealth, BackupVerification, FileSnapshot, WindowsDefaultBackupDirectory,
	WindowsSourceReadGuard, backup_source,
};
use tauri::{
	App, Manager as _,
	test::{MockRuntime, mock_builder, mock_context, noop_assets},
	utils::config::AppDirectoriesOverride,
};

use super::{
	BatchBackupError, BatchBackupPlacement, BatchBackupService, BatchEntry, BatchOutcome,
	FIXTURE_BANKS, FIXTURE_LIMIT, WindowsBatchDestination, assert_collision_preserves,
	assert_sources_unchanged, catalog, directory_names, execute, scan_batch_fixture,
	source_snapshots, stream_path, write_banks,
};

const FIXTURE_BANK_ROOT: &str = "Banks";
const FIXTURE_OS_DATA: &str = "Roaming";
const FIXTURE_APP_ID: &str = "org.starbank.batch-test";
const FIXTURE_BACKUPS: &str = "Backups";
const LEGACY_PREFERENCES: &str = "backup-preferences.json";

struct Fixture {
	_directory: tempfile::TempDir,
	root: PathBuf,
	app_data: PathBuf,
}

impl Fixture {
	fn new() -> io::Result<Self> {
		let directory = tempfile::tempdir()?;
		let path = directory.path().canonicalize()?;
		let root = path.join(FIXTURE_BANK_ROOT);
		let data = path.join(FIXTURE_OS_DATA);
		fs::create_dir(&root)?;
		fs::create_dir(&data)?;
		write_banks(&root)?;
		Ok(Self {
			_directory: directory,
			root,
			app_data: data.join(FIXTURE_APP_ID),
		})
	}

	fn app(&self) -> Result<App<MockRuntime>, Box<dyn Error>> {
		let mut context = mock_context(noop_assets());
		context.config_mut().app.app_directories_override =
			Some(AppDirectoriesOverride::Root(self.app_data.clone()));
		let app = mock_builder().build(context)?;
		assert!(app.webview_windows().is_empty());
		assert_eq!(app.path().app_data_dir()?, self.app_data);
		Ok(app)
	}
}

fn managed_destination(app: &App<MockRuntime>) -> WindowsBatchDestination<'_, MockRuntime> {
	WindowsBatchDestination::new(BatchBackupPlacement::Managed, app.handle())
}

#[test]
fn default_managed_batch_uses_host_path_and_retains_verified_pairs() -> Result<(), Box<dyn Error>> {
	let fixture = Fixture::new()?;
	// The Windows default route must work even if the old custom settings cannot be read.
	fs::create_dir(&fixture.app_data)?;
	let legacy = fixture.app_data.join(LEGACY_PREFERENCES);
	let legacy_bytes = b"invalid synthetic backup preferences";
	fs::write(&legacy, legacy_bytes)?;
	let app = fixture.app()?;
	let audited = fixture.root.join(FIXTURE_BANKS[0].0);
	let audit_bytes = b"synthetic stream retained with the live bank";
	fs::write(stream_path(&audited), audit_bytes)?;
	let before = source_snapshots(&fixture.root)?;
	let source_names = directory_names(&fixture.root)?;
	let plan = scan_batch_fixture(&fixture.root).expect("freeze managed NTFS sources");
	assert_eq!(plan.members.len(), FIXTURE_BANKS.len());
	let sources = plan
		.members
		.iter()
		.map(|member| (member.id.clone(), member.authority.path().to_owned()))
		.collect::<Vec<_>>();
	let mut writer = catalog();
	let mut destination = managed_destination(&app);
	let mut attempts = 0;
	let managed_path = fixture.app_data.join(FIXTURE_BACKUPS);
	let result = execute(
		plan.members,
		|| None,
		|bank, directories| {
			attempts += 1;
			let entry = destination.create_one(&mut writer, bank, directories);
			if attempts == 1 {
				assert_eq!(entry.outcome, BatchOutcome::Created);
				assert!(
					fs::rename(&managed_path, fixture.app_data.join("Retired")).is_err(),
					"the live batch must retain the managed directory between members"
				);
			}
			entry
		},
	);
	drop((writer, destination));
	assert!(result.reviews.is_empty());
	let report = result.report;
	assert_eq!((report.created, report.failed, report.skipped), (3, 0, 0));
	assert_eq!(report.entries.len(), sources.len());
	let directory = WindowsDefaultBackupDirectory::open_existing(&fixture.app_data)?
		.expect("reopen the qualified default directory after the batch");
	assert_eq!(directory.path(), managed_path);
	let mut expected_names = BTreeSet::new();
	for (entry, (id, source)) in report.entries.iter().zip(sources) {
		assert_eq!(entry.bank_id, id);
		assert_eq!(entry.outcome, BatchOutcome::Created);
		let (_, original) = before
			.iter()
			.find(|(path, _)| *path == source)
			.expect("frozen source belongs to fixture");
		let (backup, sidecar) = verify_managed_pair(&directory, entry, &source, original)?;
		for path in [&backup, &sidecar] {
			assert!(
				expected_names.insert(path.file_name().expect("published output leaf").to_owned())
			);
			assert_collision_preserves(path)?;
		}
		if source == audited {
			assert_eq!(
				fs::read(stream_path(&backup)).unwrap_err().kind(),
				io::ErrorKind::NotFound
			);
		}
	}
	assert_eq!(directory_names(directory.path())?, expected_names);
	assert_eq!(directory_names(&fixture.root)?, source_names);
	assert_sources_unchanged(&before)?;
	assert_eq!(fs::read(stream_path(&audited))?, audit_bytes);
	assert_eq!(fs::read(legacy)?, legacy_bytes);
	Ok(())
}

#[test]
fn default_managed_batch_cancel_preserves_completed_pair_and_skips_remaining_banks()
-> Result<(), Box<dyn Error>> {
	let fixture = Fixture::new()?;
	let app = fixture.app()?;
	let mut destination = managed_destination(&app);
	let mut writer = catalog();
	let mut attempts = 0;
	let cancelled = AtomicBool::new(true);
	let plan = scan_batch_fixture(&fixture.root).expect("freeze already-cancelled batch");
	let cancelled_batch = execute(
		plan.members,
		|| {
			cancelled
				.load(Ordering::Acquire)
				.then_some(BatchOutcome::Cancelled)
		},
		|bank, directories| {
			attempts += 1;
			destination.create_one(&mut writer, bank, directories)
		},
	);
	assert_eq!(
		(
			cancelled_batch.report.created,
			cancelled_batch.report.failed,
			cancelled_batch.report.skipped
		),
		(0, 0, 3)
	);
	assert_eq!(attempts, 0);
	assert!(
		!fixture.app_data.exists(),
		"a cancelled batch must not provision directories"
	);

	let before = source_snapshots(&fixture.root)?;
	let source_names = directory_names(&fixture.root)?;
	let plan = scan_batch_fixture(&fixture.root).expect("freeze managed NTFS sources");
	let first = plan.members.first().expect("first frozen source");
	let first_id = first.id.clone();
	let first_source = first.authority.path().to_owned();
	let service = BatchBackupService::default();
	let lease = service.begin().expect("start managed batch");
	assert!(matches!(service.begin(), Err(BatchBackupError::Busy)));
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
			service.cancel().expect("cancel after a verified pair");
			entry
		},
	);
	let report = lease
		.complete("main".to_owned(), executed)
		.expect("complete cancelled batch");
	drop((writer, destination));
	assert_eq!(attempts, 1);
	assert_eq!((report.created, report.failed, report.skipped), (1, 0, 2));
	assert_eq!(report.entries[0].bank_id, first_id);
	assert!(
		report.entries[1..].iter().all(|entry| {
			entry.outcome == BatchOutcome::Cancelled && entry.backup_name.is_none()
		})
	);
	let directory = WindowsDefaultBackupDirectory::open_existing(&fixture.app_data)?
		.expect("reopen the completed managed pair");
	let (_, original) = before
		.iter()
		.find(|(path, _)| *path == first_source)
		.expect("first frozen source belongs to fixture");
	verify_managed_pair(&directory, &report.entries[0], &first_source, original)?;
	assert_eq!(directory_names(directory.path())?.len(), 2);
	assert_eq!(directory_names(&fixture.root)?, source_names);
	assert_sources_unchanged(&before)?;
	let next = service.begin().expect("lease handed to next batch");
	assert!(!next.cancellation.load(Ordering::Acquire));
	Ok(())
}

#[test]
fn default_managed_batch_refuses_stale_root_and_invalid_destination_without_adjacent_effects()
-> Result<(), Box<dyn Error>> {
	let fixture = Fixture::new()?;
	let app = fixture.app()?;
	let source_names = directory_names(&fixture.root)?;
	let plan = scan_batch_fixture(&fixture.root).expect("freeze original root authority");
	let retired = fixture.root.with_file_name("Retired banks");
	fs::rename(&fixture.root, &retired)?;
	fs::create_dir(&fixture.root)?;
	for name in &source_names {
		fs::rename(retired.join(name), fixture.root.join(name))?;
	}
	let before = source_snapshots(&fixture.root)?;

	let mut writer = catalog();
	let mut destination = managed_destination(&app);
	let stale = execute(
		plan.members,
		|| None,
		|bank, directories| destination.create_one(&mut writer, bank, directories),
	);
	assert!(stale.reviews.is_empty());
	assert_eq!(
		(
			stale.report.created,
			stale.report.failed,
			stale.report.skipped
		),
		(0, 3, 0)
	);
	assert!(
		stale
			.report
			.entries
			.iter()
			.all(|entry| entry.outcome == BatchOutcome::SourceUnavailable)
	);
	assert!(
		!fixture.app_data.exists(),
		"a stale source must not provision storage"
	);

	let plan = scan_batch_fixture(&fixture.root).expect("authorize the current root");
	let copy_path = fixture.app_data.join(FIXTURE_BACKUPS);
	let occupied = b"synthetic occupied directory name";
	fs::create_dir(&fixture.app_data)?;
	fs::write(&copy_path, occupied)?;
	let rejected = execute(
		plan.members,
		|| None,
		|bank, directories| destination.create_one(&mut writer, bank, directories),
	);
	assert!(rejected.reviews.is_empty());
	assert_eq!(
		(
			rejected.report.created,
			rejected.report.failed,
			rejected.report.skipped
		),
		(0, 3, 0)
	);
	assert!(
		rejected.report.entries.iter().all(|entry| {
			entry.outcome == BatchOutcome::Rejected && entry.backup_name.is_none()
		})
	);
	assert_eq!(fs::read(&copy_path)?, occupied);
	assert_eq!(directory_names(&fixture.app_data)?.len(), 1);
	assert_eq!(directory_names(&fixture.root)?, source_names);
	assert_sources_unchanged(&before)?;
	Ok(())
}

fn verify_managed_pair(
	directory: &WindowsDefaultBackupDirectory,
	entry: &BatchEntry,
	source_path: &Path,
	original: &FileSnapshot,
) -> Result<(PathBuf, PathBuf), Box<dyn Error>> {
	let leaf = OsStr::new(
		entry
			.backup_name
			.as_ref()
			.expect("published managed backup leaf"),
	);
	let backup = directory.path().join(leaf);
	let sidecar = backup.with_extension("bak.json");
	let source = backup_source(source_path)?;
	let guard = WindowsSourceReadGuard::open_expected(source_path, original.fingerprint())?;
	let mut reader = catalog();
	assert_eq!(
		reader.load_guarded_default(&source, &guard, directory, BackupVerification::Verify)?,
		0,
	);
	let history = reader.history(&source);
	assert_eq!(history.len(), 1);
	let (record, health) = history[0];
	assert_eq!(record.id().path(), backup);
	assert_eq!(health, BackupHealth::Verified);
	let copied = reader.read_verified_guarded_default(record, &guard, directory)?;
	assert_eq!(copied.bytes(), original.bytes());
	assert!(
		!directory
			.read_snapshot(sidecar.file_name().expect("sidecar leaf"), FIXTURE_LIMIT)?
			.bytes()
			.is_empty()
	);
	Ok((backup, sidecar))
}
