#![cfg(any(target_os = "macos", target_os = "linux", windows))]

use std::{collections::BTreeSet, error::Error, fs, io, num::NonZeroUsize};

use starbank_fs::{
	BackupPlacement, NativeBackupCatalog, NativeBackupError, backup_source, read_snapshot,
};

#[test]
fn verified_backup_read_rejects_payload_growth_as_metadata_mismatch() -> Result<(), Box<dyn Error>>
{
	const LIMIT: NonZeroUsize = NonZeroUsize::new(1_024).expect("positive fixture limit");
	const SAVED: &[u8] = b"<Bank version='1'/>\r\n";
	const GROWN: &[u8] = b"<Bank version='1'/>\r\n ";
	let temporary = tempfile::tempdir()?;
	let root = temporary.path().canonicalize()?;
	let bank = root.join("Scout.SC2Bank");
	fs::write(&bank, SAVED)?;
	let source = backup_source(&bank)?;
	let original = read_snapshot(source.path(), LIMIT.get())?;
	let placement = BackupPlacement::Adjacent;
	let mut catalog = NativeBackupCatalog::new(LIMIT);
	let id = catalog.create(&source, placement)?;
	let (record, _) = catalog.get(&id).expect("created backup record");
	assert_eq!(
		catalog.read_verified_backup(record, placement)?.bytes(),
		SAVED
	);
	let sidecar = id.path().with_extension("bak.json");
	let metadata = fs::read(&sidecar)?;
	fs::write(id.path(), GROWN)?;

	assert!(matches!(
		catalog.read_verified_backup(record, placement),
		Err(NativeBackupError::MetadataMismatch)
	));
	assert_eq!(
		read_snapshot(source.path(), LIMIT.get())?.fingerprint(),
		original.fingerprint()
	);
	assert_eq!(fs::read(id.path())?, GROWN);
	assert_eq!(fs::read(&sidecar)?, metadata);
	let files = fs::read_dir(&root)?
		.map(|entry| entry.map(|entry| entry.path()))
		.collect::<io::Result<BTreeSet<_>>>()?;
	assert_eq!(files, BTreeSet::from([bank, id.path().to_owned(), sidecar]));
	Ok(())
}
