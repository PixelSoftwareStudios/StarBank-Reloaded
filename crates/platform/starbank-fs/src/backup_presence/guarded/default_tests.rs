use std::{error::Error, fs, num::NonZeroUsize, os::windows::fs::OpenOptionsExt as _};

use crate::{
	NativeBackupCatalog, WindowsDefaultBackupDirectory, WindowsSourceReadGuard, backup_source,
	windows::rename_qualification::{prepare_reduced_fixture, with_reduced_token},
};

use super::{BackupPresence, scan_all_with_limits, scan_guarded_backup_presence};

const MAX_BYTES: usize = 4_096;
const BANK: &[u8] = b"<Bank/>";
const APP_ID: &str = "org.starbank-reloaded.status-fixture";

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_guarded_default_presence_shares_budget_without_payload_reads()
-> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(move || {
		let data = root.join("Data");
		let other = root.join("Collection");
		fs::create_dir(&data)?;
		fs::create_dir(&other)?;
		let directory = WindowsDefaultBackupDirectory::prepare(&data.join(APP_ID))?;
		// The default folder is also one admitted source's adjacent parent. A single
		// enumeration must find both its adjacent v1 and the other source's managed v2.
		let paths = [
			directory.path().join("Same.SC2Bank"),
			other.join("Same.SC2Bank"),
			other.join("Empty.SC2Bank"),
		];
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
		catalog.create_guarded_adjacent(&sources[0], &guards[0])?;
		let id = catalog.create_guarded_default(&sources[1], &guards[1], &directory)?;
		let sidecar = id.path().with_extension("bak.json");
		let metadata = fs::read(&sidecar)?;
		let payload = fs::OpenOptions::new()
			.read(true)
			.share_mode(0)
			.open(id.path())?;
		let requested = [
			(&sources[0], &guards[0]),
			(&sources[1], &guards[1]),
			(&sources[2], &guards[2]),
			(&sources[1], &guards[1]),
		];
		let expected = vec![
			BackupPresence::Recorded,
			BackupPresence::Recorded,
			BackupPresence::NeverBackedUp,
			BackupPresence::Recorded,
		];
		let entries = fs::read_dir(directory.path())?.count() + fs::read_dir(&other)?.count();
		assert_eq!(
			scan_all_with_limits(&requested, Some(&directory), entries, 2),
			expected
		);
		assert_eq!(
			scan_guarded_backup_presence(&requested, Some(&directory)),
			expected
		);
		assert_eq!(
			scan_all_with_limits(&requested, Some(&directory), 0, 2),
			vec![BackupPresence::Unknown; requested.len()]
		);
		let limited = scan_all_with_limits(&requested, Some(&directory), entries, 1);
		assert_eq!(
			(limited[0] == BackupPresence::Recorded) as usize
				+ (limited[1] == BackupPresence::Recorded) as usize,
			1,
			"one shared sidecar budget must not be reset per source"
		);
		assert_eq!(
			scan_guarded_backup_presence(&[(&sources[1], &guards[0])], Some(&directory)),
			vec![BackupPresence::Unknown]
		);
		drop(payload);
		fs::remove_file(id.path())?;
		assert_eq!(
			scan_guarded_backup_presence(&requested, Some(&directory)),
			expected,
			"Recorded is metadata presence, not payload availability or integrity"
		);
		fs::write(&sidecar, b"invalid record")?;
		let suspect = scan_guarded_backup_presence(&requested, Some(&directory));
		assert_eq!(suspect[0], BackupPresence::Recorded);
		assert_eq!(suspect[1], BackupPresence::Unknown);
		assert_eq!(suspect[3], BackupPresence::Unknown);
		assert_eq!(fs::read(&sidecar)?, b"invalid record");
		for path in &paths {
			assert_eq!(fs::read(path)?, BANK);
		}
		assert!(!metadata.is_empty());
		eprintln!(
			"Guarded default presence: reduced token, one merged adjacent/default enumeration, same basenames, shared entry/sidecar budgets, wrong guard refusal and no payload read verified"
		);
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}
