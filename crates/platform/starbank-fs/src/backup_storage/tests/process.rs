//! Actual process interruption around the native backup payload/sidecar boundary.

use std::{error::Error, fs, num::NonZeroUsize, os::unix::fs::PermissionsExt, path::Path};

use rustix::fs::{self as native, XattrFlags};
use starbank_backup::{
	BackupCatalog, BackupHealth, BackupIntegrity, BackupPlacement, BackupReason, BackupRecord,
	BackupRequest, BankSource, CommitState, Overwrite, OverwriteBackup,
};

use crate::{
	BackupDirectory, BackupVerification, NativeBackupCatalog, backup_metadata::sidecar_path,
	backup_source, read_snapshot,
};

use super::super::NativeStorage;

mod worker;

use worker::{Checkpoint, PausedWorker};

const ORIGINAL: &[u8] = b"<Bank version='1'/>";
const EDITED: &[u8] = b"<Bank version='2'/>";
const BANK_NAME: &str = "CrashFixture.SC2Bank";
const MANAGED_NAME: &str = "Managed";
const LIMIT: usize = 4096;
const TIMESTAMP: &str = "20261130_120000";
const XATTR: &str = "com.starbank.backup-crash-test";
const XATTR_BYTES: &[u8] = b"original backup fixture metadata";

fn limit() -> NonZeroUsize {
	NonZeroUsize::new(LIMIT).expect("fixture limit is positive")
}

fn request(directory: &Path) -> BackupRequest<'_> {
	BackupRequest {
		timestamp: TIMESTAMP.parse().expect("fixture timestamp is valid"),
		placement: BackupPlacement::Managed(directory),
	}
}

fn record(source: &BankSource, directory: &Path, sequence: u16) -> BackupRecord {
	BackupRecord::from_metadata(
		source.clone(),
		request(directory),
		sequence,
		BackupReason::BeforeOverwrite,
		BackupIntegrity::measure(ORIGINAL),
	)
	.expect("fixture backup record is valid")
}

fn restarted_catalog(
	source: &BankSource,
	directory: &BackupDirectory,
) -> Result<NativeBackupCatalog, Box<dyn Error>> {
	let mut catalog = NativeBackupCatalog::new(limit());
	catalog.set_managed_directory(Some(directory.clone()));
	assert_eq!(
		catalog.load(
			source,
			BackupPlacement::Managed(directory.path()),
			BackupVerification::Verify,
		)?,
		0,
		"restart found no malformed sidecar"
	);
	Ok(catalog)
}

fn assert_no_pending(directory: &Path) -> std::io::Result<()> {
	for entry in fs::read_dir(directory)? {
		let name = entry?.file_name();
		assert!(
			!name.to_string_lossy().starts_with(".starbank-pending-"),
			"backup publication left no pending sibling: {name:?}"
		);
	}
	Ok(())
}

fn assert_xattr(path: &Path) -> std::io::Result<()> {
	let mut bytes = [0; XATTR_BYTES.len()];
	let length = native::getxattr(path, XATTR, bytes.as_mut_slice())?;
	assert_eq!(&bytes[..length], XATTR_BYTES, "fixture xattr survives");
	Ok(())
}

#[test]
fn process_death_during_backup_publication_preserves_live_bank_and_unique_retry()
-> Result<(), Box<dyn Error>> {
	for checkpoint in [Checkpoint::PayloadVerified, Checkpoint::SidecarVerified] {
		let sandbox = tempfile::Builder::new()
			.prefix(worker::ROOT_PREFIX)
			.tempdir()?;
		let root = sandbox.path().canonicalize()?;
		let target = root.join(BANK_NAME);
		fs::write(&target, ORIGINAL)?;
		fs::set_permissions(&target, fs::Permissions::from_mode(0o640))?;
		native::setxattr(&target, XATTR, XATTR_BYTES, XattrFlags::empty())?;
		let before = read_snapshot(&target, LIMIT)?;
		let managed = root.join(MANAGED_NAME);
		fs::create_dir(&managed)?;
		let grant = BackupDirectory::capture(&managed)?;
		let source = backup_source(&target)?;
		let first = record(&source, &managed, 0);
		let first_sidecar = sidecar_path(first.id().path());
		let mut child = PausedWorker::start(&root, checkpoint)?;

		assert_eq!(fs::read(first.id().path())?, ORIGINAL);
		let saved_sidecar = match checkpoint {
			Checkpoint::PayloadVerified => {
				assert!(!first_sidecar.exists(), "payload cut precedes sidecar");
				None
			}
			Checkpoint::SidecarVerified => Some(fs::read(&first_sidecar)?),
		};
		child.kill()?;
		let after = read_snapshot(&target, LIMIT)?;
		assert_eq!(
			after.fingerprint(),
			before.fingerprint(),
			"at {checkpoint:?}"
		);
		assert_eq!(after.bytes(), ORIGINAL, "at {checkpoint:?}");
		assert_xattr(&target)?;
		assert_no_pending(&root)?;
		assert_no_pending(&managed)?;

		let restarted = restarted_catalog(&source, &grant)?;
		let history = restarted.history(&source);
		let recorded = usize::from(checkpoint == Checkpoint::SidecarVerified);
		assert_eq!(history.len(), recorded, "at {checkpoint:?}");
		for (loaded, health) in &history {
			assert_eq!(*loaded, &first);
			assert_eq!(*health, BackupHealth::Verified);
		}

		// A restarted session uses the same timestamp and actual exclusive native writes.
		let mut retry = BackupCatalog::new(limit());
		for (loaded, _) in history {
			retry.import(loaded.clone())?;
		}
		let effect = retry.overwrite(
			&mut NativeStorage::new(Some(&grant)),
			&source,
			Overwrite {
				expected: before.fingerprint(),
				bytes: EDITED,
				backup: OverwriteBackup::FirstInSession(request(&managed)),
			},
		)?;
		assert_eq!(
			effect.backup.as_ref(),
			Some(record(&source, &managed, 1).id()),
			"retry preserves the prior payload even without a sidecar"
		);
		let CommitState::Verified(receipt) = effect.commit else {
			panic!(
				"retry did not verify at {checkpoint:?}: {:?}",
				effect.commit
			);
		};
		assert_eq!(fs::read(&target)?, EDITED);
		assert_eq!(fs::metadata(&target)?.permissions().mode() & 0o777, 0o640);
		assert_xattr(&target)?;
		assert_eq!(
			fs::read(
				receipt
					.recovery()
					.expect("exchange retains original")
					.path()
			)?,
			ORIGINAL
		);
		assert_eq!(fs::read(first.id().path())?, ORIGINAL);
		match saved_sidecar {
			Some(bytes) => assert_eq!(fs::read(&first_sidecar)?, bytes),
			None => assert!(
				!first_sidecar.exists(),
				"retry leaves orphan evidence intact"
			),
		}
		let final_catalog = restarted_catalog(&source, &grant)?;
		let final_history = final_catalog.history(&source);
		assert_eq!(final_history.len(), recorded + 1);
		for (loaded, health) in final_history {
			assert_eq!(health, BackupHealth::Verified);
			assert_eq!(fs::read(loaded.id().path())?, ORIGINAL);
		}
	}
	Ok(())
}
