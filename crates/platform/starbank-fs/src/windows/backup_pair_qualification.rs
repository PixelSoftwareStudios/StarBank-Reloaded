//! Owned Windows process interruption after verified file publication in a backup pair.

use std::{
	error::Error,
	ffi::{OsStr, OsString},
	fs::{self, OpenOptions},
	io::{self, Read as _, Write as _},
	num::NonZeroUsize,
	os::windows::fs::OpenOptionsExt as _,
	path::{Path, PathBuf},
};

use starbank_backup::{
	BackupCatalog, BackupIntegrity, BackupPlacement, BackupReason, BackupRecord, BackupRequest,
};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

use crate::{
	BackupHealth, BackupPresence, BackupVerification, BankSource, FileSnapshot,
	NativeBackupCatalog, WindowsDefaultBackupDirectory, WindowsSourceReadGuard,
	backup_metadata::sidecar_path,
	backup_source,
	backup_storage::NativeStorage,
	read_snapshot, scan_guarded_backup_presence,
	windows::{NO_REPARSE_OR_RECALL, read_directory},
};

use super::{
	DirectoryScope, Identity,
	default_backup_directory::BACKUPS_DIRECTORY,
	process_test_io::Worker,
	rename_qualification::{prepare_reduced_fixture, with_reduced_token},
	stage_security::SecurityObservation,
};

mod protocol;
mod worker;

use protocol::{
	ArtifactProof, Authorization, Cut, Evidence, FIXTURE_ENV, FRAME_PREFIX, FileId, MARKER,
	MAX_FRAME_BYTES, MarkerKind, NONCE_ENV, Nonce, ROOT_PREFIX, ReadyFrame, START_BYTE,
	assert_same_snapshot, launch,
};

const SOURCE_DIR: &str = "Banks";
const DATA_DIR: &str = "AppDataRoot";
const APP_ID: &str = "org.starbank.backup-pair-test";
const BANK_NAME: &str = "InterruptionFixture.SC2Bank";
const BANK: &[u8] = b"<Bank><!-- owned backup interruption fixture --></Bank>\r\n";
const STREAM_SUFFIX: &str = ":FixtureStream:$DATA";
const STREAM: &[u8] = b"retained fixture stream";
const TIMESTAMP: &str = "20261130_120000";
const MAX_BYTES: usize = 4_096;
type TestResult<T = ()> = Result<T, Box<dyn Error>>;

struct Fixture {
	root: DirectoryScope,
	source: BankSource,
	guard: WindowsSourceReadGuard,
	directory: WindowsDefaultBackupDirectory,
	opening: FileSnapshot,
	source_security: SecurityObservation,
	stream: Vec<u8>,
}

impl Fixture {
	fn open(root: &Path, scope: DirectoryScope) -> TestResult<Self> {
		let parent = root.join(SOURCE_DIR);
		let bank = parent.join(BANK_NAME);
		let opening = read_snapshot(&bank, MAX_BYTES)?;
		let source = backup_source(&bank)?;
		let guard = WindowsSourceReadGuard::open_expected(&bank, opening.fingerprint())?;
		assert_eq!(
			FileId::from(guard.ancestor_identity(root)?),
			FileId::from(scope.identity)
		);
		let source_scope = DirectoryScope::open_parent(&parent)?;
		let file = source_scope.open_file(OsStr::new(BANK_NAME))?;
		assert_eq!(
			Identity::read(&file)?,
			opening.fingerprint().windows.file.identity
		);
		let source_security = SecurityObservation::read(&file)?;
		let stream = read_fixture_stream(&bank, Identity::read(&file)?)?;
		assert_eq!(
			opening.bytes(),
			BANK,
			"only the exact synthetic bank may enter the harness"
		);
		assert_eq!(
			stream, STREAM,
			"the retained named stream belongs to the fixture"
		);
		require_names(&source_scope, &parent, &[OsStr::new(BANK_NAME)])?;
		let host = root.join(DATA_DIR).join(APP_ID);
		let directory = WindowsDefaultBackupDirectory::open_existing(&host)?
			.ok_or_else(|| io::Error::other("missing owned default backup directory"))?;
		Ok(Self {
			root: scope,
			source,
			guard,
			directory,
			opening,
			source_security,
			stream,
		})
	}

