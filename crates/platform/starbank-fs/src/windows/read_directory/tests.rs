use std::{
	collections::BTreeSet,
	error::Error,
	ffi::OsString,
	fs, io,
	num::NonZeroUsize,
	os::windows::ffi::OsStrExt as _,
	path::{Path, PathBuf},
};

use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};

use crate::windows::rename_qualification::{prepare_reduced_fixture, with_reduced_token};
use crate::{NativeBackupCatalog, WindowsSourceReadGuard, backup_source, read_snapshot};

use super::{PAGE_BYTES, StorageError, records};

const BANK_NAME: &str = "FixtureÉ𐀀.SC2Bank";
const BANK: &[u8] = b"<Bank version='1'/>\r\n";
const NAMED_DATA: &[u8] = b"retained synthetic stream";
const MAX_BYTES: usize = 4096;
const FILLER_COUNT: usize = 50;
const FILLER_NAME_UNITS: usize = 100;

#[test]
#[ignore = "requires a reduced Windows token and a disposable local NTFS directory"]
fn local_ntfs_guarded_adjacent_directory_reads() -> Result<(), Box<dyn Error>> {
	let temporary = tempfile::TempDir::new()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(move || qualify(&root))?;
	temporary.close()?;
	Ok(())
}

fn qualify(root: &Path) -> Result<(), Box<dyn Error>> {
	let parent = root.join("Adjacent");
	let other = root.join("Unrelated");
	fs::create_dir(&parent)?;
	fs::create_dir(&other)?;
	let source = parent.join(BANK_NAME);
	let unrelated = other.join(BANK_NAME);
	fs::write(&source, BANK)?;
	fs::write(&unrelated, BANK)?;
	let mut stream_name = OsString::from(BANK_NAME);
	stream_name.push(":fixture");
	let stream_path = parent.join(stream_name);
	fs::write(&stream_path, NAMED_DATA)?;
	let expected = read_snapshot(&source, MAX_BYTES)?;
	let guard = WindowsSourceReadGuard::open_expected(&source, expected.fingerprint())?;

	let mut catalog = NativeBackupCatalog::new(NonZeroUsize::new(MAX_BYTES).unwrap());
	let created = catalog.create_guarded_adjacent(&backup_source(&source)?, &guard)?;
	let backup = created.path();
	let sidecar = backup.with_extension("bak.json");
	let sidecar_bytes = fs::read(&sidecar)?;
	let mut wanted = BTreeSet::from([source.clone(), backup.to_owned(), sidecar.clone()]);
	for index in 0..FILLER_COUNT {
		let leaf = format!("{index:02}É{}", "x".repeat(FILLER_NAME_UNITS));
		let entry = parent.join(leaf);
		fs::write(&entry, [])?;
		assert!(wanted.insert(entry));
	}
	let minimum_name_bytes: usize = wanted
		.iter()
		.map(|path| {
			records::NAME_OFFSET
				+ path.file_name().unwrap().encode_wide().count() * size_of::<u16>()
		})
		.sum();
	assert!(
		minimum_name_bytes > PAGE_BYTES as usize,
		"fixture requires at least two native pages"
	);

	let mut first = guard.adjacent_entries(&source)?;
	let mut second = guard.adjacent_entries(&source)?;
	let first_head = first.next().transpose()?.expect("nonempty directory");
	let second_head = second.next().transpose()?.expect("nonempty directory");
	assert_eq!(first_head, second_head);
	check_listing(first_head, &mut first, &wanted)?;
	check_listing(second_head, &mut second, &wanted)?;
	let restarted = guard
		.adjacent_entries(&source)?
		.collect::<Result<Vec<_>, _>>()?;
	assert_eq!(restarted.len(), wanted.len());
	assert_eq!(restarted.into_iter().collect::<BTreeSet<_>>(), wanted);

	assert_eq!(
		guard
			.read_adjacent_snapshot(&source, backup, MAX_BYTES)?
			.bytes(),
		BANK
	);
	assert_eq!(
		guard
			.read_adjacent_snapshot(&source, &sidecar, MAX_BYTES)?
			.bytes(),
		sidecar_bytes
	);
	assert!(matches!(
		guard.read_adjacent_snapshot(&source, backup, 0),
		Err(StorageError::TooLarge { max_bytes: 0 })
	));
	assert!(matches!(
		guard.adjacent_entries(&unrelated),
		Err(StorageError::Conflict)
	));
	assert!(matches!(
		guard.read_adjacent_snapshot(&source, &unrelated, 0),
		Err(StorageError::Conflict)
	));
	assert!(matches!(
		guard.read_adjacent_snapshot(&source, &source, 0),
		Err(StorageError::Conflict)
	));

	let renamed = root.join("Moved");
	let error = fs::rename(&parent, &renamed).expect_err("guard must refuse a parent rename");
	assert!(
		error.kind() == io::ErrorKind::PermissionDenied
			|| matches!(error.raw_os_error(), Some(code) if code == ERROR_ACCESS_DENIED.cast_signed()
				|| code == ERROR_SHARING_VIOLATION.cast_signed()),
		"{error}",
	);
	assert!(!renamed.exists());
	assert_eq!(
		read_snapshot(&source, MAX_BYTES)?.fingerprint(),
		expected.fingerprint()
	);
	assert_eq!(fs::read(&source)?, BANK);
	assert_eq!(fs::read(&stream_path)?, NAMED_DATA);
	assert_eq!(fs::read(backup)?, BANK);
	assert_eq!(fs::read(&sidecar)?, sidecar_bytes);

	drop(first);
	drop(second);
	drop(guard);
	let retained = parent.join("Retained.SC2Bank");
	fs::rename(&source, &retained)?;
	fs::write(&source, BANK)?;
	assert!(matches!(
		WindowsSourceReadGuard::open_expected(&source, expected.fingerprint()),
		Err(StorageError::Conflict)
	));
	assert_eq!(fs::read(&retained)?, BANK);
	eprintln!(
		"NTFS retained directory: two interleaved multi-page readers and a fresh third reader matched {} names; exact guarded reads and rename refusal passed",
		wanted.len()
	);
	Ok(())
}

fn check_listing(
	first: PathBuf,
	entries: &mut impl Iterator<Item = Result<PathBuf, StorageError>>,
	expected: &BTreeSet<PathBuf>,
) -> Result<(), StorageError> {
	let mut actual = vec![first];
	actual.extend(entries.collect::<Result<Vec<_>, _>>()?);
	assert!(entries.next().is_none(), "the enumeration stays exhausted");
	assert_eq!(actual.len(), expected.len());
	assert_eq!(&actual.into_iter().collect::<BTreeSet<_>>(), expected);
	Ok(())
}
