#![cfg(windows)]
//! Exercises reachable dynamic TxF code in its own test executable.

#[path = "../verification/windows-transaction-loader/gateway.rs"]
mod gateway;

use std::{
	error::Error,
	ffi::OsStr,
	fs::OpenOptions,
	io::{self, Read, Write},
	os::windows::fs::OpenOptionsExt as _,
};

use starbank_fs::read_snapshot;
use windows_sys::Win32::Storage::FileSystem::{
	FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

use gateway::{HeldVolumePath, TxApi};

const FIXTURE_NAME: &str = "Dynamic.Loader.SC2Bank";
const FIXTURE_BYTES: &[u8] = b"<Bank version='1'/>\r\n";
const MAX_BANK_BYTES: usize = 4_096;

#[test]
#[ignore = "requires native Windows and an ordinary local NTFS temporary directory"]
fn local_ntfs_dynamic_transaction_exports_preserve_untouched_fixture() -> Result<(), Box<dyn Error>>
{
	let api = TxApi::load()?;
	let directory = tempfile::tempdir()?;
	let target = directory.path().join(FIXTURE_NAME);
	{
		let mut file = OpenOptions::new()
			.create_new(true)
			.write(true)
			.open(&target)?;
		file.write_all(FIXTURE_BYTES)?;
		file.sync_all()?;
	}
	let opening = read_snapshot(&target, MAX_BANK_BYTES)?;
	assert_eq!(opening.bytes(), FIXTURE_BYTES);

	let observation = {
		// This owned test directory has no external actors. The read bridge keeps
		// the leaf from deletion while allowing the checked writer's open for write.
		let bridge = OpenOptions::new()
			.read(true)
			.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
			.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
			.open(&target)?;
		let path = HeldVolumePath::from_fixture(&bridge, OsStr::new(FIXTURE_NAME))?;
		let transaction = api.begin()?;
		// Keep the outcome until the owned writer is closed and rollback is confirmed.
		let observation = transaction.with_open_existing(&path, require_opening_bytes);
		transaction.rollback()?;
		observation
	};
	let after = read_snapshot(&target, MAX_BANK_BYTES)?;
	assert_eq!(
		after.bytes(),
		opening.bytes(),
		"rollback changed source bytes"
	);
	assert_eq!(
		after.fingerprint(),
		opening.fingerprint(),
		"fresh strict read after rollback differs"
	);
	observation?;

	// Exercises the fourth export without attaching any file to this transaction.
	api.begin()?.commit()?;
	let final_snapshot = read_snapshot(&target, MAX_BANK_BYTES)?;
	assert_eq!(final_snapshot.bytes(), opening.bytes());
	assert_eq!(final_snapshot.fingerprint(), opening.fingerprint());
	let mut entries = directory.path().read_dir()?;
	assert_eq!(
		entries.next().transpose()?.map(|entry| entry.path()),
		Some(target)
	);
	assert!(
		entries.next().is_none(),
		"unexpected loader fixture artifact"
	);
	drop(entries);
	drop(api);
	directory.close()?;
	Ok(())
}

fn require_opening_bytes(reader: &mut dyn Read) -> io::Result<()> {
	let mut expected = [0; FIXTURE_BYTES.len()];
	reader.read_exact(&mut expected)?;
	if expected != FIXTURE_BYTES || reader.read(&mut [0])? != 0 {
		return Err(io::Error::new(
			io::ErrorKind::InvalidData,
			"checked TxF writer did not read exactly the fixture bytes",
		));
	}
	Ok(())
}
