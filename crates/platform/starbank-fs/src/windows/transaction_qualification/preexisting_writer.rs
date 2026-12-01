//! Preexisting ordinary unnamed/ADS writers, separate from postcommit admission probes.
//!
//! Fresh controls perform a distinct one-byte write. Trials hold that same access before
//! the raw TxF open. Only direct open conflicts qualify prewrite refusal; later errors
//! remain phase-labelled failures. Any accepted active mutation fails qualification.
//! Close ordinary writers before strict readback; never restore bytes or metadata.
//!
//! https://learn.microsoft.com/windows/win32/api/winbase/nf-winbase-createfiletransactedw
//! https://learn.microsoft.com/windows/win32/fileio/programming-considerations-for-transacted-fileio-

#![forbid(unsafe_code)]

mod actor;

use std::{
	error::Error,
	fs::File,
	io::{self, Seek as _, Write as _},
};

use windows_sys::Win32::Foundation::{ERROR_SHARING_VIOLATION, ERROR_TRANSACTIONAL_CONFLICT};

use super::{
	AFTER, BEFORE, FileSnapshot, StorageError, TxTarget, assert_same_object, handle,
	metadata::{
		BINARY_MARKER_BYTE, BINARY_STREAM_BYTES, BINARY_STREAM_SUFFIX, BinaryStreamExpectation,
		Fixture, MetadataSnapshot,
	},
	prepare_reduced_fixture, seek_start, with_reduced_token,
};

#[derive(Clone, Copy, Debug)]
enum StreamKind {
	Unnamed,
	BinaryAds,
}

impl StreamKind {
	fn initial_bytes(self) -> &'static [u8] {
		match self {
			Self::Unnamed => BEFORE,
			Self::BinaryAds => BINARY_STREAM_BYTES,
		}
	}
}

#[derive(Debug)]
enum Boundary {
	PrewriteRefused(i32),
	ActiveWriteRefused(i32),
}

#[test]
#[ignore = "requires native Windows and an ordinary local NTFS fixture"]
fn local_ntfs_transactional_preexisting_unnamed_writer_refuses_or_excludes_change()
-> Result<(), Box<dyn Error>> {
	qualify(StreamKind::Unnamed)
}

#[test]
#[ignore = "requires native Windows and an ordinary local NTFS fixture"]
fn local_ntfs_transactional_preexisting_binary_ads_writer_refuses_or_excludes_change()
-> Result<(), Box<dyn Error>> {
	qualify(StreamKind::BinaryAds)
}

