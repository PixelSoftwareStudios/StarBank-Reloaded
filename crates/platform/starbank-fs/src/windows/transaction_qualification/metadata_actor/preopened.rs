//! Ordinary FILE_WRITE_ATTRIBUTES handle opened BEFORE TxF, retained through its outcome.
//!
//! Fresh control must set/read the existing creation+attribute marker under a separately
//! reduced token. Prewrite refusal requires exact opening bytes/fingerprint/full selected
//! metadata before the same-handle released control. Admitted writers prepare/close before
//! the actor set. ANY active mutation immediately records qualified=false and fails strict
//! qualification, even if retained by commit. Never restore metadata or enable privileges.
//! Channels use bounded gates; error/timeout ends the transaction before actor join.
//!
//! https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-setfileinformationbyhandle
//! https://learn.microsoft.com/windows/win32/fileio/txf-basic-concepts

mod actor;
mod marker;

use super::{
	AFTER, BEFORE, BasicMarker, FileSnapshot, Fixture, MetadataSnapshot, TxTarget,
	assert_same_object, changed_marker, handle, prepare_reduced_fixture, seek_start,
	with_reduced_token,
};
use crate::StorageError;
use marker::SetResult;
use std::{
	error::Error,
	fs::File,
	io::{self, Seek as _, Write as _},
};
use windows_sys::Win32::Foundation::{ERROR_SHARING_VIOLATION, ERROR_TRANSACTIONAL_CONFLICT};

#[derive(Debug)]
enum Observation {
	PrewriteRefusal {
		code: i32,
	},
	ActiveSetExclusion {
		code: i32,
	},
	UnsupportedMutation {
		marker_survived: bool,
		selected_metadata_consistent: bool,
	},
}
impl Observation {
	fn qualified(&self) -> bool {
		!matches!(self, Self::UnsupportedMutation { .. })
	}
	fn report(&self) {
		match self {
			Self::PrewriteRefusal { code } => eprintln!(
				"TxF preopened attribute actor: boundary=prewrite_refusal native_error={code} qualified=true replacement_completed=false"
			),
			Self::ActiveSetExclusion { code } => eprintln!(
				"TxF preopened attribute actor: boundary=active_set_exclusion native_error={code} qualified=true replacement_completed=true"
			),
			Self::UnsupportedMutation {
				marker_survived,
				selected_metadata_consistent,
			} => eprintln!(
				"TxF preopened attribute actor: boundary=unsupported_mutation qualified=false marker_survived={marker_survived} selected_metadata_consistent={selected_metadata_consistent}"
			),
		}
	}
}

#[test]
#[ignore = "native NTFS diagnostic; any active mutation fails strict qualification"]
fn local_ntfs_transactional_preopened_attribute_actor_refuses_or_reports_mutation()
-> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(move || {
		let control = Fixture::seed(&root, "preopened-attributes-control")?;
		actor::with_actor(&control.target, control.metadata.basic_marker(), |actor| {
			released_control(&control, actor, BEFORE)
		})?;
		eprintln!(
			"TxF preopened attribute actor: independently reduced bridge-only exact set/readback control passed; no privileges enabled"
		);
		let fixture = Fixture::seed(&root, "preopened-attributes-transaction")?;
		let observed =
			actor::with_actor(&fixture.target, fixture.metadata.basic_marker(), |actor| {
				active(&fixture, actor)
			})?;
		observed.report();
		if !observed.qualified() {
			return Err(io::Error::other(
				"preopened attribute diagnostic qualified=false; active metadata mutation remains unsupported",
			)
			.into());
		}
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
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
					"attribute probe unexpected writer admission failure: {error}"
				))
			})?;
			unchanged_before_write(fixture)?;
			released_control(fixture, actor, BEFORE)?;
			return Ok(Observation::PrewriteRefusal { code });
		}
	};
	let prepared = prepare(target, &fixture.opening, &writer);
	drop(writer);
	if let Err(error) = prepared {
		return Err(abort_before_join(transaction, error));
	}
	let requested = match changed_marker(fixture.metadata.basic_marker()) {
		Ok(marker) => marker,
		Err(error) => return Err(abort_before_join(transaction, error)),
	};
	// Exact set cut: checked writer is closed, actor's ordinary handle and TxF remain live.
	let result = match actor.set(requested) {
		Ok(result) => result,
		Err(error) => return Err(abort_before_join(transaction, error)),
	};
	if matches!(&result, SetResult::Applied(_)) {
		eprintln!(
			"TxF preopened attribute actor: boundary=unsupported_mutation qualified=false commit_observation=pending"
		);
	}
	eprintln!(
		"TxF preopened attribute actor: active set completed before commit result={result:?}"
	);
	// No commit retry or post-attempt rollback. Consuming commit drops the owned handle
	// before any error returns to the actor join; production replacement remains disabled.
	transaction
		.commit()
		.map_err(|error| io::Error::other(format!("preopened attribute commit: {error}")))?;
	let strict = target
		.scope
		.open_file(&target.leaf)
		.map_err(io::Error::other)?;
	let current = target.snapshot(&strict).map_err(io::Error::other)?;
	assert_eq!(current.bytes(), AFTER);
	assert_same_object(&fixture.opening, &current);
	let metadata = MetadataSnapshot::read(&strict)?;
	drop(strict);
	match result {
		SetResult::Refused(code) => {
			fixture
				.metadata
				.require_preserved(&metadata, fixture.metadata.basic_marker())?;
			released_control(fixture, actor, AFTER)?;
			Ok(Observation::ActiveSetExclusion { code })
		}
		SetResult::Applied(marker) => Ok(Observation::UnsupportedMutation {
			marker_survived: metadata.basic_marker() == marker,
			selected_metadata_consistent: fixture
				.metadata
				.require_preserved(&metadata, marker)
				.is_ok(),
		}),
	}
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
	// Derive from actual current fields so a postcommit control preserves ARCHIVE.
	let before = MetadataSnapshot::read(&fixture.target.bridge)?;
	let expected = changed_marker(before.basic_marker())?;
	let SetResult::Applied(marker) = actor.set(expected)? else {
		return Err(io::Error::other(
			"same preopened attribute handle must set after transaction ends",
		));
	};
	assert_eq!(marker, expected);
	let after = MetadataSnapshot::read(&fixture.target.bridge)?;
	fixture.metadata.require_preserved(&after, expected)?;
	assert_eq!(after.basic_marker(), expected);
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
			"{original}; owned transaction rolled back before attribute actor join"
		)),
		Err(cleanup) => io::Error::other(format!(
			"{original}; owned transaction rollback/drop before attribute actor join failed: {cleanup}"
		)),
	}
}