	fn request(&self) -> BackupRequest<'_> {
		BackupRequest {
			timestamp: TIMESTAMP.parse().expect("fixed fixture timestamp"),
			placement: BackupPlacement::Managed(self.directory.path()),
		}
	}

	fn record(&self, sequence: u16) -> TestResult<BackupRecord> {
		Ok(BackupRecord::from_metadata(
			self.source.clone(),
			self.request(),
			sequence,
			BackupReason::Requested,
			BackupIntegrity::measure(BANK),
		)?)
	}

	fn read_leaf(&self, path: &Path) -> TestResult<FileSnapshot> {
		assert_eq!(
			path.parent(),
			Some(self.directory.path()),
			"fixture artifact parent"
		);
		let leaf = path.file_name().expect("portable fixture artifact leaf");
		Ok(self.directory.read_snapshot(leaf, MAX_BYTES)?)
	}

	fn verify_binding(&self, authorization: &Authorization) {
		assert_eq!(FileId::from(self.root.identity), authorization.root);
		assert_eq!(
			FileId::from(self.opening.fingerprint().windows.directory),
			authorization.source_parent
		);
		assert_eq!(
			FileId::from(self.opening.fingerprint().windows.file.identity),
			authorization.source
		);
		assert_eq!(
			FileId::from(self.directory.identity()),
			authorization.directory
		);
		assert_eq!(
			self.opening.fingerprint().sha256(),
			&authorization.source_sha256
		);
	}

	fn verify_source(&self, other: &Self) {
		assert_same_snapshot(&self.opening, &other.opening);
		assert_eq!(self.source_security, other.source_security);
		assert_eq!(self.stream, other.stream);
	}
}

fn limit() -> NonZeroUsize {
	NonZeroUsize::new(MAX_BYTES).expect("positive fixture bound")
}

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_default_backup_pair_process_death_preserves_artifacts_and_unique_retry() -> TestResult
{
	for cut in [Cut::PayloadVerified, Cut::SidecarVerified] {
		let temporary = tempfile::Builder::new().prefix(ROOT_PREFIX).tempdir()?;
		let root = prepare_reduced_fixture(&temporary)?;
		let (auth, initial) = reduced(|| prepare(&root, cut))?;
		// Spawn and reap outside impersonation. Setup and observations use the reduced actor.
		let mut child = Worker::<ReadyFrame>::spawn(&root, &auth.nonce, launch())?;
		let frame = child.ready()?;
		let evidence = reduced(|| inspect_ready(&root, &auth, &initial, frame))?;
		let status = child.terminate()?;
		assert!(
			!status.success(),
			"the owned child was terminated at the blocked cut"
		);
		reduced(|| verify_restart(&root, &auth, &initial, &evidence))?;
		drop(initial);
		temporary.close()?;
		eprintln!(
			"Windows backup pair {cut:?}: worker terminated and reaped, exact artifacts and source retained, restart and explicit sequence retry verified"
		);
	}
	Ok(())
}

fn prepare(root: &Path, cut: Cut) -> TestResult<(Authorization, Fixture)> {
	let parent = root.join(SOURCE_DIR);
	fs::create_dir(&parent)?;
	let source = parent.join(BANK_NAME);
	fs::write(&source, BANK)?;
	fs::write(stream_path(&source), STREAM)?;
	let data = root.join(DATA_DIR);
	fs::create_dir(&data)?;
	WindowsDefaultBackupDirectory::prepare(&data.join(APP_ID))?;
	let fixture = open_fixture(root)?;
	let mut nonce = Nonce::default();
	getrandom::fill(&mut nonce).map_err(|error| io::Error::other(error.to_string()))?;
	let auth = Authorization {
		kind: MarkerKind::StarbankSyntheticBackupPairV1,
		nonce,
		cut,
		root: fixture.root.identity.into(),
		source_parent: fixture.opening.fingerprint().windows.directory.into(),
		source: fixture.opening.fingerprint().windows.file.identity.into(),
		directory: fixture.directory.identity().into(),
		source_sha256: *fixture.opening.fingerprint().sha256(),
	};
	let bytes = serde_json::to_vec(&auth)?;
	assert!(bytes.len() <= MAX_FRAME_BYTES);
	let mut marker = OpenOptions::new()
		.write(true)
		.create_new(true)
		.open(root.join(MARKER))?;
	marker.write_all(&bytes)?;
	marker.sync_all()?;
	drop(marker);
	require_fixture_tree(root, &fixture)?;
	Ok((auth, fixture))
}

