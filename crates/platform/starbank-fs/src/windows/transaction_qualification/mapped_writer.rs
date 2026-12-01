//! Writable section retained after its original data handle closes; no active mapped writes.
//!
//! Two fresh owned NTFS fixtures: real one-byte mapped control and an UNWRITTEN trial.
//! Only direct TxF-open32/6800 qualifies refusal. Unexpected admission is rolled back,
//! then the child releases/reaps and the full opening source/metadata must remain exact
//! before this narrow qualification fails. No data preparation, EOF call, broad1224
//! allowlist, active pointer-mutation race or production replacement change is included.
//!
//! https://learn.microsoft.com/windows/win32/api/winbase/nf-winbase-createfiletransactedw
//! https://learn.microsoft.com/windows/win32/api/memoryapi/nf-memoryapi-createfilemappingw
//! https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-setendoffile

mod mapping;
mod protocol;
mod worker;

use std::{error::Error, io, path::Path};
use windows_sys::Win32::Foundation::{ERROR_SHARING_VIOLATION, ERROR_TRANSACTIONAL_CONFLICT};

use super::{
	BANK_NAME, BEFORE, DirectoryScope, FileSnapshot, Identity, MAX_BYTES, NO_REPARSE_OR_RECALL,
	StorageError, TxTarget, assert_same_object, handle,
	metadata::{Fixture, MetadataSnapshot},
	prepare_reduced_fixture, with_reduced_token,
};
use crate::windows::process_test_io::{GracefulFrames, Launch, Worker};
use protocol::{Authorization, Case, Frame, Role};

const MARKER_BYTE: u8 = b'!';
const WORKER_TEST: &str =
	"windows::transaction_qualification::mapped_writer::worker::owned_writable_mapping_worker";
const MAX_STDOUT_BYTES: usize = 4_096;
const MAX_STDOUT_LINES: usize = 8;

enum Attempt {
	DirectRefusal(i32),
	UnexpectedAdmission,
}

#[test]
#[ignore = "requires native Windows with ordinary local NTFS; mapped access is isolated in owned child"]
fn local_ntfs_writable_mapping_without_original_handle_refuses_transactional_open()
-> Result<(), Box<dyn Error>> {
	for case in [Case::Control, Case::Trial] {
		let temporary = tempfile::Builder::new()
			.prefix(protocol::ROOT_PREFIX)
			.tempdir()?;
		let root = prepare_reduced_fixture(&temporary)?;
		qualify(&root, case)?;
		temporary.close()?;
	}
	Ok(())
}

fn qualify(root: &Path, case: Case) -> io::Result<()> {
	let (fixture, authorization) = protocol::reduced(|| {
		let fixture = Fixture::seed(root, protocol::SOURCE_DIRECTORY)?;
		let scope = DirectoryScope::open_parent(root)?;
		let authorization = Authorization::create(scope.identity, case, &fixture.opening)?;
		protocol::write_authorization(root, &authorization)?;
		Ok((fixture, authorization))
	})?;
	// Supervisor never impersonates while spawning/reaping; actor creates its own reduced token.
	let mut child =
		Worker::<Frame>::spawn_graceful(root, &authorization.nonce, launch(), GracefulFrames::Two)?;
	validate(&child.ready()?, &authorization, Role::MappingReady)?;
	let attempted = match case {
		Case::Control => None,
		Case::Trial => Some(protocol::reduced(|| Ok(attempt(&fixture)?))),
	};
	match &attempted {
		Some(Ok(Attempt::UnexpectedAdmission)) => eprintln!(
			"TxF unwritten mapping trial: unexpected writer admission qualified=false; rollback confirmed, release/reap/unchanged proof pending"
		),
		Some(Err(error)) => eprintln!(
			"TxF unwritten mapping trial: qualified=false; release/reap/unchanged proof pending after operation error: {error}"
		),
		None | Some(Ok(Attempt::DirectRefusal(_))) => {}
	}
	// Even unexpected admission/rollback failure gets no data preparation or truncation.
	// The attempted transaction has closed before the view is released, and any proof runs
	// after explicit normal child exit/reap and joined bounded stdout-reader completion.
	let (gate, role) = match case {
		Case::Control => (protocol::CONTROL_BYTE, Role::ControlReleased),
		Case::Trial => (protocol::RELEASE_BYTE, Role::TrialReleased),
	};
	child.send_gate(gate)?;
	validate(&child.ready()?, &authorization, role)?;
	child.finish()?;
	protocol::reduced(|| Ok(strict(&fixture, case)?))?;
	match attempted {
		None => eprintln!(
			"TxF writable mapping control: independently reduced child changed exact first byte after original data handle closed; FlushView/unmap/section close, normal reap and fresh bytes/selected metadata verified; no timestamp/power-loss assumption"
		),
		Some(Ok(Attempt::DirectRefusal(code))) => eprintln!(
			"TxF unwritten writable mapping: original data handle closed, direct TxF-open native_error={code}; confirmed rollback then child release/reap and exact source fingerprint/rich metadata verified; qualified=true replacement_completed=false"
		),
		Some(Ok(Attempt::UnexpectedAdmission)) => {
			return Err(io::Error::other(
				"TxF unexpectedly admitted an existing writable section; rollback/release/reap and unchanged proof passed, but narrow mapping qualification=false",
			));
		}
		Some(Err(error)) => return Err(error),
	}
	Ok(())
}

