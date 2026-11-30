#![cfg(windows)]

use std::{
	error::Error,
	fs::{self, OpenOptions},
	io,
	num::NonZeroUsize,
	os::windows::fs::OpenOptionsExt as _,
};

use starbank_fs::{
	BackupHealth, BackupPlacement, BackupVerification, NativeBackupCatalog, StorageError,
	WindowsDirectoryIdentity, WindowsFileIdentity, WindowsSourceReadGuard, backup_source,
	read_snapshot,
};
use windows_sys::Win32::{
	Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION},
	Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE},
};

const MAX_BYTES: usize = 4_096;
const ORIGINAL: &[u8] = b"<Bank version='1'/>\r\n";
const UPDATED: &[u8] = b"<Bank version='2'/>\r\n";
const SHARE_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

#[test]
fn retained_source_allows_adjacent_backup_and_blocks_mutations_until_drop()
-> Result<(), Box<dyn Error>> {
	let temp = tempfile::tempdir()?;
	let ancestor = temp.path().join("Ancestor");
	let parent = ancestor.join("Parent");
	fs::create_dir_all(&parent)?;
	let source_path = parent.join("Fixture.SC2Bank");
	fs::write(&source_path, ORIGINAL)?;
	let expected = WindowsFileIdentity::read(&source_path)?;
	let before = read_snapshot(&source_path, MAX_BYTES)?;
	let guard = WindowsSourceReadGuard::open(&source_path)?;
	assert_eq!(guard.identity(), expected);

	// Publication reopens the source and opens its parent for writing while guarded.
	let source = backup_source(&source_path)?;
	let mut catalog = NativeBackupCatalog::new(NonZeroUsize::new(MAX_BYTES).expect("test limit"));
	let backup = catalog.create_guarded_adjacent(&source, &guard)?;
	let (record, health) = catalog.get(&backup).expect("published backup record");
	assert_eq!(health, BackupHealth::Verified);
	assert_eq!(record.integrity().byte_length, ORIGINAL.len());
	assert_eq!(&record.integrity().sha256, before.fingerprint().sha256());
	assert_eq!(fs::read(backup.path())?, ORIGINAL);
	assert!(backup.path().with_extension("bak.json").is_file());
	let mut restarted = NativeBackupCatalog::new(NonZeroUsize::new(MAX_BYTES).expect("test limit"));
	assert_eq!(
		restarted.load(
			&source,
			BackupPlacement::Adjacent,
			BackupVerification::Verify
		)?,
		0
	);
	assert_eq!(restarted.history(&source).len(), 1);
	assert_eq!(
		restarted.get(&backup).expect("reopened backup").1,
		BackupHealth::Verified
	);

	let write_error = OpenOptions::new()
		.write(true)
		.share_mode(SHARE_ALL)
		.open(&source_path)
		.expect_err("guard must refuse a new data writer");
	assert_eq!(
		write_error.raw_os_error(),
		Some(ERROR_SHARING_VIOLATION.cast_signed())
	);
	let renamed_source = parent.join("Renamed.SC2Bank");
	let renamed_parent = ancestor.join("RenamedParent");
	let renamed_ancestor = temp.path().join("RenamedAncestor");
	for (from, to) in [
		(&source_path, &renamed_source),
		(&parent, &renamed_parent),
		(&ancestor, &renamed_ancestor),
	] {
		assert_mutation_denied(fs::rename(from, to).expect_err("guard must refuse rename"));
		assert!(!to.exists());
	}
	let after = read_snapshot(&source_path, MAX_BYTES)?;
	assert_eq!(after.fingerprint(), before.fingerprint());
	assert_eq!(after.bytes(), ORIGINAL);

	drop(guard);
	fs::write(&source_path, UPDATED)?;
	fs::rename(&source_path, &renamed_source)?;
	fs::rename(&parent, &renamed_parent)?;
	fs::rename(&ancestor, &renamed_ancestor)?;
	let final_source = renamed_ancestor.join("RenamedParent/Renamed.SC2Bank");
	assert_eq!(WindowsFileIdentity::read(&final_source)?, expected);
	assert_eq!(fs::read(final_source)?, UPDATED);
	Ok(())
}