fn inspect_ready(
	root: &Path,
	auth: &Authorization,
	initial: &Fixture,
	frame: ReadyFrame,
) -> TestResult<Evidence> {
	assert_eq!(frame.nonce, auth.nonce);
	assert_eq!(frame.cut, auth.cut);
	assert_eq!(frame.directory, auth.directory);
	let current = open_fixture(root)?;
	current.verify_binding(auth);
	current.verify_source(initial);
	require_fixture_tree(root, &current)?;
	let first = current.record(0)?;
	let evidence = Evidence::read(&current, &first, auth.cut)?;
	assert_eq!(frame.payload, ArtifactProof::from(&evidence.payload));
	assert_eq!(
		frame.sidecar,
		evidence.sidecar.as_ref().map(ArtifactProof::from)
	);
	require_artifact_names(&current, &first, auth.cut, None)?;
	Ok(evidence)
}

fn verify_restart(
	root: &Path,
	auth: &Authorization,
	initial: &Fixture,
	before: &Evidence,
) -> TestResult {
	let current = open_fixture(root)?;
	current.verify_binding(auth);
	current.verify_source(initial);
	require_fixture_tree(root, &current)?;
	let first = current.record(0)?;
	let evidence = Evidence::read(&current, &first, auth.cut)?;
	evidence.verify_against(before);
	require_artifact_names(&current, &first, auth.cut, None)?;
	let catalog = restarted_catalog(&current)?;
	let history = catalog.history(&current.source);
	assert_eq!(
		history.len(),
		auth.cut.records(),
		"only a verified sidecar creates a visible record"
	);
	let expected_presence = match auth.cut {
		Cut::PayloadVerified => BackupPresence::NeverBackedUp,
		Cut::SidecarVerified => BackupPresence::Recorded,
	};
	assert_eq!(
		scan_guarded_backup_presence(
			&[(&current.source, &current.guard)],
			Some(&current.directory)
		),
		[expected_presence]
	);

	let mut retry = BackupCatalog::new(limit());
	for (record, health) in history {
		assert_eq!(record, &first);
		verify_export(&current, &catalog, record, health)?;
		retry.import(record.clone())?;
	}
	// Explicit new operation at the same fixed timestamp after observing the retained files.
	let mut storage =
		NativeStorage::guarded_default(current.source.path(), &current.guard, &current.directory)?;
	let second = current.record(1)?;
	let id = retry.create(&mut storage, &current.source, current.request())?;
	assert_eq!(&id, second.id(), "same-time retry preserves sequence zero");

	Evidence::read(&current, &first, auth.cut)?.verify_against(before);
	require_artifact_names(&current, &first, auth.cut, Some(&second))?;
	let fresh = restarted_catalog(&current)?;
	let history = fresh.history(&current.source);
	assert_eq!(history.len(), auth.cut.records() + 1);
	for (record, health) in history {
		assert!(
			record == &first || record == &second,
			"only the known records can reopen"
		);
		verify_export(&current, &fresh, record, health)?;
	}
	let after = open_fixture(root)?;
	after.verify_binding(auth);
	after.verify_source(initial);
	require_fixture_tree(root, &after)?;
	Ok(())
}

fn restarted_catalog(fixture: &Fixture) -> TestResult<NativeBackupCatalog> {
	let mut catalog = NativeBackupCatalog::new(limit());
	assert_eq!(
		catalog.load_guarded_default(
			&fixture.source,
			&fixture.guard,
			&fixture.directory,
			BackupVerification::Verify
		)?,
		0,
	);
	Ok(catalog)
}

