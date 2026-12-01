//! Native preopened EA actor on owned reduced-token NTFS fixtures.
//!
//! A fresh marker control and the same handle after TxF release must succeed.
//! Active set success or changed EAs disqualify the probe. Only observed
//! exclusion with exact readback can qualify this synthetic profile.

use std::{
	error::Error,
	fs::File,
	io::{self, Seek as _, Write as _},
};

use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_ARCHIVE;

use crate::{FileSnapshot, StorageError};

use super::super::super::{
	AFTER, BEFORE, TxTarget, assert_same_object, handle, prepare_reduced_fixture, seek_start,
	with_reduced_token,
};
use super::super::{Fixture, MetadataSnapshot};
use super::{EaSnapshot, SetReport, marked_snapshot, read};

#[path = "preopened_actor/actor.rs"]
mod actor;
#[path = "preopened_actor/postlock.rs"]
mod postlock;
#[path = "preopened_actor/prewrite_bridge.rs"]
mod prewrite_bridge;

#[test]
#[ignore = "native NTFS diagnostic; an active EA write deliberately fails strict qualification"]
fn local_ntfs_transactional_preopened_ea_actor_refuses_change() -> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(move || {
		let control = Fixture::seed(&root, "preopened-ea-control")?;
		fresh_control(&control)?;
		eprintln!("TxF preopened EA actor: fresh bridge-only marker control passed");

		let active = Fixture::seed(&root, "preopened-ea-transaction")?;
		actor::with_actor(&active.target, &active.metadata.ea, |actor| {
			qualify(&active, actor)
		})?;
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

fn fresh_control(control: &Fixture) -> io::Result<()> {
	actor::with_actor(&control.target, &control.metadata.ea, |actor| {
		require_ordinary_marker(control, actor, BEFORE)
	})
}

fn qualify(fixture: &Fixture, actor: &actor::Client) -> io::Result<()> {
	let target = &fixture.target;
	let transaction = handle::Transaction::begin().map_err(io::Error::other)?;
	let writer = match transaction.open_writer(&target.volume_path) {
		Ok(writer) => writer,
		Err(error) => {
			let native = writer_open_conflict(&error);
			transaction.rollback().map_err(io::Error::other)?;
			let native = native
				.ok_or_else(|| io::Error::other(format!("unexpected TxF writer open: {error}")))?;
			let (current, metadata) = strict_view(target)?;
			assert_eq!(current.bytes(), BEFORE);
			assert_eq!(current.fingerprint(), fixture.opening.fingerprint());
			assert_eq!(metadata, fixture.metadata);
			require_ordinary_marker(fixture, actor, BEFORE)?;
			eprintln!(
				"TxF preopened EA actor: boundary=prewrite_refusal win32={native} qualified=true replacement_completed=false"
			);
			return Ok(());
		}
	};
	let prepared = target
		.require_expected(&writer, fixture.opening.fingerprint())
		.map_err(io::Error::other)
		.and_then(|()| prepare(target, &fixture.opening, &writer));
	drop(writer);
	if let Err(error) = prepared {
		return Err(abort_before_join(transaction, error));
	}

	// TxF remains active, with its checked data writer closed. The EA handle was
	// opened by the independent reduced actor before the transaction began.
	let report = match actor.set(actor::Purpose::Active) {
		Ok(report) => report,
		Err(error) => return Err(abort_before_join(transaction, error)),
	};
	eprintln!("TxF preopened EA actor: active set {report}");
	let checked = check_active_view(fixture, report);
	if let Err(error) = checked {
		return Err(abort_before_join(transaction, error));
	}

	commit_preserving(fixture, transaction)?;
	require_ordinary_marker(fixture, actor, AFTER)?;
	eprintln!(
		"TxF preopened EA actor: boundary=active_set_exclusion {report} qualified=true replacement_completed=true"
	);
	Ok(())
}

fn check_active_view(fixture: &Fixture, report: SetReport) -> io::Result<()> {
	require_active_eas(fixture)?;
	if report.returned_success() {
		return Err(io::Error::other(
			"active EA set returned success without a visible marker",
		));
	}
	if !report.refused_by_conflict() {
		return Err(io::Error::other(format!(
			"unexpected active EA set outcome: {report}"
		)));
	}
	require_active_source_view(fixture)
}

fn require_active_eas(fixture: &Fixture) -> io::Result<()> {
	let active = read(&fixture.target.bridge)?;
	if active != fixture.metadata.ea {
		eprintln!("TxF EA actor: boundary=unsupported_ea_mutation qualified=false");
		eprintln!(
			"TxF EA actor: changed EA set has exact_marker={}",
			active == marked_snapshot(&fixture.metadata.ea)?
		);
		return Err(io::Error::other("active ordinary EAs changed"));
	}
	Ok(())
}

fn require_active_source_view(fixture: &Fixture) -> io::Result<()> {
	let target = &fixture.target;
	let streams = fixture
		.metadata
		.require_active_view(&target.bridge, fixture.metadata.basic_marker())?;
	eprintln!("TxF EA actor: active named-stream observation={streams:?}");
	let current = target.snapshot(&target.bridge).map_err(io::Error::other)?;
	assert_eq!(current.bytes(), BEFORE);
	assert_same_object(&fixture.opening, &current);
	Ok(())
}

fn commit_preserving(fixture: &Fixture, transaction: handle::Transaction) -> io::Result<()> {
	// Consumption closes the owned transaction handle on error as well as success.
	transaction.commit().map_err(io::Error::other)?;
	let (current, metadata) = strict_view(&fixture.target)?;
	assert_eq!(current.bytes(), AFTER);
	assert_same_object(&fixture.opening, &current);
	fixture
		.metadata
		.require_preserved(&metadata, fixture.metadata.basic_marker())
}

fn require_ordinary_marker(
	fixture: &Fixture,
	actor: &actor::Client,
	bytes: &[u8],
) -> io::Result<()> {
	let expected = marked_snapshot(&fixture.metadata.ea)?;
	let report = actor.set(actor::Purpose::Control)?;
	if !report.successful() {
		return Err(io::Error::other(format!(
			"ordinary EA marker control failed: {report}"
		)));
	}
	let (current, metadata) = strict_view(&fixture.target)?;
	assert_eq!(current.bytes(), bytes);
	assert_same_object(&fixture.opening, &current);
	require_with_eas(&fixture.metadata, &metadata, &expected)?;
	eprintln!("TxF preopened EA actor: ordinary marker and complete EA readback verified {report}");
	Ok(())
}

fn require_with_eas(
	baseline: &MetadataSnapshot,
	current: &MetadataSnapshot,
	expected: &EaSnapshot,
) -> io::Result<()> {
	// A successful EA operation may set ARCHIVE and update change time.
	if &current.ea != expected
		|| current.security != baseline.security
		|| current.streams != baseline.streams
		|| current.basic.created != baseline.basic.created
		|| current.basic.attributes & !FILE_ATTRIBUTE_ARCHIVE
			!= baseline.basic.attributes & !FILE_ATTRIBUTE_ARCHIVE
	{
		return Err(io::Error::other(
			"EA marker or unaffected selected metadata differs",
		));
	}
	Ok(())
}

fn strict_view(target: &TxTarget) -> io::Result<(FileSnapshot, MetadataSnapshot)> {
	let file = target
		.scope
		.open_file(&target.leaf)
		.map_err(io::Error::other)?;
	let snapshot = target.snapshot(&file).map_err(io::Error::other)?;
	let metadata = MetadataSnapshot::read(&file)?;
	Ok((snapshot, metadata))
}

fn prepare(target: &TxTarget, opening: &FileSnapshot, mut writer: &File) -> io::Result<()> {
	seek_start(writer).map_err(io::Error::other)?;
	writer.write_all(AFTER)?;
	assert_eq!(writer.stream_position()?, AFTER.len() as u64);
	handle::finish_at_cursor(writer).map_err(io::Error::other)?;
	writer.sync_all()?;
	let inside = target.snapshot(writer).map_err(io::Error::other)?;
	let outside = target.snapshot(&target.bridge).map_err(io::Error::other)?;
	assert_eq!(inside.bytes(), AFTER);
	assert_eq!(outside.bytes(), BEFORE);
	assert_same_object(opening, &inside);
	assert_same_object(opening, &outside);
	Ok(())
}

fn writer_open_conflict(error: &StorageError) -> Option<i32> {
	let StorageError::Io { source, .. } = error else {
		return None;
	};
	actor::open_conflict(source)
}

fn abort_before_join(transaction: handle::Transaction, original: io::Error) -> io::Error {
	match transaction.rollback() {
		Ok(()) => io::Error::other(format!(
			"{original}; owned transaction rolled back before actor join"
		)),
		Err(cleanup) => io::Error::other(format!(
			"{original}; owned rollback/drop before actor join failed: {cleanup}"
		)),
	}
}
