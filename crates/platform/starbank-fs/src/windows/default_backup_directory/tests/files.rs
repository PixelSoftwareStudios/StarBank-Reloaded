//! Scoped private-file acceptance on synthetic ordinary local NTFS only.
//!
//! Acceptance: create/read verified private payload, sidecar-style and empty bytes;
//! refuse occupied case aliases and byte limits without changing prior evidence.
//! Reject unsafe leaves, readable inherited security, non-files, hard links and
//! reparses without escaping the retained directory. Listing returns raw candidates,
//! supports independent cursors and leaves total-entry bounds to the caller.
//! No foreign-owner privilege setup, live rebound-race injection, SACL or power-loss claim.

use super::{
	BACKUPS_DIRECTORY, WindowsDefaultBackupDirectory, host_path, prepare_reduced_fixture,
	with_reduced_token,
};
use crate::{
	CommitIntent, CommitOutcome, CommitReceipt, StorageError, WindowsFileIdentity, commit,
	read_snapshot,
};
use std::{
	collections::BTreeSet,
	error::Error,
	ffi::{OsStr, OsString},
	fs, io,
	os::windows::ffi::{OsStrExt as _, OsStringExt as _},
};

const MAX_BYTES: usize = 64 * 1024;
const LARGE_BYTES: usize = 32 * 1024 + 17;
const PAYLOAD: &str = "Payload.sc2bank.bak";
const PAYLOAD_ALIAS: &str = "payload.SC2BANK.BAK";
const SIDECAR: &str = "Payload.sc2bank.bak.json";
const SIDECAR_BYTES: &[u8] = br#"{"fixture":true,"kind":"sidecar-style opaque bytes"}"#;
const OUTSIDE_BYTES: &[u8] = b"unchanged owned fixture outside the grant";
const OUTSIDE_REDIRECT: &str = "OutsideRedirect.fixture";
const INSIDE_REDIRECT: &str = "InsideRedirect.fixture";
const FILLER_COUNT: usize = 50;
const FILLER_NAME_UNITS: usize = 100;
const CALLER_ENTRY_BUDGET: usize = 3;
// The native directory reader uses bounded 8 KiB pages. Name bytes alone exceed one.
const DIRECTORY_PAGE_BYTES: usize = 8 * 1024;

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_default_backup_private_files_verify_limits_and_collisions()
-> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(|| {
		let host = host_path(&root, "ScopedFilesAppDataRoot")?;
		let grant = WindowsDefaultBackupDirectory::prepare(&host)?;
		let outside = root.join("Outside.fixture");
		fs::write(&outside, OUTSIDE_BYTES)?;
		let outside_before = read_snapshot(&outside, MAX_BYTES)?;
		let payload: Vec<_> = (0..=u8::MAX).cycle().take(LARGE_BYTES).collect();
		let receipt = created(grant.create_new(OsStr::new(PAYLOAD), &payload, MAX_BYTES))?;
		let snapshot = grant.read_snapshot(OsStr::new(PAYLOAD), MAX_BYTES)?;
		assert_eq!(snapshot.bytes(), payload);
		assert_eq!(snapshot.fingerprint(), receipt.fingerprint());
		let identity = WindowsFileIdentity::read(&grant.path().join(PAYLOAD))?;
		let receipt = created(grant.create_new(OsStr::new(SIDECAR), SIDECAR_BYTES, MAX_BYTES))?;
		let sidecar = grant.read_snapshot(OsStr::new(SIDECAR), MAX_BYTES)?;
		assert_eq!(sidecar.bytes(), SIDECAR_BYTES);
		assert_eq!(sidecar.fingerprint(), receipt.fingerprint());
		let empty = OsStr::new("Empty.fixture");
		let receipt = created(grant.create_new(empty, b"", 0))?;
		let observed = grant.read_snapshot(empty, 0)?;
		assert!(observed.bytes().is_empty());
		assert_eq!(observed.fingerprint(), receipt.fingerprint());
		let before = entries(&grant)?;
		assert!(matches!(
			grant.read_snapshot(OsStr::new(PAYLOAD), LARGE_BYTES - 1),
			Err(StorageError::TooLarge { .. })
		));
		assert!(matches!(
			grant.create_new(OsStr::new("TooLarge.fixture"), &payload, LARGE_BYTES - 1),
			CommitOutcome::RejectedUnchanged(StorageError::TooLarge { .. })
		));
		assert_eq!(
			grant
				.read_snapshot(OsStr::new("Missing.fixture"), MAX_BYTES)
				.expect_err("missing direct leaf")
				.kind(),
			io::ErrorKind::NotFound
		);
		for leaf in [PAYLOAD, PAYLOAD_ALIAS] {
			let CommitOutcome::RejectedUnchanged(error) =
				grant.create_new(OsStr::new(leaf), b"must never overwrite", MAX_BYTES)
			else {
				panic!("occupied private leaf must reject unchanged");
			};
			assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
			assert_eq!(
				grant
					.read_snapshot(OsStr::new(PAYLOAD), MAX_BYTES)?
					.fingerprint(),
				snapshot.fingerprint()
			);
			assert_eq!(
				WindowsFileIdentity::read(&grant.path().join(PAYLOAD))?,
				identity
			);
		}
		assert_eq!(entries(&grant)?, before);
		assert_eq!(
			read_snapshot(&outside, MAX_BYTES)?.fingerprint(),
			outside_before.fingerprint()
		);
		grant.validate()?;
		eprintln!(
			"Default grant private payload/sidecar/empty reads, streaming tail, receipt, limits, exact case collision and unchanged outside fixture verified"
		);
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

fn created(outcome: CommitOutcome) -> io::Result<CommitReceipt> {
	match outcome {
		CommitOutcome::CommittedVerified(receipt) => Ok(receipt),
		other => Err(io::Error::other(format!(
			"expected verified owned fixture create: {other:?}"
		))),
	}
}

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_default_backup_files_refuse_unsafe_leaves_and_hardlinks() -> Result<(), Box<dyn Error>>
{
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(|| {
		let host = host_path(&root, "FileRefusalAppDataRoot")?;
		let grant = WindowsDefaultBackupDirectory::prepare(&host)?;
		created(grant.create_new(OsStr::new(PAYLOAD), SIDECAR_BYTES, MAX_BYTES))?;
		let original = grant.read_snapshot(OsStr::new(PAYLOAD), MAX_BYTES)?;
		let outside = root.join("Outside.fixture");
		fs::write(&outside, OUTSIDE_BYTES)?;
		let outside_before = read_snapshot(&outside, MAX_BYTES)?;
		let before = entries(&grant)?;
		let mut hostile: Vec<_> = [
			"",
			".",
			"..",
			"../Outside.fixture",
			r"..\Outside.fixture",
			"nested/child.fixture",
			r"nested\child.fixture",
			"C:relative.fixture",
			r"\absolute.fixture",
			"Payload.sc2bank.bak:Injected:$DATA",
			"NUL",
			"CON.txt",
			"COM0",
			"LPT0.fixture",
			"COM¹.fixture",
			"trailing.",
			"trailing ",
			"bad\0.fixture",
		]
		.map(OsString::from)
		.into();
		hostile.push(outside.as_os_str().to_owned());
		for (index, leaf) in hostile.iter().enumerate() {
			assert!(
				matches!(
					grant.read_snapshot(leaf, MAX_BYTES),
					Err(StorageError::UnsafePath(_))
				),
				"unsafe read case {index}"
			);
			assert!(
				matches!(
					grant.create_new(leaf, b"never publish", MAX_BYTES),
					CommitOutcome::RejectedUnchanged(StorageError::UnsafePath(_))
				),
				"unsafe create case {index}"
			);
		}
		assert_eq!(entries(&grant)?, before);
		assert_eq!(
			grant
				.read_snapshot(OsStr::new(PAYLOAD), MAX_BYTES)?
				.fingerprint(),
			original.fingerprint()
		);
		assert_eq!(
			read_snapshot(&outside, MAX_BYTES)?.fingerprint(),
			outside_before.fingerprint()
		);
		let ads = grant.path().join(format!("{PAYLOAD}:Injected:$DATA"));
		assert_eq!(
			fs::read(ads)
				.expect_err("unsafe ADS leaf must not create a stream")
				.kind(),
			io::ErrorKind::NotFound
		);
		let alias = grant.path().join("HardLink.fixture");
		fs::hard_link(grant.path().join(PAYLOAD), &alias)?;
		for leaf in [PAYLOAD, "HardLink.fixture"] {
			assert!(
				matches!(
					grant.read_snapshot(OsStr::new(leaf), 0),
					Err(StorageError::UnsafePath(_))
				),
				"hard links must fail before byte capacity"
			);
		}
		fs::remove_file(alias)?;
		assert_eq!(
			grant.read_snapshot(OsStr::new(PAYLOAD), MAX_BYTES)?.bytes(),
			SIDECAR_BYTES
		);
		grant.validate()?;
		eprintln!(
			"Default grant unsafe leaves, unchanged outside fixture and real hard-link refusal verified"
		);
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

fn entries(grant: &WindowsDefaultBackupDirectory) -> Result<BTreeSet<OsString>, StorageError> {
	grant.entries()?.collect()
}

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_default_backup_entries_are_raw_independent_and_not_file_admission()
-> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(|| {
		let host = host_path(&root, "EnumerationAppDataRoot")?;
		// Preserve ordinary inherited ACLs so the foreign-policy file is readable:
		// refusal must come from private metadata admission, before its zero byte cap.
		fs::create_dir_all(host.join(BACKUPS_DIRECTORY))?;
		let grant = WindowsDefaultBackupDirectory::prepare(&host)?;
		let identity = grant.identity();
		let inherited = OsStr::new("Inherited.fixture");
		fs::write(grant.path().join(inherited), OUTSIDE_BYTES)?;
		let before = read_snapshot(&grant.path().join(inherited), MAX_BYTES)?;
		assert_eq!(before.bytes(), OUTSIDE_BYTES);
		assert!(matches!(
			grant.read_snapshot(inherited, 0),
			Err(StorageError::UnsafeMetadata(_))
		));
		assert_eq!(
			read_snapshot(&grant.path().join(inherited), MAX_BYTES)?.fingerprint(),
			before.fingerprint()
		);
		let directory = OsStr::new("NestedDirectory");
		fs::create_dir(grant.path().join(directory))?;
		assert!(
			grant.read_snapshot(directory, MAX_BYTES).is_err(),
			"directory is not an admitted file"
		);
		created(grant.create_new(OsStr::new(PAYLOAD), SIDECAR_BYTES, MAX_BYTES))?;
		let unicode = OsString::from("Raw É 二 🙂.fixture");
		created(grant.create_new(&unicode, SIDECAR_BYTES, MAX_BYTES))?;
		let raw =
			OsString::from_wide(&[0xd831, b'.' as u16, b'b' as u16, b'a' as u16, b'k' as u16]);
		assert!(
			raw.to_str().is_none(),
			"candidate must require native OsString preservation"
		);
		created(grant.create_new(&raw, SIDECAR_BYTES, MAX_BYTES))?;
		let mut wanted = BTreeSet::from([
			inherited.to_owned(),
			directory.to_owned(),
			OsString::from(PAYLOAD),
			unicode,
			raw.clone(),
		]);
		for index in 0..FILLER_COUNT {
			let leaf = OsString::from(format!("{index:02}É{}", "x".repeat(FILLER_NAME_UNITS)));
			fs::write(grant.path().join(&leaf), [])?;
			assert!(wanted.insert(leaf));
		}
		let minimum_name_bytes: usize = wanted
			.iter()
			.map(|leaf| leaf.encode_wide().count() * size_of::<u16>())
			.sum();
		assert!(
			minimum_name_bytes > DIRECTORY_PAGE_BYTES,
			"fixture requires multiple actual native pages"
		);
		let mut first = grant.entries()?;
		let mut second = grant.entries()?;
		let first_head = first.next().transpose()?.expect("populated directory");
		let second_head = second
			.next()
			.transpose()?
			.expect("independent populated directory");
		assert_eq!(first_head, second_head);
		for (head, rest) in [(first_head, &mut first), (second_head, &mut second)] {
			let mut observed = vec![head];
			observed.extend(rest.collect::<Result<Vec<_>, _>>()?);
			assert_eq!(
				observed.len(),
				wanted.len(),
				"no duplicated or omitted native names"
			);
			assert_eq!(observed.into_iter().collect::<BTreeSet<_>>(), wanted);
		}
		let bounded = grant
			.entries()?
			.take(CALLER_ENTRY_BUDGET)
			.collect::<Result<Vec<_>, _>>()?;
		assert_eq!(bounded.len(), CALLER_ENTRY_BUDGET);
		assert_eq!(
			entries(&grant)?,
			wanted,
			"discarded bounded cursor does not consume a future listing"
		);
		assert_eq!(grant.read_snapshot(&raw, MAX_BYTES)?.bytes(), SIDECAR_BYTES);
		assert_eq!(
			grant.read_snapshot(OsStr::new(PAYLOAD), MAX_BYTES)?.bytes(),
			SIDECAR_BYTES
		);
		assert_eq!(grant.identity(), identity);
		grant.validate()?;
		eprintln!(
			"Default grant raw Unicode/unpaired native names, multi-page independent cursors, caller budget and private-file-only admission verified"
		);
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

#[test]
#[ignore = "requires native local NTFS and existing file symlink setup permission"]
fn local_ntfs_default_backup_file_reads_refuse_reparse_targets() -> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	let host = root.join("FileReparseAppDataRoot").join(super::APP_ID);
	let outside = root.join("Outside.fixture");
	with_reduced_token(|| {
		assert_eq!(host_path(&root, "FileReparseAppDataRoot")?, host);
		let grant = WindowsDefaultBackupDirectory::prepare(&host)?;
		created(grant.create_new(OsStr::new(PAYLOAD), SIDECAR_BYTES, MAX_BYTES))?;
		let receipt = created(commit(
			&outside,
			OUTSIDE_BYTES,
			CommitIntent::CreateNew,
			MAX_BYTES,
		))?;
		let observed = read_snapshot(&outside, MAX_BYTES)?;
		assert_eq!(observed.bytes(), OUTSIDE_BYTES);
		assert_eq!(observed.fingerprint(), receipt.fingerprint());
		Ok(())
	})?;
	let backup = host.join(BACKUPS_DIRECTORY);
	let outside_alias = backup.join(OUTSIDE_REDIRECT);
	let inside_alias = backup.join(INSIDE_REDIRECT);
	// Only fixture construction uses the process token's existing symlink permission.
	// No privilege is enabled; every actual grant operation/observation is reduced.
	std::os::windows::fs::symlink_file(&outside, &outside_alias)?;
	std::os::windows::fs::symlink_file(backup.join(PAYLOAD), &inside_alias)?;
	with_reduced_token(|| {
		let grant = WindowsDefaultBackupDirectory::open_existing(&host)?.expect("prepared grant");
		let outside_before = read_snapshot(&outside, MAX_BYTES)?;
		let inside_before = grant.read_snapshot(OsStr::new(PAYLOAD), MAX_BYTES)?;
		let before = entries(&grant)?;
		assert_eq!(inside_before.bytes(), SIDECAR_BYTES);
		for alias in [OUTSIDE_REDIRECT, INSIDE_REDIRECT] {
			assert!(
				before.contains(OsStr::new(alias)),
				"raw listing exposes candidate, not admission"
			);
			let error = grant
				.read_snapshot(OsStr::new(alias), MAX_BYTES)
				.expect_err(
					"reparse must refuse despite readable private target and ample capacity",
				);
			assert!(
				matches!(error, StorageError::UnsafePath(_)),
				"reparse refusal must be path admission, observed {error:?}"
			);
		}
		assert_eq!(
			read_snapshot(&outside, MAX_BYTES)?.fingerprint(),
			outside_before.fingerprint()
		);
		assert_eq!(fs::read(&outside)?, OUTSIDE_BYTES);
		assert_eq!(entries(&grant)?, before);
		assert_eq!(
			grant
				.read_snapshot(OsStr::new(PAYLOAD), MAX_BYTES)?
				.fingerprint(),
			inside_before.fingerprint()
		);
		grant.validate()?;
		eprintln!(
			"Default grant inside/outside private-target reparses refused by path admission with ample capacity and unchanged target fingerprints"
		);
		Ok(())
	})?;
	fs::remove_file(outside_alias)?;
	fs::remove_file(inside_alias)?;
	temporary.close()?;
	Ok(())
}
