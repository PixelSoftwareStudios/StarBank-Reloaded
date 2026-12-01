use std::{error::Error, fs};

use starbank_fs::{WindowsDirectoryIdentity, WindowsSourceReadGuard, read_snapshot};

use super::*;
use crate::inventory::ScanMode;

const BANK: &[u8] = b"<Bank version='1'/>\r\n";
const SNAPSHOT_LIMIT: usize = 4096;

#[test]
#[ignore = "requires a native Windows runner with an ordinary local NTFS temporary directory"]
fn local_ntfs_held_inventory_root_refuses_replacement() -> Result<(), Box<dyn Error>> {
	let fixture = tempfile::tempdir()?;
	let path = fixture.path().canonicalize()?;
	let root = path.join("Collection");
	let displaced = path.join("Original collection");
	let parent = root.join("Banks");
	let leaf = "Fixture.SC2Bank";
	let source = parent.join(leaf);
	let external = path.join("Explicit.SC2Bank");
	fs::create_dir_all(&parent)?;
	fs::write(&source, BANK)?;
	fs::write(&external, BANK)?;

	let service = InventoryService::default();
	service
		.scan_with_roots(ScanMode::Manual(root.clone()), &[])
		.expect("publish the actual inventory");
	let expected = read_snapshot(&source, SNAPSHOT_LIMIT)?;
	let selected = WindowsSourceReadGuard::open_expected(&source, expected.fingerprint())?;
	let original_file = selected.identity();
	let original_parent = selected.ancestor_identity(&parent)?;
	let original_root = selected.ancestor_identity(&root)?;
	let explicit = read_snapshot(&external, SNAPSHOT_LIMIT)?;
	let explicit_guard = WindowsSourceReadGuard::open_expected(&external, explicit.fingerprint())?;
	{
		let state = service.state.lock().unwrap();
		assert_eq!(
			state.banks.len(),
			1,
			"fixture publishes one current authority"
		);
		assert_eq!(state.banks.values().next().unwrap().path(), source);
	}
	assert_eq!(
		service.validate_held_bank_source(&source, &selected),
		Ok(())
	);
	assert_eq!(
		service.validate_held_bank_source(&external, &explicit_guard),
		Ok(())
	);

	let active = service
		.start_scan(ScanMode::Refresh)
		.expect("active scan lease");
	assert_eq!(
		service.validate_held_bank_source(&source, &selected),
		Err(InventoryError::Busy)
	);
	assert_eq!(
		service.validate_held_bank_source(&external, &explicit_guard),
		Err(InventoryError::Busy)
	);
	drop(active);
	assert_eq!(
		service.validate_held_bank_source(&source, &selected),
		Ok(())
	);
	drop(selected);

	fs::rename(&root, &displaced)?;
	fs::create_dir(&root)?;
	// Move the bank's actual parent into the replacement root. Changing only the
	// root identity leaves the bank's full observation and immediate parent intact.
	fs::rename(displaced.join("Banks"), &parent)?;
	assert_eq!(WindowsDirectoryIdentity::read(&displaced)?, original_root);
	let held = WindowsSourceReadGuard::open_expected(&source, expected.fingerprint())?;
	assert_eq!(held.identity(), original_file);
	assert_eq!(held.ancestor_identity(&parent)?, original_parent);
	assert_ne!(held.ancestor_identity(&root)?, original_root);
	assert_eq!(
		service.validate_held_bank_source(&source, &held),
		Err(InventoryError::StaleBank)
	);
	assert_eq!(
		service.validate_held_bank_source(&external, &explicit_guard),
		Ok(())
	);
	assert_eq!(
		read_snapshot(&source, SNAPSHOT_LIMIT)?.fingerprint(),
		expected.fingerprint()
	);
	assert_eq!(
		read_snapshot(&external, SNAPSHOT_LIMIT)?.fingerprint(),
		explicit.fingerprint()
	);
	assert_eq!(fs::read(&source)?, BANK);
	assert_eq!(fs::read(&external)?, BANK);
	assert_eq!(fs::read_dir(&parent)?.count(), 1);
	Ok(())
}
