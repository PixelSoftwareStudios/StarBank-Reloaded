//! Exercise actual opened identity checks without changing the process DOS namespace.

use std::{error::Error, fs};

use super::{WindowsSourceReadGuard, commit_guarded_adjacent, read_guarded_snapshot};
use crate::{CommitOutcome, StorageError};

const CONTENTS: &[u8] = b"<Bank version='1'/>";
const MAX_BYTES: usize = 4_096;

#[test]
fn guarded_reader_rejects_another_opened_file_before_the_zero_byte_limit()
-> Result<(), Box<dyn Error>> {
	let temp = tempfile::tempdir()?;
	let original = temp.path().join("Original.SC2Bank");
	let other = temp.path().join("Other.SC2Bank");
	fs::write(&original, CONTENTS)?;
	fs::write(&other, CONTENTS)?;
	let guard = WindowsSourceReadGuard::open(&original)?;
	assert!(matches!(
		read_guarded_snapshot(&other, 0, &guard),
		Err(StorageError::Conflict)
	));
	assert!(matches!(
		read_guarded_snapshot(&original, 0, &guard),
		Err(StorageError::TooLarge { max_bytes: 0 })
	));
	assert_eq!(fs::read(original)?, CONTENTS);
	assert_eq!(fs::read(other)?, CONTENTS);
	Ok(())
}

#[test]
fn guarded_payload_and_sidecar_refuse_another_actual_parent_before_staging()
-> Result<(), Box<dyn Error>> {
	let temp = tempfile::tempdir()?;
	let authorized = temp.path().join("Authorized");
	let other = temp.path().join("Other");
	fs::create_dir(&authorized)?;
	fs::create_dir(&other)?;
	let original = authorized.join("Fixture.SC2Bank");
	fs::write(&original, CONTENTS)?;
	let guard = WindowsSourceReadGuard::open(&original)?;
	for name in [
		"Fixture_20261130_120000.sc2bank.bak",
		"Fixture_20261130_120000.sc2bank.bak.json",
	] {
		assert!(matches!(
			commit_guarded_adjacent(&other.join(name), CONTENTS, MAX_BYTES, &guard),
			CommitOutcome::RejectedUnchanged(StorageError::Conflict)
		));
		assert_eq!(fs::read_dir(&other)?.count(), 0);
		assert_eq!(fs::read_dir(&authorized)?.count(), 1);
		assert_eq!(fs::read(&original)?, CONTENTS);
	}
	Ok(())
}
