//! Paired default-catalog qualification on owned ordinary local NTFS only.
//!
//! Acceptance: actual private payload+sidecar publication, distinct create IDs,
//! fresh-grant restart loading and reviewed byte export preserve live bank and ADS.
//! Closed storage policies reject wrong sources, physical adjacency, raw escapes,
//! replacement and read-mode writes before effects. Health profiles live separately.
//! No overwrite/restore activation, forced clock, interruption, flush-fault or race proof.

mod health;

use std::{
	collections::BTreeMap,
	error::Error,
	ffi::OsString,
	fs, io,
	num::NonZeroUsize,
	os::windows::ffi::{OsStrExt as _, OsStringExt as _},
	path::{Path, PathBuf},
};

use starbank_backup::{
	BackupHealth, BackupPlacement, BackupRecord, BackupRequest, BackupStorage, BankSource,
	CommitState, RecordFailure, StorageIntent,
};

use super::NativeStorage;
use crate::{
	BackupVerification, CommitOutcome, FileSnapshot, NativeBackupCatalog, StorageError,
	WindowsDefaultBackupDirectory, WindowsSourceReadGuard,
	backup_metadata::sidecar_path,
	backup_source, read_snapshot,
	windows::rename_qualification::{prepare_reduced_fixture, with_reduced_token},
};

const MAX_BYTES: usize = 4_096;
const APP_ID: &str = "org.starbank.catalog.synthetic";
const BACKUPS_DIRECTORY: &str = "Backups";
const BANK_NAME: &str = "Fixture.SC2Bank";
const BANK: &[u8] = b"<Bank><!-- owned guarded-default fixture --></Bank>\r\n";
const ADS: &[u8] = b"retained owned named stream";
const REFUSED: &[u8] = b"must never publish";

struct Fixture {
	source: BankSource,
	guard: WindowsSourceReadGuard,
	directory: WindowsDefaultBackupDirectory,
	before: FileSnapshot,
	stream: PathBuf,
	host: PathBuf,
}

impl Fixture {
	fn new(root: &Path) -> Result<Self, Box<dyn Error>> {
		let source_parent = root.join("CurrentSource");
		fs::create_dir(&source_parent)?;
		let path = source_parent.join(BANK_NAME);
		fs::write(&path, BANK)?;
		let stream = source_parent.join(format!("{BANK_NAME}:FixtureStream:$DATA"));
		fs::write(&stream, ADS)?;
		let before = read_snapshot(&path, MAX_BYTES)?;
		let source = backup_source(&path)?;
		let guard = WindowsSourceReadGuard::open_expected(&path, before.fingerprint())?;
		let host = root.join("AppDataRoot").join(APP_ID);
		// Ordinary inherited directories allow later readable-but-nonprivate controls.
		fs::create_dir_all(host.join(BACKUPS_DIRECTORY))?;
		let directory = WindowsDefaultBackupDirectory::prepare(&host)?;
		Ok(Self {
			source,
			guard,
			directory,
			before,
			stream,
			host,
		})
	}

	fn unchanged(&self) -> Result<(), Box<dyn Error>> {
		assert_eq!(
			read_snapshot(self.source.path(), MAX_BYTES)?.fingerprint(),
			self.before.fingerprint()
		);
		assert_eq!(fs::read(&self.stream)?, ADS);
		self.directory.validate()?;
		Ok(())
	}
}

fn catalog() -> NativeBackupCatalog {
	NativeBackupCatalog::new(NonZeroUsize::new(MAX_BYTES).expect("fixture read/write bound"))
}

fn private_file(
	directory: &WindowsDefaultBackupDirectory,
	path: &Path,
	bytes: &[u8],
) -> Result<(), Box<dyn Error>> {
	let leaf = path.file_name().expect("fixture direct child");
	let CommitOutcome::CommittedVerified(receipt) = directory.create_new(leaf, bytes, bytes.len())
	else {
		return Err(io::Error::other("owned private fixture publication was not verified").into());
	};
	let snapshot = directory.read_snapshot(leaf, bytes.len())?;
	assert_eq!(snapshot.bytes(), bytes);
	assert_eq!(snapshot.fingerprint(), receipt.fingerprint());
	Ok(())
}

fn contents(directory: &Path) -> io::Result<BTreeMap<OsString, Vec<u8>>> {
	fs::read_dir(directory)?
		.map(|entry| {
			let entry = entry?;
			Ok((entry.file_name(), fs::read(entry.path())?))
		})
		.collect()
}

