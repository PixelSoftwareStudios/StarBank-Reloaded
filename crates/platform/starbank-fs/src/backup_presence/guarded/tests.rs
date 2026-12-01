use std::{error::Error, fs, num::NonZeroUsize};

use crate::{
	NativeBackupCatalog, WindowsSourceReadGuard, backup_source,
	windows::rename_qualification::{prepare_reduced_fixture, with_reduced_token},
};

use super::{BackupPresence, scan_guarded_adjacent_backup_presence, scan_with_limits};

const MAX_BYTES: usize = 4_096;
const BANK: &[u8] = b"<Bank/>";
const FIRST: &str = "First.SC2Bank";
const SECOND: &str = "Second.SC2Bank";
const EMPTY: &str = "Empty.SC2Bank";
const SUSPECT: &str = "Empty_invalid.sc2bank.bak.json";

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_guarded_bulk_presence_shares_budget_and_refuses_wrong_source()
-> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(move || {
		let paths = [FIRST, SECOND, EMPTY].map(|name| root.join(name));
		for path in &paths {
			fs::write(path, BANK)?;
		}
		let sources = paths
			.iter()
			.map(|path| backup_source(path))
			.collect::<Result<Vec<_>, _>>()?;
		let guards = paths
			.iter()
			.map(|path| WindowsSourceReadGuard::open(path))
			.collect::<Result<Vec<_>, _>>()?;
		let mut catalog =
			NativeBackupCatalog::new(NonZeroUsize::new(MAX_BYTES).expect("test bound"));
		for index in [0, 1] {
			catalog.create_guarded_adjacent(&sources[index], &guards[index])?;
		}
		let requested = [
			(&sources[0], &guards[0]),
			(&sources[1], &guards[1]),
			(&sources[2], &guards[2]),
			(&sources[0], &guards[0]),
		];
		let entries = fs::read_dir(&root)?.count();
		let expected = vec![
			BackupPresence::Recorded,
			BackupPresence::Recorded,
			BackupPresence::NeverBackedUp,
			BackupPresence::Recorded,
		];
		// Exactly one directory's entry allowance must cover every source and duplicate.
		// A second scan would exhaust the shared allowance and make Empty unknown.
		assert_eq!(scan_with_limits(&requested, entries, 2), expected);
		assert_eq!(scan_guarded_adjacent_backup_presence(&requested), expected);
		assert_eq!(
			scan_with_limits(&requested, 0, 2),
			vec![BackupPresence::Unknown; requested.len()]
		);
		let no_metadata = scan_with_limits(&requested, entries, 0);
		assert_eq!(no_metadata[0], BackupPresence::Unknown);
		assert_eq!(no_metadata[1], BackupPresence::Unknown);
		assert_eq!(no_metadata[2], BackupPresence::NeverBackedUp);
		assert_eq!(
			scan_guarded_adjacent_backup_presence(&[
				(&sources[0], &guards[1]),
				(&sources[1], &guards[1]),
			]),
			vec![BackupPresence::Unknown, BackupPresence::Recorded]
		);
		fs::write(root.join(SUSPECT), b"not metadata")?;
		let suspect = scan_guarded_adjacent_backup_presence(&requested);
		assert_eq!(suspect[0], BackupPresence::Recorded);
		assert_eq!(suspect[1], BackupPresence::Recorded);
		assert_eq!(suspect[2], BackupPresence::Unknown);
		for path in &paths {
			assert_eq!(fs::read(path)?, BANK);
		}
		eprintln!(
			"Guarded bulk presence: reduced-token adjacent records, one-parent shared budget, duplicate order, wrong-source refusal and conservative partial observations verified"
		);
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}