fn verify_export(
	fixture: &Fixture,
	catalog: &NativeBackupCatalog,
	record: &BackupRecord,
	health: BackupHealth,
) -> TestResult {
	assert_eq!(health, BackupHealth::Verified);
	let bytes =
		catalog.read_verified_guarded_default(record, &fixture.guard, &fixture.directory)?;
	assert_eq!(bytes.bytes(), BANK);
	Ok(())
}

fn require_artifact_names(
	fixture: &Fixture,
	first: &BackupRecord,
	cut: Cut,
	second: Option<&BackupRecord>,
) -> TestResult {
	let mut expected = vec![
		first
			.id()
			.path()
			.file_name()
			.expect("payload leaf")
			.to_owned(),
	];
	if cut == Cut::SidecarVerified {
		expected.push(
			sidecar_path(first.id().path())
				.file_name()
				.expect("sidecar leaf")
				.to_owned(),
		);
	}
	if let Some(second) = second {
		expected.push(
			second
				.id()
				.path()
				.file_name()
				.expect("retry payload leaf")
				.to_owned(),
		);
		expected.push(
			sidecar_path(second.id().path())
				.file_name()
				.expect("retry sidecar leaf")
				.to_owned(),
		);
	}
	expected.sort_unstable();
	let mut names = fixture
		.directory
		.entries()?
		.take(expected.len() + 1)
		.collect::<Result<Vec<_>, _>>()?;
	names.sort_unstable();
	assert_eq!(
		names, expected,
		"exact managed entries include no pending siblings"
	);
	Ok(())
}

fn open_fixture(root: &Path) -> TestResult<Fixture> {
	Fixture::open(root, DirectoryScope::open_parent(root)?)
}

fn require_fixture_tree(root: &Path, fixture: &Fixture) -> TestResult {
	require_names(
		&fixture.root,
		root,
		&[
			OsStr::new(DATA_DIR),
			OsStr::new(SOURCE_DIR),
			OsStr::new(MARKER),
		],
	)?;
	let data = root.join(DATA_DIR);
	require_names(
		&DirectoryScope::open_parent(&data)?,
		&data,
		&[OsStr::new(APP_ID)],
	)?;
	let app = data.join(APP_ID);
	require_names(
		&DirectoryScope::open_parent(&app)?,
		&app,
		&[OsStr::new(BACKUPS_DIRECTORY)],
	)
}

fn require_names(scope: &DirectoryScope, parent: &Path, expected: &[&OsStr]) -> TestResult {
	let mut found = read_directory::entries(scope, parent)?
		.take(expected.len() + 1)
		.map(|entry| {
			entry.map(|entry| {
				entry
					.file_name()
					.expect("native directory entry leaf")
					.to_owned()
			})
		})
		.collect::<Result<Vec<OsString>, _>>()?;
	found.sort_unstable();
	let mut expected = expected
		.iter()
		.map(|name| name.to_os_string())
		.collect::<Vec<_>>();
	expected.sort_unstable();
	assert_eq!(found, expected, "exact owned fixture directory entries");
	Ok(())
}

fn stream_path(bank: &Path) -> PathBuf {
	let mut path = bank.as_os_str().to_owned();
	path.push(STREAM_SUFFIX);
	path.into()
}

fn read_fixture_stream(bank: &Path, expected: Identity) -> TestResult<Vec<u8>> {
	let file = OpenOptions::new()
		.read(true)
		.share_mode(FILE_SHARE_READ)
		.custom_flags(NO_REPARSE_OR_RECALL)
		.open(stream_path(bank))?;
	assert_eq!(
		Identity::read(&file)?,
		expected,
		"named stream object identity"
	);
	let mut bytes = Vec::new();
	file.take((STREAM.len() + 1) as u64)
		.read_to_end(&mut bytes)?;
	Ok(bytes)
}

fn reduced<T: Send>(action: impl FnOnce() -> TestResult<T> + Send) -> io::Result<T> {
	let mut result = None;
	with_reduced_token(|| {
		result = Some(action()?);
		Ok(())
	})?;
	result.ok_or_else(|| io::Error::other("backup pair actor omitted result"))
}