#[test]
fn guard_refuses_a_source_with_an_existing_unnamed_stream_writer() -> Result<(), Box<dyn Error>> {
	let temp = tempfile::tempdir()?;
	let source = temp.path().join("Fixture.SC2Bank");
	fs::write(&source, ORIGINAL)?;
	let writer = OpenOptions::new()
		.write(true)
		.share_mode(SHARE_ALL)
		.open(&source)?;
	assert!(matches!(
		WindowsSourceReadGuard::open(&source),
		Err(StorageError::Io { source, .. })
			if source.raw_os_error() == Some(ERROR_SHARING_VIOLATION.cast_signed())
	));
	drop(writer);
	let guard = WindowsSourceReadGuard::open(&source)?;
	assert_eq!(WindowsFileIdentity::read(&source)?, guard.identity());
	assert_eq!(fs::read(source)?, ORIGINAL);
	Ok(())
}

#[test]
fn guard_identity_distinguishes_same_bytes_in_a_replacement_file() -> Result<(), Box<dyn Error>> {
	let temp = tempfile::tempdir()?;
	let source = temp.path().join("Fixture.SC2Bank");
	let retained = temp.path().join("Retained.SC2Bank");
	fs::write(&source, ORIGINAL)?;
	let guard = WindowsSourceReadGuard::open(&source)?;
	let original_identity = guard.identity();
	drop(guard);
	// Retaining the old file prevents file-ID reuse from obscuring replacement.
	fs::rename(&source, &retained)?;
	fs::write(&source, ORIGINAL)?;
	let replacement = WindowsSourceReadGuard::open(&source)?;
	assert_ne!(replacement.identity(), original_identity);
	assert_eq!(WindowsFileIdentity::read(&retained)?, original_identity);
	assert_eq!(fs::read(&source)?, fs::read(retained)?);
	Ok(())
}

#[test]
fn guarded_catalog_refuses_a_different_source_without_creating_artifacts()
-> Result<(), Box<dyn Error>> {
	let temp = tempfile::tempdir()?;
	let original = temp.path().join("Original.SC2Bank");
	let other = temp.path().join("Other.SC2Bank");
	fs::write(&original, ORIGINAL)?;
	fs::write(&other, ORIGINAL)?;
	let guard = WindowsSourceReadGuard::open(&original)?;
	let mut catalog = NativeBackupCatalog::new(NonZeroUsize::new(MAX_BYTES).expect("test limit"));
	let source = backup_source(&other)?;
	assert!(catalog.create_guarded_adjacent(&source, &guard).is_err());
	assert!(catalog.history(&source).is_empty());
	assert_eq!(fs::read_dir(temp.path())?.count(), 2);
	assert_eq!(fs::read(original)?, ORIGINAL);
	assert_eq!(fs::read(other)?, ORIGINAL);
	Ok(())
}

fn assert_mutation_denied(error: io::Error) {
	assert!(
		matches!(error.raw_os_error(), Some(code)
			if code == ERROR_ACCESS_DENIED.cast_signed()
				|| code == ERROR_SHARING_VIOLATION.cast_signed()),
		"expected Windows access/sharing denial, received {error:?}"
	);
}

#[test]
fn ancestor_identity_uses_the_retained_parent_intermediate_root_and_volume_root()
-> Result<(), Box<dyn Error>> {
	let temp = tempfile::tempdir()?;
	let root = temp.path().join("Authorized");
	let parent = root.join("Intermediate/Parent");
	fs::create_dir_all(&parent)?;
	let source = parent.join("Fixture.SC2Bank");
	fs::write(&source, ORIGINAL)?;
	let guard = WindowsSourceReadGuard::open(&source)?;
	let volume_root = root.ancestors().last().expect("absolute volume root");
	for path in [&parent, &root, volume_root] {
		assert_eq!(
			guard.ancestor_identity(path)?,
			WindowsDirectoryIdentity::read(path)?
		);
	}
	let dotted_root = root.join(".");
	assert_eq!(
		guard.ancestor_identity(&dotted_root)?,
		WindowsDirectoryIdentity::read(&root)?
	);
	let unrelated = temp.path().join("Unrelated");
	fs::create_dir(&unrelated)?;
	assert!(matches!(
		guard.ancestor_identity(&unrelated),
		Err(StorageError::Conflict)
	));
	assert_ne!(
		guard.ancestor_identity(&root)?,
		WindowsDirectoryIdentity::read(&unrelated)?
	);
	assert!(
		guard
			.ancestor_identity(std::path::Path::new("Authorized"))
			.is_err()
	);
	assert!(guard.ancestor_identity(&root.join("..")).is_err());
	assert_eq!(fs::read(source)?, ORIGINAL);
	Ok(())
}
