//! Ordinary FILE_WRITE_ATTRIBUTES admission while a TxF writer is closed but active.
//!
//! Separate reduced-token actors change only basic metadata on the held synthetic file.
//! Successful independent changes must survive commit. Exact sharing/transaction conflicts
//! are measured separately at open and set; they are not assumed from data-write probes.
//! No production writes, privilege changes, SACL or durability qualification.
//!
//! https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-setfileinformationbyhandle
//! https://learn.microsoft.com/windows/win32/fileio/txf-basic-concepts

use std::{
	error::Error,
	ffi::OsStr,
	fs::File,
	io::{self, Seek as _, Write},
	os::windows::io::AsRawHandle as _,
	path::Path,
	sync::mpsc,
	thread,
	time::Duration,
};

use cap_primitives::fs::{OpenOptions, OpenOptionsExt as _};
use windows_sys::Win32::{
	Foundation::{ERROR_SHARING_VIOLATION, ERROR_TRANSACTIONAL_CONFLICT},
	Storage::FileSystem::{
		FILE_ATTRIBUTE_NOT_CONTENT_INDEXED, FILE_BASIC_INFO, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
		FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES, FileBasicInfo, SYNCHRONIZE,
		SetFileInformationByHandle,
	},
};

use super::{
	AFTER, BEFORE, FileSnapshot, Identity, NO_REPARSE_OR_RECALL, TxTarget, assert_same_object,
	handle,
	metadata::{BasicMarker, Fixture, MetadataSnapshot},
	prepare_reduced_fixture, seek_start, with_reduced_token,
};

const ACTOR_TIMEOUT: Duration = Duration::from_secs(15);
const SECONDS_PER_DAY: i64 = 86_400;
const DAYS_PER_SENTINEL_YEAR: i64 = 365;
const FILETIME_TICKS_PER_SECOND: i64 = 10_000_000;
const CREATION_DELTA: i64 = DAYS_PER_SENTINEL_YEAR * SECONDS_PER_DAY * FILETIME_TICKS_PER_SECOND;