fn qualify(kind: StreamKind) -> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(move || {
		let control = Fixture::seed(&root, "preexisting-writer-control")?;
		fresh_control(&control, kind)?;
		let fixture = Fixture::seed(&root, "preexisting-writer-trial")?;
		let boundary = actor::with_actor(&fixture.target, kind, |actor| active(&fixture, actor))?;
		match boundary {
			Boundary::PrewriteRefused(code) => {
				strict(&fixture, BEFORE, Outcome::Unchanged)?;
				eprintln!(
					"TxF preexisting {kind:?} writer: boundary=direct_prewrite_refusal native_error={code} qualified=true replacement_completed=false; strict source/metadata unchanged after actor close/join"
				);
			}
			Boundary::ActiveWriteRefused(code) => {
				strict(&fixture, AFTER, Outcome::Committed)?;
				eprintln!(
					"TxF preexisting {kind:?} writer: boundary=active_write_exclusion native_error={code} qualified=true replacement_completed=true; strict committed bytes/metadata verified after actor close/join"
				);
			}
		}
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

fn fresh_control(fixture: &Fixture, kind: StreamKind) -> io::Result<()> {
	actor::with_actor(&fixture.target, kind, |actor| {
		if !matches!(
			actor.write_marker(actor::Purpose::Control)?,
			actor::WriteResult::Written
		) {
			return Err(io::Error::other(
				"fresh ordinary writer must actually write its marker",
			));
		}
		actor.close()?;
		Ok(())
	})?;
	let file = fixture
		.target
		.scope
		.open_file(&fixture.target.leaf)
		.map_err(io::Error::other)?;
	let current = fixture.target.snapshot(&file).map_err(io::Error::other)?;
	assert_same_object(&fixture.opening, &current);
	match kind {
		StreamKind::Unnamed => {
			let mut expected = BEFORE.to_vec();
			expected[0] = BINARY_MARKER_BYTE;
			assert_eq!(current.bytes(), expected);
			fixture.metadata.require_preserved(
				&MetadataSnapshot::read(&file)?,
				fixture.metadata.basic_marker(),
			)?;
		}
		StreamKind::BinaryAds => {
			assert_eq!(current.bytes(), BEFORE);
			let metadata =
				MetadataSnapshot::read_with_binary_marker(&file, BinaryStreamExpectation::Marked)?;
			fixture.metadata.require_binary_marker(&metadata)?;
			assert!(
				MetadataSnapshot::read(&file).is_err(),
				"ordinary rich-fixture expectations still reject the changed ADS"
			);
		}
	}
	eprintln!(
		"TxF preexisting {kind:?} writer: separately reduced fresh one-byte marker, exact independent readback and unaffected selected metadata control passed after actor close/join"
	);
	Ok(())
}

fn active(fixture: &Fixture, actor: &actor::Client) -> io::Result<Boundary> {
	let target = &fixture.target;
	let transaction = handle::Transaction::begin().map_err(io::Error::other)?;
	// Keep the raw open separate: an identity/query/prepare failure is not an open refusal.
	let writer = match transaction.open_writer(&target.volume_path) {
		Ok(writer) => writer,
		Err(error) => {
			let conflict = direct_conflict(&error);
			transaction
				.rollback()
				.map_err(|error| phase("rollback after direct open", error))?;
			let code =
				conflict.ok_or_else(|| phase("unexpected direct TxF open failure", error))?;
			actor.close()?;
			return Ok(Boundary::PrewriteRefused(code));
		}
	};
	let prepared = target
		.require_expected(&writer, fixture.opening.fingerprint())
		.map_err(|error| phase("admitted writer fingerprint", error))
		.and_then(|()| prepare(target, &fixture.opening, &writer));
	drop(writer);
	if let Err(error) = prepared {
		return Err(abort_before_join(transaction, error));
	}
	let result = match actor.write_marker(actor::Purpose::Active) {
		Ok(result) => result,
		Err(error) => return Err(abort_before_join(transaction, error)),
	};
	let actor::WriteResult::Refused(code) = result else {
		return Err(abort_before_join(
			transaction,
			io::Error::other("ordinary write in the active trial succeeded; qualified=false"),
		));
	};
	transaction
		.commit()
		.map_err(|error| phase("commit after refused ordinary write", error))?;
	// The ordinary data-write handle itself conflicts with strict read sharing. Close it
	// explicitly before the independent, complete bytes/fingerprint/metadata observation.
	actor.close()?;
	Ok(Boundary::ActiveWriteRefused(code))
}

#[derive(Clone, Copy)]
enum Outcome {
	Unchanged,
	Committed,
}

fn strict(fixture: &Fixture, bytes: &[u8], outcome: Outcome) -> io::Result<()> {
	let target = &fixture.target;
	let file = target
		.scope
		.open_file(&target.leaf)
		.map_err(io::Error::other)?;
	let current = target.snapshot(&file).map_err(io::Error::other)?;
	assert_eq!(current.bytes(), bytes);
	assert_same_object(&fixture.opening, &current);
	let metadata = MetadataSnapshot::read(&file)?;
	match outcome {
		Outcome::Unchanged => {
			assert_eq!(current.fingerprint(), fixture.opening.fingerprint());
			assert_eq!(metadata, fixture.metadata);
		}
		Outcome::Committed => fixture
			.metadata
			.require_preserved(&metadata, fixture.metadata.basic_marker())?,
	}
	Ok(())
}

fn prepare(target: &TxTarget, opening: &FileSnapshot, mut writer: &File) -> io::Result<()> {
	seek_start(writer).map_err(|error| phase("seek transacted writer", error))?;
	writer
		.write_all(AFTER)
		.map_err(|error| phase("write transacted bytes", error))?;
	assert_eq!(writer.stream_position()?, AFTER.len() as u64);
	handle::finish_at_cursor(writer).map_err(|error| phase("set transacted EOF", error))?;
	writer
		.sync_all()
		.map_err(|error| phase("flush transacted writer", error))?;
	let inside = target
		.snapshot(writer)
		.map_err(|error| phase("read transacted preparation", error))?;
	assert_eq!(inside.bytes(), AFTER);
	assert_same_object(opening, &inside);
	let outside = target
		.snapshot(&target.bridge)
		.map_err(|error| phase("read ordinary preparation view", error))?;
	assert_eq!(outside.bytes(), BEFORE);
	assert_same_object(opening, &outside);
	Ok(())
}

fn direct_conflict(error: &StorageError) -> Option<i32> {
	let StorageError::Io { source, .. } = error else {
		return None;
	};
	source.raw_os_error().filter(|&code| conflict_code(code))
}

fn conflict_code(code: i32) -> bool {
	code == ERROR_SHARING_VIOLATION.cast_signed()
		|| code == ERROR_TRANSACTIONAL_CONFLICT.cast_signed()
}

fn phase(operation: &'static str, error: impl std::fmt::Display) -> io::Error {
	io::Error::other(format!("preexisting writer {operation}: {error}"))
}

fn abort_before_join(transaction: handle::Transaction, error: io::Error) -> io::Error {
	match transaction.rollback() {
		Ok(()) => io::Error::other(format!("{error}; owned Tx rolled back before actor join")),
		Err(cleanup) => io::Error::other(format!(
			"{error}; owned rollback/drop before actor join failed: {cleanup}"
		)),
	}
}
