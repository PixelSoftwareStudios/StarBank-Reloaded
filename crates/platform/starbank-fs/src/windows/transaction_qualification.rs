//! Opt-in TxF feasibility probe on owned local NTFS files under a reduced token.
//!
//! The probe covers a rejected read handoff, rollback, and stale-input refusal.
//! It does not qualify security metadata, external writers, or crash or power-loss durability.

use std::{
	error::Error,
	ffi::OsString,
	fs::{self, File, OpenOptions},
	io::{self, Read, Seek, SeekFrom, Write},
	os::windows::fs::OpenOptionsExt as _,
	path::{Path, PathBuf},
};

use cap_primitives::fs::{OpenOptions as RelativeOpenOptions, OpenOptionsExt as _};
use windows_sys::Win32::{
	Foundation::{ERROR_SHARING_VIOLATION, GENERIC_READ},
	Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_SHARE_READ, FILE_SHARE_WRITE},
};

use super::{
	DirectoryScope, Identity, NO_REPARSE_OR_RECALL, Observation, file_snapshot, read_file_bytes,
	read_snapshot,
	rename_qualification::{prepare_reduced_fixture, with_reduced_token},
	terminal_name,
};
use crate::{FileSnapshot, Fingerprint, StorageError};

mod audit_sacl;
mod handle;
mod mapped_writer;
mod metadata;
mod metadata_actor;
mod postcommit;
mod preexisting_writer;
mod process;
mod recovery_scope;
mod security_actor;

