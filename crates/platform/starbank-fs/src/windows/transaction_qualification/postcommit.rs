//! Positive TxF feasibility observations, separate from the rejected precommit handoff.
//! No production commit receipt, security-metadata or durability qualification is implied.

use std::{
	error::Error,
	fs::{self, File, OpenOptions},
	io::{self, Seek as _, Write},
	os::windows::fs::OpenOptionsExt as _,
	path::Path,
	sync::mpsc,
	thread,
	time::Duration,
};

use sha2::{Digest as _, Sha256};
use windows_sys::Win32::{
	Foundation::{ERROR_SHARING_VIOLATION, ERROR_TRANSACTIONAL_CONFLICT},
	Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE},
};

use super::{
	AFTER, BEFORE, EXTERNAL, FileSnapshot, NO_REPARSE_OR_RECALL, TxTarget, assert_known_metadata,
	assert_same_object, fixture, handle, named_stream, prepare_reduced_fixture, seek_start,
	with_reduced_token,
};

// Channel gates have a deadline; synchronous kernel I/O and KTM commit do not.
const ACTOR_GATE_TIMEOUT: Duration = Duration::from_secs(15);
const OPENING_ARTIFACT: &str = "Opening.fixture";
const PREPARED_ARTIFACT: &str = "Prepared.fixture";

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_postcommit_verification_and_external_writers() -> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(move || {
		let (path, opening) = fixture(&root, "postcommit-clean")?;
		clean_commit(&path, &opening)?;
		let (path, opening) = fixture(&root, "postcommit-exclusion")?;
		closed_writer_exclusion(&path, &opening)?;
		let (path, opening) = fixture(&root, "postcommit-external")?;
		postcommit_external_change(&path, &opening)?;
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

fn prepared_transaction(
	target: &TxTarget,
	opening: &FileSnapshot,
) -> Result<handle::Transaction, Box<dyn Error>> {
	let transaction = handle::Transaction::begin()?;
	let mut writer = target.checked_writer(&transaction, opening.fingerprint())?;
	seek_start(&writer)?;
	writer.write_all(AFTER)?;
	assert_eq!(writer.stream_position()?, AFTER.len() as u64);
	handle::finish_at_cursor(&writer)?;
	writer.sync_all()?;
	let inside = target.snapshot(&writer)?;
	assert_eq!(inside.bytes(), AFTER);
	assert_same_object(opening, &inside);
	assert_eq!(target.snapshot(&target.bridge)?.bytes(), BEFORE);
	drop(writer);
	Ok(transaction)
}

fn verified_after_commit(
	path: &Path,
	target: &TxTarget,
	opening: &FileSnapshot,
) -> Result<(), Box<dyn Error>> {
	let strict = target.scope.open_file(&target.leaf)?;
	let observed = target.snapshot(&strict)?;
	assert_eq!(observed.bytes(), AFTER);
	assert_same_object(opening, &observed);
	assert_known_metadata(path, opening, &observed)?;
	Ok(())
}

fn clean_commit(path: &Path, opening: &FileSnapshot) -> Result<(), Box<dyn Error>> {
	let target = TxTarget::open(path)?;
	prepared_transaction(&target, opening)?.commit()?;
	verified_after_commit(path, &target, opening)?;
	eprintln!(
		"TxF postcommit: clean commit followed by strict read verified exact bytes, identity and known metadata"
	);
	Ok(())
}

#[derive(Debug, Eq, PartialEq)]
enum WriteAccess {
	Granted,
	Denied(i32),
}

fn probe_write_access(path: &Path) -> io::Result<[WriteAccess; 2]> {
	fn probe(path: &Path) -> io::Result<WriteAccess> {
		match ordinary_writer(path) {
			Ok(file) => {
				drop(file);
				Ok(WriteAccess::Granted)
			}
			Err(error) => match error.raw_os_error() {
				Some(code) => Ok(WriteAccess::Denied(code)),
				None => Err(error),
			},
		}
	}
	Ok([probe(path)?, probe(&named_stream(path))?])
}

fn closed_writer_exclusion(path: &Path, opening: &FileSnapshot) -> Result<(), Box<dyn Error>> {
	let target = TxTarget::open(path)?;
	assert_eq!(
		ordinary_actor(path, probe_write_access)?,
		[WriteAccess::Granted, WriteAccess::Granted],
		"the same actor must be able to open both streams with only the bridge held"
	);
	let refreshed = target.snapshot(&target.bridge)?;
	assert_eq!(refreshed.bytes(), BEFORE);
	assert_same_object(opening, &refreshed);
	let transaction = prepared_transaction(&target, &refreshed)?;
	let attempted = ordinary_actor(path, probe_write_access)?;
	let excluded = attempted.iter().all(|access| {
		matches!(access, WriteAccess::Denied(code) if *code == ERROR_SHARING_VIOLATION.cast_signed()
			|| *code == ERROR_TRANSACTIONAL_CONFLICT.cast_signed())
	});
	if !excluded {
		transaction.rollback()?;
		return Err(io::Error::other(format!(
			"closed transactional writer did not exclude ordinary stream write-open: {attempted:?}"
		))
		.into());
	}
	transaction.commit()?;
	verified_after_commit(path, &target, &refreshed)?;
	assert_eq!(
		ordinary_actor(path, probe_write_access)?,
		[WriteAccess::Granted, WriteAccess::Granted],
		"transaction completion must release the stream exclusion"
	);
	eprintln!(
		"TxF postcommit: verified reduced-token ordinary unnamed/ADS controls, write-open exclusion after writer close and release after commit"
	);
	Ok(())
}

fn ordinary_writer(path: &Path) -> io::Result<File> {
	OpenOptions::new()
		.write(true)
		.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
		.custom_flags(NO_REPARSE_OR_RECALL)
		.open(path)
}

fn postcommit_external_change(path: &Path, opening: &FileSnapshot) -> Result<(), Box<dyn Error>> {
	let opening_artifact = path.with_file_name(OPENING_ARTIFACT);
	let prepared_artifact = path.with_file_name(PREPARED_ARTIFACT);
	write_artifact(&opening_artifact, opening.bytes())?;
	write_artifact(&prepared_artifact, AFTER)?;
	let target = TxTarget::open(path)?;
	prepared_transaction(&target, opening)?.commit()?;
	// This actor runs only after successful commit, before any strict reader exists.
	ordinary_actor(path, write_external)?;
	let strict = target.scope.open_file(&target.leaf)?;
	let observed = target.snapshot(&strict)?;
	assert_same_object(opening, &observed);
	assert_eq!(observed.bytes(), EXTERNAL);
	assert_ne!(observed.bytes(), AFTER);
	let prepared_digest = Sha256::digest(AFTER);
	assert_ne!(&observed.fingerprint().sha256()[..], &prepared_digest[..]);
	assert_known_metadata(path, opening, &observed)?;
	assert_eq!(fs::read(path)?, EXTERNAL);
	assert_eq!(fs::read(&opening_artifact)?, BEFORE);
	assert_eq!(fs::read(&prepared_artifact)?, AFTER);
	eprintln!(
		"TxF postcommit: external edit survived; strict verification observed a conflict with prepared bytes and retained opening/prepared fixture artifacts. This requires uncertain handling, not a production commit receipt"
	);
	Ok(())
}

fn write_external(path: &Path) -> io::Result<()> {
	let mut file = ordinary_writer(path)?;
	file.write_all(EXTERNAL)?;
	file.set_len(EXTERNAL.len() as u64)?;
	file.sync_all()
}

fn write_artifact(path: &Path, bytes: &[u8]) -> io::Result<()> {
	let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
	file.write_all(bytes)?;
	file.sync_all()
}

/// Separate OS threads do not inherit the controller's impersonation. The existing
/// helper explicitly verifies the actor's reduced token, and retires it before reply.
fn ordinary_actor<T: Send>(path: &Path, operation: fn(&Path) -> io::Result<T>) -> io::Result<T> {
	let (sender, receiver) = mpsc::sync_channel(1);
	thread::scope(|scope| {
		let worker = scope.spawn(move || {
			let mut receipt = None;
			let outcome = with_reduced_token(|| {
				receipt = Some(operation(path)?);
				Ok(())
			})
			.and_then(|()| {
				receipt.ok_or_else(|| io::Error::other("ordinary actor omitted its result"))
			});
			let _ = sender.send(outcome);
		});
		let received = receiver
			.recv_timeout(ACTOR_GATE_TIMEOUT)
			.map_err(|error| io::Error::other(format!("ordinary actor completion gate: {error}")));
		// Join even on a gate error so no fixture operation is detached during cleanup.
		// A blocking kernel call has no deadline guarantee; the native CI job bounds it.
		worker
			.join()
			.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
		received?
	})
}