#[derive(Debug, PartialEq, Eq)]
enum ActorResult {
	OpenRefused(i32),
	SetRefused(i32),
	Written(BasicMarker),
}

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_transactional_metadata_actor_preserves_or_refuses_external_change()
-> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(move || {
		let fixture = Fixture::seed(&root, "metadata-actor-control")?;
		bridge_only_control(&fixture)?;
		let fixture = Fixture::seed(&root, "metadata-actor-transaction")?;
		active_transaction(&fixture)?;
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

fn changed_marker(original: BasicMarker) -> io::Result<BasicMarker> {
	Ok(BasicMarker {
		created: original
			.created
			.checked_add(CREATION_DELTA)
			.ok_or_else(|| io::Error::other("metadata actor creation sentinel overflow"))?,
		attributes: original.attributes ^ FILE_ATTRIBUTE_NOT_CONTENT_INDEXED,
	})
}

fn bridge_only_control(fixture: &Fixture) -> Result<(), Box<dyn Error>> {
	let expected = changed_marker(fixture.metadata.basic_marker())?;
	assert_eq!(
		run_actor(&fixture.target, expected)?,
		ActorResult::Written(expected)
	);
	let observed = MetadataSnapshot::read(&fixture.target.bridge)?;
	assert_eq!(observed.basic_marker(), expected);
	fixture.metadata.require_preserved(&observed, expected)?;
	let source = fixture.target.snapshot(&fixture.target.bridge)?;
	assert_eq!(source.bytes(), BEFORE);
	assert_same_object(&fixture.opening, &source);
	eprintln!("TxF metadata actor: bridge-only reduced-token open/set/readback control passed");
	Ok(())
}

fn active_transaction(fixture: &Fixture) -> Result<(), Box<dyn Error>> {
	let target = &fixture.target;
	let original = fixture.metadata.basic_marker();
	let external = changed_marker(original)?;
	let transaction = at_phase(
		"prepare active transaction",
		prepared_transaction(target, &fixture.opening),
	)?;
	// Exact gate: writer is closed; transaction and ordinary bridge still live.
	let result = at_phase("active transaction actor", run_actor(target, external))?;
	eprintln!("TxF metadata actor: closed-writer active transaction result={result:?}");
	let expected = match result {
		ActorResult::Written(marker) => marker,
		ActorResult::OpenRefused(_) | ActorResult::SetRefused(_) => original,
	};
	let before_commit = at_phase(
		"active precommit full metadata snapshot",
		MetadataSnapshot::read(&target.bridge),
	)?;
	assert_eq!(before_commit.basic_marker(), expected);
	fixture
		.metadata
		.require_preserved(&before_commit, expected)
		.map_err(|error| {
			io::Error::other(format!("active precommit metadata comparison: {error}"))
		})?;
	assert_eq!(
		at_phase(
			"active precommit ordinary bytes snapshot",
			target.snapshot(&target.bridge)
		)?
		.bytes(),
		BEFORE
	);
	at_phase("commit after metadata actor", transaction.commit())?;
	let strict = at_phase(
		"postcommit strict reader open",
		target.scope.open_file(&target.leaf),
	)?;
	let current = at_phase("postcommit strict bytes snapshot", target.snapshot(&strict))?;
	assert_eq!(current.bytes(), AFTER);
	assert_same_object(&fixture.opening, &current);
	let metadata = at_phase(
		"postcommit strict full metadata snapshot",
		MetadataSnapshot::read(&strict),
	)?;
	fixture
		.metadata
		.require_preserved(&metadata, expected)
		.map_err(|error| {
			io::Error::other(format!(
				"unsupported concurrent metadata preservation after commit: {error}"
			))
		})?;
	drop(strict);
	if !matches!(result, ActorResult::Written(_)) {
		// A refusal must be temporary, not an unusable actor or fixture permission.
		let released_marker = changed_marker(metadata.basic_marker())?;
		assert_eq!(
			at_phase(
				"released postcommit actor",
				run_actor(target, released_marker)
			)?,
			ActorResult::Written(released_marker)
		);
		let after = at_phase(
			"released actor full metadata snapshot",
			MetadataSnapshot::read(&target.bridge),
		)?;
		assert_eq!(after.basic_marker(), released_marker);
		fixture
			.metadata
			.require_preserved(&after, released_marker)?;
		assert_eq!(
			at_phase(
				"released actor ordinary bytes snapshot",
				target.snapshot(&target.bridge)
			)?
			.bytes(),
			AFTER
		);
	}
	eprintln!(
		"TxF metadata actor: exact bytes/identity and supported metadata verified after commit; no metadata restored"
	);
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

fn run_actor(target: &TxTarget, marker: BasicMarker) -> io::Result<ActorResult> {
	// A cloned held directory handle never re-resolves an ambient pathname.
	let parent = target.scope.parent.try_clone()?;
	let parent_id = target.scope.identity;
	let source_id = Identity::read(&target.bridge).map_err(io::Error::other)?;
	let leaf = target.leaf.clone();
	let (sender, receiver) = mpsc::sync_channel(1);
	thread::scope(|scope| {
		let worker = scope.spawn(move || {
			let mut receipt = None;
			let outcome = with_reduced_token(|| {
				receipt = Some(metadata_actor(
					&parent, parent_id, source_id, &leaf, marker,
				)?);
				Ok(())
			})
			.and_then(|()| {
				receipt.ok_or_else(|| io::Error::other("metadata actor omitted result"))
			});
			let _ = sender.send(outcome);
		});
		let result = receiver
			.recv_timeout(ACTOR_TIMEOUT)
			.map_err(|error| io::Error::other(format!("metadata actor completion gate: {error}")));
		// Join even after a channel timeout. Native synchronous calls have no deadline;
		// the owning CI job supplies the outer bound, with no detached fixture actor.
		worker
			.join()
			.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
		result?
	})
}

fn metadata_actor(
	parent: &File,
	parent_id: Identity,
	source_id: Identity,
	leaf: &OsStr,
	marker: BasicMarker,
) -> io::Result<ActorResult> {
	if Identity::read(parent).map_err(io::Error::other)? != parent_id {
		return Err(io::Error::other("metadata actor parent identity changed"));
	}
	let mut options = OpenOptions::new();
	options
		.access_mode(FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES | SYNCHRONIZE)
		.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
		.custom_flags(NO_REPARSE_OR_RECALL);
	let file = match cap_primitives::fs::open(parent, Path::new(leaf), &options) {
		Ok(file) => file,
		Err(error) => {
			return at_phase("actor metadata-only open", conflict(error))
				.map(ActorResult::OpenRefused);
		}
	};
	if Identity::read(&file).map_err(io::Error::other)? != source_id {
		return Err(io::Error::other("metadata actor source identity changed"));
	}
	let basic = FILE_BASIC_INFO {
		CreationTime: marker.created,
		FileAttributes: marker.attributes,
		..Default::default()
	};
	// SAFETY: the synchronous owned fixture handle has FILE_WRITE_ATTRIBUTES; the
	// initialized SDK structure remains live, with zero fields leaving other times unchanged.
	let result = unsafe {
		SetFileInformationByHandle(
			file.as_raw_handle(),
			FileBasicInfo,
			(&raw const basic).cast(),
			u32::try_from(size_of::<FILE_BASIC_INFO>()).map_err(io::Error::other)?,
		)
	};
	if result == 0 {
		let error = io::Error::last_os_error();
		return at_phase("actor FileBasicInfo set", conflict(error)).map(ActorResult::SetRefused);
	}
	// SAFETY: FileBasicInfo initializes the matching SDK structure through this live file.
	let observed = at_phase("actor FileBasicInfo readback", unsafe {
		crate::windows::query::<FILE_BASIC_INFO>(&file, FileBasicInfo)
	})?;
	let observed = BasicMarker {
		created: observed.CreationTime,
		attributes: observed.FileAttributes,
	};
	if observed != marker
		|| Identity::read(parent).map_err(io::Error::other)? != parent_id
		|| Identity::read(&file).map_err(io::Error::other)? != source_id
	{
		return Err(io::Error::other(
			"metadata actor successful set did not retain exact readback and identity",
		));
	}
	drop(file);
	Ok(ActorResult::Written(observed))
}

fn conflict(error: io::Error) -> io::Result<i32> {
	match error.raw_os_error() {
		Some(code)
			if code == ERROR_SHARING_VIOLATION.cast_signed()
				|| code == ERROR_TRANSACTIONAL_CONFLICT.cast_signed() =>
		{
			Ok(code)
		}
		_ => Err(io::Error::other(format!(
			"unsupported metadata actor failure: {error}"
		))),
	}
}

fn at_phase<T, E: std::fmt::Display>(phase: &'static str, result: Result<T, E>) -> io::Result<T> {
	result.map_err(|error| io::Error::other(format!("TxF metadata actor phase={phase}: {error}")))
}