#[test]
#[ignore = "requires verified reduced-token execution on native local NTFS"]
fn local_ntfs_default_catalog_pairs_restart_and_export_preserve_source()
-> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(|| {
		let fixture = Fixture::new(&root)?;
		let mut first_catalog = catalog();
		let first = first_catalog.create_guarded_default(
			&fixture.source,
			&fixture.guard,
			&fixture.directory,
		)?;
		let reviewed = first_catalog.get(&first).expect("published pair").0.clone();
		assert_eq!(
			first_catalog.get(&first).expect("published pair").1,
			BackupHealth::Verified
		);
		let payload = fixture
			.directory
			.read_snapshot(first.path().file_name().expect("payload"), MAX_BYTES)?;
		assert_eq!(payload.bytes(), BANK);
		assert_eq!(*payload.fingerprint().sha256(), reviewed.integrity().sha256);
		let sidecar = sidecar_path(first.path());
		let metadata = fixture
			.directory
			.read_snapshot(sidecar.file_name().expect("sidecar"), MAX_BYTES)?;
		let second = first_catalog.create_guarded_default(
			&fixture.source,
			&fixture.guard,
			&fixture.directory,
		)?;
		assert_ne!(
			first, second,
			"actual creates always use distinct exclusive names"
		);
		assert_eq!(first_catalog.history(&fixture.source).len(), 2);
		assert_eq!(contents(fixture.directory.path())?.len(), 4);
		assert_eq!(
			contents(fixture.source.path().parent().expect("source parent"))?.len(),
			1,
			"no adjacent pair"
		);
		let directory_identity = fixture.directory.identity();
		let source = fixture.source.clone();
		let expected = fixture.before.fingerprint().clone();
		let host = fixture.host.clone();
		let stream = fixture.stream.clone();
		fixture.unchanged()?;
		drop(first_catalog);
		drop(fixture);
		let directory = WindowsDefaultBackupDirectory::open_existing(&host)?
			.expect("restart existing directory");
		assert_eq!(directory.identity(), directory_identity);
		let guard = WindowsSourceReadGuard::open_expected(source.path(), &expected)?;
		let mut recorded = catalog();
		assert_eq!(
			recorded.load_guarded_default(
				&source,
				&guard,
				&directory,
				BackupVerification::Recorded
			)?,
			0
		);
		assert_eq!(recorded.history(&source).len(), 2);
		assert!(
			recorded
				.history(&source)
				.iter()
				.all(|(_, health)| *health == BackupHealth::Unverified)
		);
		let mut restarted = catalog();
		assert_eq!(
			restarted.load_guarded_default(
				&source,
				&guard,
				&directory,
				BackupVerification::Verify
			)?,
			0
		);
		assert_eq!(restarted.history(&source).len(), 2);
		assert!(
			restarted
				.history(&source)
				.iter()
				.all(|(_, health)| *health == BackupHealth::Verified)
		);
		let selected = restarted.get(&first).expect("restarted pair").0;
		assert_eq!(selected, &reviewed);
		let exported = restarted.read_verified_guarded_default(selected, &guard, &directory)?;
		assert_eq!(exported.bytes(), BANK);
		assert_eq!(exported.fingerprint(), payload.fingerprint());
		assert_eq!(
			directory
				.read_snapshot(sidecar.file_name().expect("sidecar"), MAX_BYTES)?
				.fingerprint(),
			metadata.fingerprint()
		);
		assert_eq!(
			read_snapshot(source.path(), MAX_BYTES)?.fingerprint(),
			&expected
		);
		assert_eq!(fs::read(stream)?, ADS);
		eprintln!(
			"Default guarded catalog actual pairs, restart grants, Recorded/Verify loading and reviewed byte export preserve source+ADS; no adjacent outputs"
		);
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

#[test]
#[ignore = "requires verified reduced-token execution on native local NTFS"]
fn local_ntfs_default_catalog_closed_storage_refusals_have_no_effects() -> Result<(), Box<dyn Error>>
{
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(|| {
		let fixture = Fixture::new(&root)?;
		let mut catalog = catalog();
		let id =
			catalog.create_guarded_default(&fixture.source, &fixture.guard, &fixture.directory)?;
		let record = catalog.get(&id).expect("published record").0.clone();
		let other = root.join("Other.SC2Bank");
		fs::write(&other, BANK)?;
		let other_before = read_snapshot(&other, MAX_BYTES)?;
		let other_source = backup_source(&other)?;
		let other_guard = WindowsSourceReadGuard::open(&other)?;
		assert!(matches!(
			NativeStorage::guarded_default(&other, &fixture.guard, &fixture.directory),
			Err(StorageError::Conflict)
		));
		assert!(matches!(
			NativeStorage::guarded_default(fixture.source.path(), &other_guard, &fixture.directory),
			Err(StorageError::Conflict)
		));
		let adjacent = fixture.directory.path().join("Adjacent.SC2Bank");
		private_file(&fixture.directory, &adjacent, BANK)?;
		// Open the source under a different case spelling: lexical parents differ,
		// but retained native parent ID still equals the supplied directory grant.
		let alias_units: Vec<_> = fixture
			.directory
			.path()
			.as_os_str()
			.encode_wide()
			.map(|unit| {
				u8::try_from(unit).map_or(unit, |byte| u16::from(byte.to_ascii_lowercase()))
			})
			.collect();
		let alias_parent = OsString::from_wide(&alias_units);
		let adjacent_alias = PathBuf::from(alias_parent).join("Adjacent.SC2Bank");
		assert_ne!(
			adjacent_alias.parent().map(Path::as_os_str),
			adjacent.parent().map(Path::as_os_str)
		);
		let adjacent_guard = WindowsSourceReadGuard::open(&adjacent_alias)?;
		assert_eq!(
			adjacent_guard
				.ancestor_identity(adjacent_alias.parent().expect("aliased source parent"))?,
			fixture.directory.identity()
		);
		assert!(matches!(
			NativeStorage::guarded_default(&adjacent_alias, &adjacent_guard, &fixture.directory),
			Err(StorageError::Conflict)
		));
		let other_base = root.join("OtherAppDataRoot");
		fs::create_dir(&other_base)?;
		let other_directory = WindowsDefaultBackupDirectory::prepare(&other_base.join(APP_ID))?;
		assert!(matches!(
			catalog.read_verified_guarded_default(&record, &fixture.guard, &other_directory),
			Err(crate::NativeBackupError::MetadataMismatch)
		));
		let other_storage = NativeStorage::read_guarded_default(
			fixture.source.path(),
			&fixture.guard,
			&other_directory,
		)?;
		assert!(matches!(
			other_storage.read_file(id.path(), MAX_BYTES),
			Err(StorageError::Conflict)
		));
		assert!(contents(other_directory.path())?.is_empty());
		let before = contents(fixture.directory.path())?;
		let source_before = contents(fixture.source.path().parent().expect("source parent"))?;
		let mut storage = NativeStorage::guarded_default(
			fixture.source.path(),
			&fixture.guard,
			&fixture.directory,
		)?;
		assert!(
			matches!(
				storage.commit(id.path(), REFUSED, StorageIntent::CreateNew, MAX_BYTES),
				CommitState::AlreadyExists
			),
			"occupied private payload classifies collision without replacing it"
		);
		let mut raw_escape = fixture.directory.path().as_os_str().to_owned();
		raw_escape.push(r"\..\Refused.fixture");
		let mut raw_dot = fixture.directory.path().as_os_str().to_owned();
		raw_dot.push(r"\.\Refused.fixture");
		for path in [
			&other,
			fixture.source.path(),
			Path::new(&raw_escape),
			Path::new(&raw_dot),
		] {
			if path != fixture.source.path() {
				assert!(storage.read_file(path, MAX_BYTES).is_err());
			}
			assert!(matches!(
				storage.commit(path, REFUSED, StorageIntent::CreateNew, MAX_BYTES),
				CommitState::Rejected(StorageError::Conflict)
			));
		}
		assert_eq!(
			storage.read_file(fixture.source.path(), MAX_BYTES)?.bytes(),
			BANK
		);
		assert!(matches!(
			storage.commit(
				id.path(),
				REFUSED,
				StorageIntent::ReplaceExpected(fixture.before.fingerprint()),
				MAX_BYTES
			),
			CommitState::Rejected(StorageError::Conflict)
		));
		let forged = BackupRecord::from_metadata(
			other_source,
			BackupRequest {
				timestamp: record.timestamp(),
				placement: BackupPlacement::Managed(fixture.directory.path()),
			},
			record.sequence(),
			record.reason(),
			record.integrity(),
		)?;
		assert!(matches!(
			storage.record_backup(&forged),
			Err(RecordFailure::Rejected(StorageError::Conflict))
		));
		let mut readonly = NativeStorage::read_guarded_default(
			fixture.source.path(),
			&fixture.guard,
			&fixture.directory,
		)?;
		assert!(matches!(
			readonly.read_file(fixture.source.path(), MAX_BYTES),
			Err(StorageError::Conflict)
		));
		for intent in [
			StorageIntent::CreateNew,
			StorageIntent::ReplaceExpected(fixture.before.fingerprint()),
		] {
			assert!(matches!(
				readonly.commit(
					&fixture.directory.path().join("Refused.fixture"),
					REFUSED,
					intent,
					MAX_BYTES
				),
				CommitState::Rejected(StorageError::Conflict)
			));
		}
		assert!(matches!(
			readonly.record_backup(&record),
			Err(RecordFailure::Rejected(StorageError::Conflict))
		));
		assert_eq!(contents(fixture.directory.path())?, before);
		assert_eq!(
			contents(fixture.source.path().parent().expect("source parent"))?,
			source_before
		);
		assert!(contents(other_directory.path())?.is_empty());
		assert!(!fixture.host.join("Refused.fixture").try_exists()?);
		assert_eq!(
			read_snapshot(&other, MAX_BYTES)?.fingerprint(),
			other_before.fingerprint()
		);
		fixture.unchanged()?;
		eprintln!(
			"Default storage wrong-source guards, physical case-alias adjacency, raw escapes, forged record, replacement and read-only writes refused without effects"
		);
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}