const BANK_NAME: &str = "Transactional É.SC2Bank";
const ALTERNATE_NAME: &str = "Moved.SC2Bank";
const NAMED_STREAM: &str = ":StarBank sentinel:$DATA";
const STREAM_BYTES: &[u8] = b"independent named-stream bytes";
const BEFORE: &[u8] = b"<Bank version='1'><!-- kept until transaction commit --></Bank>";
const AFTER: &[u8] = b"<Bank version='2'/>";
const EXTERNAL: &[u8] = b"<Bank version='3'><!-- external edit --></Bank>";
const PARTIAL: &[u8] = b"<not-a-bank";
const MAX_BYTES: usize = 4096;

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_transactional_handoff_refusal_and_rollback() -> Result<(), Box<dyn Error>> {
	let temporary = tempfile::TempDir::new()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(move || {
		let (path, opening) = fixture(&root, "handoff")?;
		qualify_rejected_handoff(&path, &opening)
			.inspect_err(|error| eprintln!("TxF handoff refusal: {error}"))?;

		let (path, opening) = fixture(&root, "rollback")?;
		qualify_rollback(&path, &opening)
			.inspect_err(|error| eprintln!("TxF rollback: {error}"))?;

		let (path, opening) = fixture(&root, "stale")?;
		qualify_stale(&path, &opening).inspect_err(|error| eprintln!("TxF stale: {error}"))?;
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

fn fixture(root: &Path, scenario: &str) -> Result<(PathBuf, FileSnapshot), Box<dyn Error>> {
	let directory = root.join(scenario);
	fs::create_dir(&directory)?;
	let path = directory.join(BANK_NAME);
	let mut file = OpenOptions::new()
		.create_new(true)
		.write(true)
		.attributes(FILE_ATTRIBUTE_HIDDEN)
		.custom_flags(NO_REPARSE_OR_RECALL)
		.open(&path)?;
	file.write_all(BEFORE)?;
	file.sync_all()?;
	drop(file);
	let mut named = OpenOptions::new()
		.create_new(true)
		.write(true)
		.custom_flags(NO_REPARSE_OR_RECALL)
		.open(named_stream(&path))?;
	named.write_all(STREAM_BYTES)?;
	named.sync_all()?;
	drop(named);
	let opening = read_snapshot(&path, MAX_BYTES)?;
	assert_eq!(opening.bytes(), BEFORE);
	assert_ne!(
		opening.fingerprint().windows.file.attributes & FILE_ATTRIBUTE_HIDDEN,
		0
	);
	Ok((path, opening))
}

fn qualify_rejected_handoff(path: &Path, opening: &FileSnapshot) -> Result<(), Box<dyn Error>> {
	let target = TxTarget::open(path)?;
	let rename = fs::rename(path, path.with_file_name(ALTERNATE_NAME));
	assert_eq!(
		rename.err().and_then(|error| error.raw_os_error()),
		Some(ERROR_SHARING_VIOLATION.cast_signed()),
		"the ordinary read bridge must deny a leaf rename"
	);
	assert_eq!(
		target.snapshot(&target.bridge)?.fingerprint(),
		opening.fingerprint()
	);
	let transaction = handle::Transaction::begin()?;
	let mut writer = target.checked_writer(&transaction, opening.fingerprint())?;
	eprintln!("TxF handoff: existing transactional writer matched the opening fingerprint");
	seek_start(&writer)?;
	writer.write_all(AFTER)?;
	assert_eq!(writer.stream_position()?, AFTER.len() as u64);
	handle::finish_at_cursor(&writer)?;
	writer.sync_all()?;
	let inside = target.snapshot(&writer)?;
	assert_eq!(
		inside.bytes(),
		AFTER,
		"the transacted view includes the new EOF"
	);
	assert_same_object(opening, &inside);
	assert_eq!(target.snapshot(&target.bridge)?.bytes(), BEFORE);
	drop(writer);
	let strict = target.scope.open_file(&target.leaf);
	assert!(
		matches!(&strict, Err(StorageError::Io { source, .. })
			if source.raw_os_error() == Some(ERROR_SHARING_VIOLATION.cast_signed())),
		"the active transaction must reject strict-reader handoff with sharing violation: {strict:?}"
	);
	transaction.rollback()?;
	let independent = read_snapshot(path, MAX_BYTES)?;
	assert_eq!(independent.bytes(), BEFORE);
	assert_eq!(independent.fingerprint(), opening.fingerprint());
	assert_known_metadata(path, opening, &independent)?;
	eprintln!(
		"TxF handoff: exact sharing refusal; rolled back and verified the opening bytes, fingerprint, and named stream"
	);
	Ok(())
}

fn qualify_rollback(path: &Path, opening: &FileSnapshot) -> Result<(), Box<dyn Error>> {
	let target = TxTarget::open(path)?;
	let transaction = handle::Transaction::begin()?;
	let mut writer = target.checked_writer(&transaction, opening.fingerprint())?;
	seek_start(&writer)?;
	writer.write_all(PARTIAL)?;
	writer.sync_all()?;
	let expected = [PARTIAL, &BEFORE[PARTIAL.len()..]].concat();
	assert_eq!(target.snapshot(&writer)?.bytes(), expected);
	assert_eq!(target.snapshot(&target.bridge)?.bytes(), BEFORE);
	drop(writer);
	transaction.rollback()?;
	let independent = read_snapshot(path, MAX_BYTES)?;
	assert_eq!(independent.bytes(), BEFORE);
	assert_eq!(independent.fingerprint(), opening.fingerprint());
	assert_known_metadata(path, opening, &independent)?;
	eprintln!("TxF rollback: verified the opening bytes and observation after a partial write");
	Ok(())
}

fn qualify_stale(path: &Path, opening: &FileSnapshot) -> Result<(), Box<dyn Error>> {
	let external = OpenOptions::new()
		.write(true)
		.custom_flags(NO_REPARSE_OR_RECALL)
		.open(path)?;
	(&external).write_all(EXTERNAL)?;
	external.set_len(EXTERNAL.len() as u64)?;
	external.sync_all()?;
	drop(external);
	let changed = read_snapshot(path, MAX_BYTES)?;
	assert_eq!(changed.bytes(), EXTERNAL);
	assert_same_object(opening, &changed);
	assert_ne!(
		changed.fingerprint().sha256(),
		opening.fingerprint().sha256()
	);

	let target = TxTarget::open(path)?;
	let transaction = handle::Transaction::begin()?;
	let writer = transaction.open_writer(&target.volume_path)?;
	assert_eq!(
		target.snapshot(&writer)?.fingerprint(),
		changed.fingerprint(),
		"the transactional read must actually observe the externally edited bank"
	);
	assert!(matches!(
		target.require_expected(&writer, opening.fingerprint()),
		Err(StorageError::Conflict)
	));
	drop(writer);
	transaction.rollback()?;
	let independent = read_snapshot(path, MAX_BYTES)?;
	assert_eq!(independent.bytes(), EXTERNAL);
	assert_eq!(independent.fingerprint(), changed.fingerprint());
	assert_known_metadata(path, opening, &independent)?;
	eprintln!("TxF stale: rejected the changed fingerprint inside the transaction before writing");
	Ok(())
}

struct TxTarget {
	scope: DirectoryScope,
	leaf: OsString,
	bridge: File,
	volume_path: handle::VolumePath,
}

impl TxTarget {
	fn open(path: &Path) -> Result<Self, StorageError> {
		let leaf = terminal_name(path)?.to_os_string();
		let scope = DirectoryScope::open(path)?;
		let mut options = RelativeOpenOptions::new();
		options
			.access_mode(GENERIC_READ)
			.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
			.custom_flags(NO_REPARSE_OR_RECALL);
		let bridge = cap_primitives::fs::open(&scope.parent, Path::new(&leaf), &options)
			.map_err(|error| StorageError::io("open ordinary TxF read bridge", error))?;
		Observation::read(&bridge)?;
		let volume_path = handle::VolumePath::from_handle(&bridge)?;
		let parent = handle::VolumePath::from_handle(&scope.parent)?;
		if volume_path.path.parent() != Some(&parent.path)
			|| volume_path.path.file_name() != Some(&leaf)
		{
			return Err(StorageError::Conflict);
		}
		Ok(Self {
			scope,
			leaf,
			bridge,
			volume_path,
		})
	}

	fn checked_writer(
		&self,
		transaction: &handle::Transaction,
		expected: &Fingerprint,
	) -> Result<File, StorageError> {
		let writer = transaction.open_writer(&self.volume_path)?;
		self.require_expected(&writer, expected)?;
		Ok(writer)
	}

	fn require_expected(&self, writer: &File, expected: &Fingerprint) -> Result<(), StorageError> {
		let before = Observation::read(writer)?;
		if Identity::read(&self.scope.parent)? != expected.windows.directory
			|| self.scope.identity != expected.windows.directory
			|| self.leaf != expected.windows.name
			|| before.identity != expected.windows.file.identity
			|| Identity::read(&self.bridge)? != before.identity
		{
			return Err(StorageError::Conflict);
		}
		let observed = self.snapshot_with_observation(writer, before)?;
		if observed.fingerprint() != expected {
			return Err(StorageError::Conflict);
		}
		Ok(())
	}

	fn snapshot(&self, file: &File) -> Result<FileSnapshot, StorageError> {
		self.snapshot_with_observation(file, Observation::read(file)?)
	}

	fn snapshot_with_observation(
		&self,
		file: &File,
		observation: Observation,
	) -> Result<FileSnapshot, StorageError> {
		seek_start(file)?;
		let bytes = read_file_bytes(file, &observation, MAX_BYTES)?;
		Ok(file_snapshot(
			bytes,
			observation,
			self.scope.identity,
			&self.leaf,
		))
	}
}

fn seek_start(mut file: &File) -> Result<(), StorageError> {
	let cursor = file
		.seek(SeekFrom::Start(0))
		.map_err(|error| StorageError::io("seek to start of TxF fixture", error))?;
	if cursor != 0 {
		return Err(StorageError::io(
			"seek to start of TxF fixture",
			io::Error::other("unexpected new cursor"),
		));
	}
	Ok(())
}

fn named_stream(path: &Path) -> PathBuf {
	let mut name = path.as_os_str().to_os_string();
	name.push(NAMED_STREAM);
	PathBuf::from(name)
}

fn assert_same_object(opening: &FileSnapshot, current: &FileSnapshot) {
	let opening = &opening.fingerprint().windows;
	let current = &current.fingerprint().windows;
	assert_eq!(current.file.identity, opening.file.identity);
	assert_eq!(current.directory, opening.directory);
	assert_eq!(current.name, opening.name);
}

fn assert_known_metadata(
	path: &Path,
	opening: &FileSnapshot,
	current: &FileSnapshot,
) -> Result<(), Box<dyn Error>> {
	assert_same_object(opening, current);
	let opening = &opening.fingerprint().windows.file;
	let current = &current.fingerprint().windows.file;
	assert_eq!(current.attributes, opening.attributes);
	assert_eq!(current.created, opening.created);
	let mut stream = Vec::new();
	File::open(named_stream(path))?
		.take(MAX_BYTES as u64 + 1)
		.read_to_end(&mut stream)?;
	assert_eq!(stream, STREAM_BYTES);
	Ok(())
}
