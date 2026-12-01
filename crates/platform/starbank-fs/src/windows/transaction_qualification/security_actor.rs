//! WRITE_DAC diagnostics on owned NTFS files under independently reduced actors.
//!
//! Acceptance: fresh bridge-only set/read control; then actor handle opens before TxF.
//! Only prewrite refusal or active-set refusal with verified unchanged security can
//! qualify their narrow boundaries. ANY active security mutation records qualified=false
//! and fails this strict qualification, even when the synthetic commit retains it.
//! No privileges, SACL claims, metadata restoration or production replacement activation.
//!
//! https://learn.microsoft.com/windows/win32/fileio/txf-basic-concepts
//! https://learn.microsoft.com/windows/win32/fileio/programming-considerations-for-transacted-fileio-

mod actor;
mod marker;
mod prewrite;

use super::{
	AFTER, BEFORE, FileSnapshot, StorageError, TxTarget, assert_same_object, handle,
	metadata::{Fixture, MetadataSnapshot},
	prepare_reduced_fixture, seek_start, with_reduced_token,
};
use marker::SetResult;
use std::{
	error::Error,
	fs::File,
	io::{self, Seek as _, Write as _},
};
use windows_sys::Win32::Foundation::{ERROR_SHARING_VIOLATION, ERROR_TRANSACTIONAL_CONFLICT};

#[derive(Debug)]
enum Observation {
	WriterRefusedBeforeWrite {
		code: i32,
	},
	OpenRefusedAndCommitVerified {
		code: i32,
	},
	SetRefusedAndCommitVerified {
		code: u32,
	},
	SecurityMutationObserved {
		marker_survived: bool,
		selected_metadata_consistent: bool,
	},
}

#[derive(Clone, Copy)]
enum OpeningPhase {
	Preopened,
	Postlock,
}

impl OpeningPhase {
	fn label(self) -> &'static str {
		match self {
			Self::Preopened => "preopened",
			Self::Postlock => "postlock",
		}
	}
}

enum Attempt {
	OpenRefused(i32),
	Set(SetResult),
}

impl Observation {
	fn qualified(&self) -> bool {
		!matches!(self, Self::SecurityMutationObserved { .. })
	}
	fn report(&self, phase: OpeningPhase) {
		let phase = phase.label();
		match self {
			Self::WriterRefusedBeforeWrite { code } => eprintln!(
				"TxF {phase} DACL actor: boundary=prewrite_refusal native_error={code} qualified=true replacement_completed=false"
			),
			Self::OpenRefusedAndCommitVerified { code } => eprintln!(
				"TxF {phase} DACL actor: boundary=active_open_exclusion native_error={code} qualified=true replacement_completed=true released_reopen_control=true"
			),
			Self::SetRefusedAndCommitVerified { code } => eprintln!(
				"TxF {phase} DACL actor: boundary=active_set_exclusion native_error={code} qualified=true replacement_completed=true"
			),
			Self::SecurityMutationObserved {
				marker_survived,
				selected_metadata_consistent,
			} => eprintln!(
				"TxF {phase} DACL actor: boundary=unsupported_security_mutation qualified=false marker_survived={marker_survived} selected_metadata_consistent={selected_metadata_consistent}"
			),
		}
	}
}

