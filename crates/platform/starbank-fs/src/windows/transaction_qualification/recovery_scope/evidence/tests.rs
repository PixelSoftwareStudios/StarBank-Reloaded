//! Owned NTFS evidence publications plus pure descriptor and outcome controls.

use std::{
	collections::BTreeSet,
	error::Error,
	ffi::{OsStr, OsString},
	fs,
	path::{Path, PathBuf},
};

use windows_sys::Win32::Storage::FileSystem::READ_CONTROL;

use super::{
	Artifact, AttemptId, CopyBinding, DESCRIPTOR_LIMIT, EvidenceFailure, FailureCause, Stage,
	open_sealed, seal, verified_receipt,
};
use crate::{
	FileSnapshot, Fingerprint, StorageError,
	windows::{
		DIRECTORY_ACCESS, DirectoryScope, Identity,
		create::WRITABLE_PARENT_ACCESS,
		default_backup_directory::{BACKUPS_DIRECTORY, open_relative_handle},
		read_snapshot,
		rename_qualification::{prepare_reduced_fixture, with_reduced_token},
		stage_security::PrivateStageSecurity,
		terminal_name,
	},
};

use super::super::{RECOVERY_DIRECTORY, RecoveryScope};

const SOURCE_DIR: &str = "Source";
const BANK: &str = "Bank É.SC2Bank";
const BANK_BYTES: &[u8] = b"<Bank version='1'/>\0\xff";
const PREPARED: &[u8] = b"candidate binary bytes\0\xa5";
const OCCUPANT: &[u8] = b"independently owned collision fixture";
const BACKUP: &str = "ManualBackup.fixture";
const MAX_BYTES: usize = 4096;
const LIST_LIMIT: usize = 32;

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_recovery_evidence_seals_and_reopens_exact_copies() -> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(|| {
		let fixture = Fixture::new(&root)?;
		let scope = fixture.scope()?;
		let opening = &fixture.opening;
		let sealed = seal(&scope, &fixture.source, opening, b"", MAX_BYTES)
			.expect("exclusive opening, empty prepared and descriptor verified");
		let attempt = sealed.descriptor.attempt;
		assert_eq!(attempts(&scope)?, [attempt]);
		assert_eq!(names(&scope)?, attempt_names(attempt));
		let doc = scope.read_snapshot(
			OsStr::new(&attempt.leaf(Artifact::Descriptor)),
			DESCRIPTOR_LIMIT,
		)?;
		assert_eq!(doc.fingerprint(), &sealed.document);
		let opening_copy =
			scope.read_snapshot(OsStr::new(&attempt.leaf(Artifact::Opening)), MAX_BYTES)?;
		assert_eq!(opening_copy.bytes(), BANK_BYTES);
		assert_eq!(
			CopyBinding::from_fingerprint(opening_copy.fingerprint()),
			sealed.descriptor.opening
		);
		assert_ne!(
			opening_copy.fingerprint().windows.file.identity,
			opening.fingerprint().windows.file.identity
		);
		let prepared = scope.read_snapshot(OsStr::new(&attempt.leaf(Artifact::Prepared)), 0)?;
		assert!(prepared.bytes().is_empty());
		assert_eq!(
			CopyBinding::from_fingerprint(prepared.fingerprint()),
			sealed.descriptor.prepared
		);
		drop(scope);
		let scope = fixture.scope()?;
		let reopened = open_sealed(
			&scope,
			&fixture.source,
			opening.fingerprint(),
			attempt,
			MAX_BYTES,
		)
		.expect("fresh held grant must verify the sealed attempt");
		assert_eq!(reopened, sealed);
		assert_binding_refusals(&fixture, &scope, attempt)?;
		fixture.require_unchanged()?;

		// A separately owned writer changes the source after the evidence observations.
		// Discovery accepts the original witness without opening or reverting the live file.
		fs::write(&fixture.bank, PREPARED)?;
		let updated = read_snapshot(&fixture.bank, MAX_BYTES)?;
		assert_ne!(updated.fingerprint(), opening.fingerprint());
		assert_eq!(
			open_sealed(
				&scope,
				&fixture.source,
				opening.fingerprint(),
				attempt,
				MAX_BYTES
			)
			.expect("explicit original witness still verifies both independent copies"),
			sealed
		);
		assert_conflict(
			open_sealed(
				&scope,
				&fixture.source,
				updated.fingerprint(),
				attempt,
				MAX_BYTES,
			),
			Stage::Verify(Artifact::Descriptor),
		);
		assert_eq!(
			read_snapshot(&fixture.bank, MAX_BYTES)?.fingerprint(),
			updated.fingerprint()
		);
		fixture.require_backup_unchanged()?;
		eprintln!(
			"NTFS sealed evidence: exact original and empty candidate, fresh full-ID/digest readback, wrong witnesses refused, no source or Backups writes"
		);
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_recovery_evidence_refuses_collisions_and_unverified_copies()
-> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(|| {
		let fixture = Fixture::new(&root)?;
		let scope = fixture.scope()?;
		assert_collisions(&fixture, &scope)?;
		assert_admission_and_descriptor_refusals(&fixture, &scope)?;
		assert_copy_refusals(&fixture, &scope)?;
		fixture.require_unchanged()?;
		eprintln!(
			"NTFS sealed evidence refusals: all three real collisions, no descriptor for prefixes, caps, malformed/foreign descriptors, missing/private-profile and changed copy controls"
		);
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

fn assert_binding_refusals(
	fixture: &Fixture,
	scope: &RecoveryScope,
	attempt: AttemptId,
) -> Result<(), Box<dyn Error>> {
	let fp = fixture.opening.fingerprint();
	let backups = DirectoryScope::open_parent(fixture.backup.parent().expect("backup parent"))?;
	assert_conflict(
		open_sealed(scope, &backups, fp, attempt, MAX_BYTES),
		Stage::Admission,
	);
	let opening = &fixture.source;
	let mut wrong_name = fp.clone();
	wrong_name.windows.name = OsString::from("Bank é.SC2Bank");
	let mut wrong_file = fp.clone();
	wrong_file.windows.file.identity.file_id[15] ^= 0x80;
	let mut wrong_stamp = fp.clone();
	wrong_stamp.windows.file.changed ^= 1;
	for witness in [wrong_name, wrong_file, wrong_stamp] {
		assert_conflict(
			open_sealed(scope, opening, &witness, attempt, MAX_BYTES),
			Stage::Verify(Artifact::Descriptor),
		);
	}
	Ok(())
}

fn assert_conflict(result: Result<super::SealedEvidence, EvidenceFailure>, expected: Stage) {
	let failure = result.expect_err("changed or wrong binding must not seal");
	assert_eq!(failure.stage, expected);
	assert!(
		matches!(failure.cause, FailureCause::Storage(StorageError::Conflict)),
		"{failure:?}"
	);
}

fn seed(scope: &RecoveryScope, leaf: &str, bytes: &[u8]) -> Result<Fingerprint, StorageError> {
	let receipt = verified_receipt(
		scope.create_new(OsStr::new(leaf), bytes, bytes.len()),
		Stage::Admission,
	)
	.expect("owned private fixture creates exactly once");
	let snapshot = scope.read_snapshot(OsStr::new(leaf), bytes.len())?;
	assert_eq!(snapshot.fingerprint(), receipt.fingerprint());
	assert_eq!(snapshot.bytes(), bytes);
	Ok(snapshot.fingerprint().clone())
}

fn attempts(scope: &RecoveryScope) -> Result<Vec<AttemptId>, StorageError> {
	Ok(names(scope)?
		.iter()
		.filter_map(|name| AttemptId::from_descriptor_leaf(OsStr::new(name)))
		.collect())
}

fn names(scope: &RecoveryScope) -> Result<BTreeSet<String>, StorageError> {
	let candidates = scope
		.entries()?
		.take(LIST_LIMIT)
		.collect::<Result<Vec<_>, _>>()?;
	assert!(candidates.len() < LIST_LIMIT);
	scope.validate()?;
	Ok(candidates
		.into_iter()
		.map(|name| name.into_string().expect("known fixture leaves"))
		.collect())
}

fn attempt_names(attempt: AttemptId) -> BTreeSet<String> {
	[Artifact::Opening, Artifact::Prepared, Artifact::Descriptor]
		.map(|role| attempt.leaf(role))
		.into()
}

struct Fixture {
	source: DirectoryScope,
	bank: PathBuf,
	opening: FileSnapshot,
	scratch: PathBuf,
	backup: PathBuf,
	backup_before: FileSnapshot,
}

impl Fixture {
	fn new(root: &Path) -> Result<Self, Box<dyn Error>> {
		let source = root.join(SOURCE_DIR);
		fs::create_dir(&source)?;
		let bank = source.join(BANK);
		fs::write(&bank, BANK_BYTES)?;
		let opening = read_snapshot(&bank, MAX_BYTES)?;
		let source = DirectoryScope::open_parent(&source)?;
		let scratch = root.join("OwnedScratch");
		fs::create_dir(&scratch)?;
		seed_private_directory(&scratch)?;
		let backups = scratch.join(BACKUPS_DIRECTORY);
		fs::create_dir(&backups)?;
		let backup = backups.join(BACKUP);
		fs::write(&backup, OCCUPANT)?;
		let backup_before = read_snapshot(&backup, MAX_BYTES)?;
		Ok(Self {
			source,
			bank,
			opening,
			scratch,
			backup,
			backup_before,
		})
	}

	fn scope(&self) -> Result<RecoveryScope, StorageError> {
		RecoveryScope::open_existing(&self.scratch, &self.source)
	}

	fn require_unchanged(&self) -> Result<(), Box<dyn Error>> {
		assert_eq!(
			read_snapshot(&self.bank, MAX_BYTES)?.fingerprint(),
			self.opening.fingerprint()
		);
		assert_only_child(&self.bank, BANK)?;
		self.require_backup_unchanged()
	}

	fn require_backup_unchanged(&self) -> Result<(), Box<dyn Error>> {
		assert_eq!(
			read_snapshot(&self.backup, MAX_BYTES)?.fingerprint(),
			self.backup_before.fingerprint()
		);
		assert_only_child(&self.backup, BACKUP)
	}
}

fn assert_only_child(path: &Path, child: &str) -> Result<(), Box<dyn Error>> {
	let names = fs::read_dir(path.parent().expect("fixture parent"))?
		.take(2)
		.map(|entry| entry.map(|entry| entry.file_name()))
		.collect::<Result<Vec<_>, _>>()?;
	assert_eq!(names, [OsString::from(child)]);
	Ok(())
}

fn seed_private_directory(scratch: &Path) -> Result<(), StorageError> {
	let scope = DirectoryScope::open_parent(scratch)?;
	let parent = scope._ancestors.last().ok_or(StorageError::Conflict)?;
	let writable = open_relative_handle(parent, terminal_name(scratch)?, WRITABLE_PARENT_ACCESS)?;
	if Identity::read(&writable)? != scope.identity {
		return Err(StorageError::Conflict);
	}
	let security = PrivateStageSecurity::current()?;
	let child = security.create_directory(
		&writable,
		OsStr::new(RECOVERY_DIRECTORY),
		DIRECTORY_ACCESS | READ_CONTROL,
	)?;
	security.verify(&child)
}

mod pure;
mod refusals;

use self::refusals::{
	assert_admission_and_descriptor_refusals, assert_collisions, assert_copy_refusals,
};