fn attempt(fixture: &Fixture) -> io::Result<Attempt> {
	let transaction = handle::Transaction::begin().map_err(|error| phase("begin", error))?;
	let opened = transaction.open_writer(&fixture.target.volume_path);
	let outcome = match opened {
		Err(error) => match direct_conflict(&error) {
			Some(code) => Ok(Attempt::DirectRefusal(code)),
			None => Err(phase(
				"unexpected direct open failure (not a qualified refusal)",
				error,
			)),
		},
		Ok(writer) => {
			// Deliberately no write, seek, EOF, flush or mapped concurrent pointer access.
			drop(writer);
			Ok(Attempt::UnexpectedAdmission)
		}
	};
	transaction
		.rollback()
		.map_err(|error| phase("rollback after raw open attempt", error))?;
	outcome
}

fn strict(fixture: &Fixture, case: Case) -> io::Result<()> {
	let target = &fixture.target;
	let strict = target
		.scope
		.open_file(&target.leaf)
		.map_err(io::Error::other)?;
	let current = target.snapshot(&strict).map_err(io::Error::other)?;
	assert_same_object(&fixture.opening, &current);
	let metadata = MetadataSnapshot::read(&strict)?;
	match case {
		Case::Control => {
			let mut expected = BEFORE.to_vec();
			expected[0] = MARKER_BYTE;
			assert_eq!(current.bytes(), expected);
			fixture
				.metadata
				.require_preserved(&metadata, fixture.metadata.basic_marker())?;
		}
		Case::Trial => {
			assert_eq!(current.bytes(), BEFORE);
			assert_eq!(current.fingerprint(), fixture.opening.fingerprint());
			assert_eq!(metadata, fixture.metadata);
		}
	}
	Ok(())
}

fn validate(frame: &Frame, expected: &Authorization, role: Role) -> io::Result<()> {
	if &frame.authorization != expected || frame.role != role {
		return Err(io::Error::other(
			"mapped child exact nonce/role/identity authorization differs",
		));
	}
	Ok(())
}

fn direct_conflict(error: &StorageError) -> Option<i32> {
	let StorageError::Io { source, .. } = error else {
		return None;
	};
	source.raw_os_error().filter(|&code| {
		code == ERROR_SHARING_VIOLATION.cast_signed()
			|| code == ERROR_TRANSACTIONAL_CONFLICT.cast_signed()
	})
}

fn phase(operation: &'static str, error: impl std::fmt::Display) -> io::Error {
	io::Error::other(format!("mapped trial {operation}: {error}"))
}

fn launch() -> Launch {
	Launch {
		worker_test: WORKER_TEST,
		fixture_env: protocol::FIXTURE_ENV,
		nonce_env: protocol::NONCE_ENV,
		frame_prefix: protocol::FRAME_PREFIX,
		start_byte: protocol::START_BYTE,
		max_frame_bytes: protocol::MAX_FRAME_BYTES,
		max_stdout_bytes: MAX_STDOUT_BYTES,
		max_stdout_lines: MAX_STDOUT_LINES,
	}
}
