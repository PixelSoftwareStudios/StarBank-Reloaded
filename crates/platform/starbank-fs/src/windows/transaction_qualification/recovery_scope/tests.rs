//! Native acceptance under the ordinary reduced token on owned scratch NTFS.

use std::{
	collections::BTreeSet,
	error::Error,
	ffi::{OsStr, OsString},
	fs, io,
	path::Path,
};
use windows_sys::Win32::Storage::FileSystem::READ_CONTROL;

use super::{RECOVERY_DIRECTORY, RecoveryScope};
use crate::{
	CommitOutcome, CommitReceipt, StorageError,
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

const OWNED_BANK: &str = "Source.SC2Bank";
const EXISTING_BACKUP: &str = "ManualBackup.fixture";
const BANK_BYTES: &[u8] = b"<Bank version='1'/>";
const BACKUP_BYTES: &[u8] = b"retained ordinary backup evidence";
const PAYLOAD: &str = "Opening.fixture";
const EMPTY: &str = "Empty.fixture";
const UNADMITTED: &str = "Ordinary É.fixture";
const UNADMITTED_BYTES: &[u8] = b"readable but outside the private file profile";
const LINK_SOURCE: &str = "LinkSource.fixture";
const LINK_ALIAS: &str = "LinkAlias.fixture";
const DIRECTORY_CHILD: &str = "Directory.fixture";
const MAX_BYTES: usize = 32 * 1024;
// Long enough for more than one rebound read and a final partial chunk.
const PAYLOAD_LEN: usize = 16 * 1024 + 17;
const FIXTURE_NAME_LIMIT: usize = 12;

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_recovery_scope_exclusively_verifies_private_files() -> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(|| {
		let source_path = root.join("Source");
		fs::create_dir(&source_path)?;
		let bank = source_path.join(OWNED_BANK);
		fs::write(&bank, BANK_BYTES)?;
		let opening = read_snapshot(&bank, MAX_BYTES)?;
		let source = DirectoryScope::open_parent(&source_path)?;
		let scratch = root.join("OwnedScratch");
		fs::create_dir(&scratch)?;
		let backups = scratch.join(BACKUPS_DIRECTORY);
		fs::create_dir(&backups)?;
		let backup = backups.join(EXISTING_BACKUP);
		fs::write(&backup, BACKUP_BYTES)?;
		let backup_before = read_snapshot(&backup, MAX_BYTES)?;
		let backup_identity = DirectoryScope::open_parent(&backups)?.identity;
		let recovery = scratch.join(RECOVERY_DIRECTORY);
		let scratch_before = names(&scratch)?;
		assert!(matches!(
			RecoveryScope::open_existing(&scratch, &source),
			Err(error) if error.kind() == io::ErrorKind::NotFound
		));
		assert_eq!(names(&scratch)?, scratch_before);
		assert!(matches!(
			RecoveryScope::open_existing(Path::new("RelativeScratch"), &source),
			Err(StorageError::UnsafePath(_))
		));

		// An ordinary readable directory at the expected name is not a private grant.
		fs::create_dir(&recovery)?;
		let inherited_id = DirectoryScope::open_parent(&recovery)?.identity;
		assert!(matches!(
			RecoveryScope::open_existing(&scratch, &source),
			Err(StorageError::UnsafeMetadata(_))
		));
		assert_eq!(
			DirectoryScope::open_parent(&recovery)?.identity,
			inherited_id
		);
		assert!(names(&recovery)?.is_empty());
		fs::remove_dir(&recovery)?;
		fs::write(&recovery, UNADMITTED_BYTES)?;
		assert!(RecoveryScope::open_existing(&scratch, &source).is_err());
		assert_eq!(fs::read(&recovery)?, UNADMITTED_BYTES);
		fs::remove_file(&recovery)?;
		let recovery_id = seed_private_recovery(&scratch)?;
		let source_alias = DirectoryScope::open_parent(&scratch.join("recovery"))?;
		assert_eq!(source_alias.identity, recovery_id);
		assert!(matches!(
			RecoveryScope::open_existing(&scratch, &source_alias),
			Err(StorageError::Conflict)
		));
		drop(source_alias);

		let scope = RecoveryScope::open_existing(&scratch, &source)?;
		scope.require_source_parent(&source)?;
		let wrong_source = DirectoryScope::open_parent(&backups)?;
		assert!(matches!(
			scope.require_source_parent(&wrong_source),
			Err(StorageError::Conflict)
		));
		drop(wrong_source);
		assert_eq!(scope.directory.identity, recovery_id);
		let payload: Vec<_> = (0..=u8::MAX).cycle().take(PAYLOAD_LEN).collect();
		let payload_receipt = created(scope.create_new(OsStr::new(PAYLOAD), &payload, MAX_BYTES))?;
		let empty_receipt = created(scope.create_new(OsStr::new(EMPTY), b"", 0))?;
		assert_private_file(&scope, PAYLOAD, &payload, &payload_receipt, MAX_BYTES)?;
		assert_private_file(&scope, EMPTY, b"", &empty_receipt, 0)?;
		refuse_invalid_files(&scope, &recovery, &payload, &payload_receipt)?;

		let expected_entries = BTreeSet::from([
			OsString::from(PAYLOAD),
			OsString::from(EMPTY),
			OsString::from(UNADMITTED),
			OsString::from(DIRECTORY_CHILD),
			OsString::from(LINK_SOURCE),
			OsString::from(LINK_ALIAS),
		]);
		let listed = scope
			.entries()?
			.take(FIXTURE_NAME_LIMIT)
			.collect::<Result<BTreeSet<_>, _>>()?;
		assert_eq!(listed, expected_entries);
		assert!(scope.entries()?.next().transpose()?.is_some());
		scope.validate()?;
		assert!(fs::rename(&recovery, scratch.join("MovedRecovery")).is_err());
		drop(scope);

		let reopened = RecoveryScope::open_existing(&scratch, &source)?;
		assert_eq!(reopened.directory.identity, recovery_id);
		assert_private_file(&reopened, PAYLOAD, &payload, &payload_receipt, MAX_BYTES)?;
		assert_private_file(&reopened, EMPTY, b"", &empty_receipt, 0)?;
		assert_eq!(
			read_snapshot(&bank, MAX_BYTES)?.fingerprint(),
			opening.fingerprint()
		);
		assert_eq!(
			names(&source_path)?,
			BTreeSet::from([OsString::from(OWNED_BANK)])
		);
		assert_eq!(
			read_snapshot(&backup, MAX_BYTES)?.fingerprint(),
			backup_before.fingerprint()
		);
		assert_eq!(
			DirectoryScope::open_parent(&backups)?.identity,
			backup_identity
		);
		assert_eq!(
			names(&backups)?,
			BTreeSet::from([OsString::from(EXISTING_BACKUP)])
		);
		assert_eq!(
			names(&scratch)?,
			BTreeSet::from([
				OsString::from(BACKUPS_DIRECTORY),
				OsString::from(RECOVERY_DIRECTORY),
			])
		);
		eprintln!(
			"Recovery scope: exact private receipts on fresh reopen, source alias and invalid files refused, raw candidates listed, source and Backups unchanged"
		);
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

fn refuse_invalid_files(
	scope: &RecoveryScope,
	recovery: &Path,
	payload: &[u8],
	payload_receipt: &CommitReceipt,
) -> Result<(), Box<dyn Error>> {
	assert!(matches!(
		scope.read_snapshot(OsStr::new(PAYLOAD), PAYLOAD_LEN - 1),
		Err(StorageError::TooLarge { .. })
	));
	assert!(matches!(
		scope.create_new(OsStr::new("TooLarge.fixture"), payload, PAYLOAD_LEN - 1),
		CommitOutcome::RejectedUnchanged(StorageError::TooLarge { .. })
	));
	assert!(matches!(
		scope.read_snapshot(OsStr::new("Missing.fixture"), MAX_BYTES),
		Err(error) if error.kind() == io::ErrorKind::NotFound
	));
	for leaf in [PAYLOAD, "opening.fixture"] {
		assert!(matches!(
			scope.create_new(OsStr::new(leaf), BACKUP_BYTES, MAX_BYTES),
			CommitOutcome::RejectedUnchanged(error) if error.kind() == io::ErrorKind::AlreadyExists
		));
		assert_private_file(scope, PAYLOAD, payload, payload_receipt, MAX_BYTES)?;
	}
	for invalid in [
		r"..\Backups\ManualBackup.fixture",
		"Opening.fixture:extra",
		"COM0",
	] {
		let leaf = OsStr::new(invalid);
		assert!(matches!(
			scope.read_snapshot(leaf, MAX_BYTES),
			Err(StorageError::UnsafePath(_))
		));
		assert!(matches!(
			scope.create_new(leaf, BACKUP_BYTES, MAX_BYTES),
			CommitOutcome::RejectedUnchanged(StorageError::UnsafePath(_))
		));
	}
	let ordinary = recovery.join(UNADMITTED);
	fs::write(&ordinary, UNADMITTED_BYTES)?;
	assert_eq!(fs::read(&ordinary)?, UNADMITTED_BYTES);
	assert!(matches!(
		scope.read_snapshot(OsStr::new(UNADMITTED), 0),
		Err(StorageError::UnsafeMetadata(_))
	));
	fs::create_dir(recovery.join(DIRECTORY_CHILD))?;
	assert!(scope.read_snapshot(OsStr::new(DIRECTORY_CHILD), 0).is_err());
	created(scope.create_new(OsStr::new(LINK_SOURCE), BANK_BYTES, MAX_BYTES))?;
	fs::hard_link(recovery.join(LINK_SOURCE), recovery.join(LINK_ALIAS))?;
	for name in [LINK_SOURCE, LINK_ALIAS] {
		assert!(matches!(
			scope.read_snapshot(OsStr::new(name), 0),
			Err(StorageError::UnsafePath(_))
		));
		assert_eq!(fs::read(recovery.join(name))?, BANK_BYTES);
	}
	Ok(())
}

#[test]
#[ignore = "requires native NTFS and existing symlink setup permission on the test host"]
fn local_ntfs_recovery_scope_refuses_directory_reparse() -> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	let redirect = root.join("RedirectScratch");
	fs::create_dir(&redirect)?;
	let link = redirect.join(RECOVERY_DIRECTORY);
	let owned = root.join("OwnedScratch");
	let target = owned.join(RECOVERY_DIRECTORY);
	let source_path = root.join("Source");
	let mut seeded = None;
	with_reduced_token(|| {
		fs::create_dir(&source_path)?;
		fs::create_dir(&owned)?;
		let target_id = seed_private_recovery(&owned)?;
		let source = DirectoryScope::open_parent(&source_path)?;
		let scope = RecoveryScope::open_existing(&owned, &source)?;
		let receipt = created(scope.create_new(OsStr::new(PAYLOAD), BANK_BYTES, MAX_BYTES))?;
		assert_private_file(&scope, PAYLOAD, BANK_BYTES, &receipt, MAX_BYTES)?;
		seeded = Some((target_id, receipt));
		Ok(())
	})?;
	let (target_id, receipt) = seeded.expect("private destination seeded and read back");
	// Only owned fixture setup uses the supervisor's existing symlink authority.
	// The grants and the native file observations always use the reduced token.
	std::os::windows::fs::symlink_dir(&target, &link)?;
	let checked = with_reduced_token(|| {
		let source = DirectoryScope::open_parent(&source_path)?;
		assert!(RecoveryScope::open_existing(&redirect, &source).is_err());
		let scope = RecoveryScope::open_existing(&owned, &source)?;
		assert_eq!(scope.directory.identity, target_id);
		assert_private_file(&scope, PAYLOAD, BANK_BYTES, &receipt, MAX_BYTES)?;
		assert_eq!(names(&target)?, BTreeSet::from([OsString::from(PAYLOAD)]));
		Ok(())
	});
	fs::remove_dir(&link)?;
	checked?;
	temporary.close()?;
	Ok(())
}

fn assert_private_file(
	scope: &RecoveryScope,
	name: &str,
	expected: &[u8],
	receipt: &CommitReceipt,
	max_bytes: usize,
) -> Result<(), StorageError> {
	let snapshot = scope.read_snapshot(OsStr::new(name), max_bytes)?;
	assert_eq!(snapshot.bytes(), expected);
	assert_eq!(snapshot.fingerprint(), receipt.fingerprint());
	Ok(())
}

fn created(outcome: CommitOutcome) -> io::Result<CommitReceipt> {
	match outcome {
		CommitOutcome::CommittedVerified(receipt) => Ok(receipt),
		other => Err(io::Error::other(format!(
			"expected verified fixture create: {other:?}"
		))),
	}
}

fn seed_private_recovery(scratch: &Path) -> Result<Identity, StorageError> {
	let scope = DirectoryScope::open_parent(scratch)?;
	let parent = scope._ancestors.last().ok_or(StorageError::Conflict)?;
	let writable = open_relative_handle(parent, terminal_name(scratch)?, WRITABLE_PARENT_ACCESS)?;
	if Identity::read(&writable)? != scope.identity {
		return Err(StorageError::Conflict);
	}
	let security = PrivateStageSecurity::current()?;
	let private = security.create_directory(
		&writable,
		OsStr::new(RECOVERY_DIRECTORY),
		DIRECTORY_ACCESS | READ_CONTROL,
	)?;
	security.verify(&private)?;
	Identity::read(&private)
}

fn names(path: &Path) -> io::Result<BTreeSet<OsString>> {
	fs::read_dir(path)?
		.take(FIXTURE_NAME_LIMIT)
		.map(|entry| entry.map(|entry| entry.file_name()))
		.collect()
}