#[test]
#[ignore = "native NTFS diagnostic; active security mutation deliberately fails strict qualification"]
fn local_ntfs_transactional_preopened_dacl_actor_preserves_or_refuses_change()
-> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(move || {
		let control = Fixture::seed(&root, "preopened-dacl-control")?;
		bridge_control(&control)?;
		let fixture = Fixture::seed(&root, "preopened-dacl-transaction")?;
		let observed = actor::with_actor(&fixture.target, fixture.metadata.security(), |actor| {
			active(&fixture, actor)
		})?;
		observed.report(OpeningPhase::Preopened);
		if !observed.qualified() {
			return Err(io::Error::other(
				"preopened DACL diagnostic qualified=false; concurrent security mutation remains unsupported",
			)
			.into());
		}
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

#[test]
#[ignore = "native NTFS diagnostic; active security mutation deliberately fails strict qualification"]
fn local_ntfs_transactional_postlock_dacl_actor_refuses_change() -> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(move || {
		let control = Fixture::seed(&root, "postlock-dacl-control")?;
		bridge_control(&control)?;
		let fixture = Fixture::seed(&root, "postlock-dacl-transaction")?;
		let observed = postlock(&fixture)?;
		observed.report(OpeningPhase::Postlock);
		if !observed.qualified() {
			return Err(io::Error::other(
				"postlock DACL diagnostic qualified=false; concurrent security mutation remains unsupported",
			)
			.into());
		}
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

fn postlock(fixture: &Fixture) -> io::Result<Observation> {
	let target = &fixture.target;
	let transaction = handle::Transaction::begin().map_err(io::Error::other)?;
	let writer = match target.checked_writer(&transaction, fixture.opening.fingerprint()) {
		Ok(writer) => writer,
		Err(error) => return Err(abort_before_join(transaction, io::Error::other(error))),
	};
	let prepared = prepare(target, &fixture.opening, &writer);
	drop(writer);
	if let Err(error) = prepared {
		return Err(abort_before_join(transaction, error));
	}
	// The transaction moves into the controller, which waits for open only after it owns
	// teardown. Even admission timeout resolves the transaction before with_client joins.
	actor::with_client(target, move |actor| {
		let attempt = match actor.opened() {
			Ok(actor::Admission::Refused(code)) => Attempt::OpenRefused(code),
			Ok(actor::Admission::Opened(security)) => {
				if &security != fixture.metadata.security() {
					return Err(abort_before_join(
						transaction,
						io::Error::other(
							"postlock DACL admission observed changed security, qualified=false",
						),
					));
				}
				match actor.set_active() {
					Ok(result) => Attempt::Set(result),
					Err(error) => return Err(abort_before_join(transaction, error)),
				}
			}
			Err(error) => return Err(abort_before_join(transaction, error)),
		};
		if !matches!(&attempt, Attempt::Set(SetResult::Applied(_)))
			&& let Err(error) = unchanged_active(fixture)
		{
			return Err(abort_before_join(transaction, error));
		}
		transaction
			.commit()
			.map_err(|error| io::Error::other(format!("postlock DACL probe commit: {error}")))?;
		let metadata = metadata_after_commit(fixture)?;
		match attempt {
			Attempt::OpenRefused(code) => {
				fixture
					.metadata
					.require_preserved(&metadata, fixture.metadata.basic_marker())?;
				actor::with_actor(target, fixture.metadata.security(), |released| {
					released_control(fixture, released, AFTER)
				})?;
				Ok(Observation::OpenRefusedAndCommitVerified { code })
			}
			Attempt::Set(SetResult::Refused(code)) => {
				fixture
					.metadata
					.require_preserved(&metadata, fixture.metadata.basic_marker())?;
				released_control(fixture, actor, AFTER)?;
				Ok(Observation::SetRefusedAndCommitVerified { code })
			}
			Attempt::Set(SetResult::Applied(security)) => {
				Ok(Observation::SecurityMutationObserved {
					marker_survived: metadata.security() == &security,
					selected_metadata_consistent: fixture
						.metadata
						.require_with_security(&metadata, &security)
						.is_ok(),
				})
			}
		}
	})
}

fn unchanged_active(fixture: &Fixture) -> io::Result<()> {
	let streams = fixture
		.metadata
		.require_active_view(&fixture.target.bridge, fixture.metadata.basic_marker())?;
	let current = fixture
		.target
		.snapshot(&fixture.target.bridge)
		.map_err(io::Error::other)?;
	assert_eq!(current.bytes(), BEFORE);
	assert_same_object(&fixture.opening, &current);
	eprintln!("TxF postlock DACL actor: unchanged active view streams={streams:?}");
	Ok(())
}

fn bridge_control(fixture: &Fixture) -> io::Result<()> {
	actor::with_actor(&fixture.target, fixture.metadata.security(), |actor| {
		let SetResult::Applied(security) = actor.set()? else {
			return Err(io::Error::other(
				"fresh bridge-only DACL actor control must actually set its marker",
			));
		};
		let metadata = MetadataSnapshot::read(&fixture.target.bridge)?;
		fixture
			.metadata
			.require_with_security(&metadata, &security)?;
		let current = fixture
			.target
			.snapshot(&fixture.target.bridge)
			.map_err(io::Error::other)?;
		assert_eq!(current.bytes(), BEFORE);
		assert_same_object(&fixture.opening, &current);
		eprintln!(
			"TxF preopened DACL actor: independently reduced bridge-only exact DACL set/readback control passed; no privileges enabled"
		);
		Ok(())
	})
}

fn active(fixture: &Fixture, actor: &actor::Client) -> io::Result<Observation> {
	let target = &fixture.target;
	let transaction = handle::Transaction::begin().map_err(io::Error::other)?;
	let writer = match target.checked_writer(&transaction, fixture.opening.fingerprint()) {
		Ok(writer) => writer,
		Err(error) => {
			let conflict = native_conflict(&error);
			transaction.rollback().map_err(io::Error::other)?;
			let code = conflict.ok_or_else(|| {
				io::Error::other(format!(
					"DACL probe unexpected writer admission failure: {error}"
				))
			})?;
			unchanged_before_write(fixture)?;
			released_control(fixture, actor, BEFORE)?;
			return Ok(Observation::WriterRefusedBeforeWrite { code });
		}
	};
	let prepared = prepare(target, &fixture.opening, &writer);
	drop(writer);
	if let Err(error) = prepared {
		return Err(abort_before_join(transaction, error));
	}
	// Exact cut: checked data writer is closed; independently opened DACL handle and TxF live.
	let result = match actor.set_active() {
		Ok(result) => result,
		Err(error) => return Err(abort_before_join(transaction, error)),
	};
	eprintln!("TxF preopened DACL actor: active set completed before commit result={result:?}");
	if matches!(&result, SetResult::Applied(_)) {
		eprintln!(
			"TxF preopened DACL actor: boundary=unsupported_security_mutation qualified=false commit_observation=pending"
		);
	}
	// Consuming commit closes the last owned transaction handle even on error. No rollback
	// retry follows a commit attempt, and no transaction remains live when actor joins.
	transaction
		.commit()
		.map_err(|error| io::Error::other(format!("DACL probe commit: {error}")))?;
	let metadata = metadata_after_commit(fixture)?;
	match result {
		SetResult::Refused(code) => {
			fixture
				.metadata
				.require_preserved(&metadata, fixture.metadata.basic_marker())?;
			released_control(fixture, actor, AFTER)?;
			Ok(Observation::SetRefusedAndCommitVerified { code })
		}
		SetResult::Applied(security) => Ok(Observation::SecurityMutationObserved {
			marker_survived: metadata.security() == &security,
			selected_metadata_consistent: fixture
				.metadata
				.require_with_security(&metadata, &security)
				.is_ok(),
		}),
	}
}

fn metadata_after_commit(fixture: &Fixture) -> io::Result<MetadataSnapshot> {
	let strict = fixture
		.target
		.scope
		.open_file(&fixture.target.leaf)
		.map_err(io::Error::other)?;
	let current = fixture.target.snapshot(&strict).map_err(io::Error::other)?;
	assert_eq!(current.bytes(), AFTER);
	assert_same_object(&fixture.opening, &current);
	MetadataSnapshot::read(&strict)
}

fn prepare(target: &TxTarget, opening: &FileSnapshot, mut writer: &File) -> io::Result<()> {
	seek_start(writer).map_err(io::Error::other)?;
	writer.write_all(AFTER)?;
	assert_eq!(writer.stream_position()?, AFTER.len() as u64);
	handle::finish_at_cursor(writer).map_err(io::Error::other)?;
	writer.sync_all()?;
	let inside = target.snapshot(writer).map_err(io::Error::other)?;
	assert_eq!(inside.bytes(), AFTER);
	assert_same_object(opening, &inside);
	assert_eq!(
		target
			.snapshot(&target.bridge)
			.map_err(io::Error::other)?
			.bytes(),
		BEFORE
	);
	Ok(())
}

fn unchanged_before_write(fixture: &Fixture) -> io::Result<()> {
	let strict = fixture
		.target
		.scope
		.open_file(&fixture.target.leaf)
		.map_err(io::Error::other)?;
	let current = fixture.target.snapshot(&strict).map_err(io::Error::other)?;
	assert_eq!(current.bytes(), BEFORE);
	assert_eq!(current.fingerprint(), fixture.opening.fingerprint());
	assert_eq!(MetadataSnapshot::read(&strict)?, fixture.metadata);
	Ok(())
}

fn released_control(fixture: &Fixture, actor: &actor::Client, bytes: &[u8]) -> io::Result<()> {
	let SetResult::Applied(security) = actor.set()? else {
		return Err(io::Error::other(
			"same preopened DACL handle must set marker after transaction ends",
		));
	};
	let metadata = MetadataSnapshot::read(&fixture.target.bridge)?;
	fixture
		.metadata
		.require_with_security(&metadata, &security)?;
	let current = fixture
		.target
		.snapshot(&fixture.target.bridge)
		.map_err(io::Error::other)?;
	assert_eq!(current.bytes(), bytes);
	assert_same_object(&fixture.opening, &current);
	Ok(())
}

fn native_conflict(error: &StorageError) -> Option<i32> {
	let StorageError::Io { source, .. } = error else {
		return None;
	};
	source.raw_os_error().filter(|&code| {
		code == ERROR_SHARING_VIOLATION.cast_signed()
			|| code == ERROR_TRANSACTIONAL_CONFLICT.cast_signed()
	})
}

fn abort_before_join(transaction: handle::Transaction, original: io::Error) -> io::Error {
	match transaction.rollback() {
		Ok(()) => io::Error::other(format!(
			"{original}; owned transaction rolled back before actor join"
		)),
		Err(cleanup) => io::Error::other(format!(
			"{original}; owned transaction rollback/drop before actor join failed: {cleanup}"
		)),
	}
}
