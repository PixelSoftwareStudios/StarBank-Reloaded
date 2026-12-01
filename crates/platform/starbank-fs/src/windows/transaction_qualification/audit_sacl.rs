//! Nonempty audit-SACL preservation: isolated observer privilege, independently reduced TxF writer.
//!
//! Acceptance: two fresh owned NTFS fixtures, confirmed commit and rollback. Only a separate
//! observer child may enable an already-present SeSecurityPrivilege on its duplicate thread
//! token. It seeds and independently reads one protected success/failure audit ACE; closes
//! every handle/token context before readiness; keeps raw ACL/SID bytes solely in memory.
//! The separately reduced writer receives no privileged handle. Parent resumes observation
//! only after writer normal exit/reap. Fresh reads require same IDs, exact audit ACE/control
//! and selected rich metadata. Missing privilege/nonempty seedability is failure, never skip.
//! No product privilege, account-right assignment, elevation, audit policy/log access,
//! concurrent SACL actors, arbitrary SACL categories or power-loss qualification.

mod observer;
mod privilege;
mod protocol;
mod snapshot;
mod writer;

use super::{
	AFTER, BANK_NAME, BEFORE, DirectoryScope, FileSnapshot, Identity, NO_REPARSE_OR_RECALL,
	PARTIAL, TxTarget, assert_same_object, handle, metadata, prepare_reduced_fixture, seek_start,
	with_reduced_token,
};
use crate::windows::process_test_io::{GracefulFrames, Launch, Worker};
use protocol::{Authorization, Case, Frame, Role, WriterAuthorization, reduced};
use std::{error::Error, io, path::Path};

const OBSERVER_TEST: &str =
	"windows::transaction_qualification::audit_sacl::observer::audit_sacl_observer_worker";
const WRITER_TEST: &str =
	"windows::transaction_qualification::audit_sacl::writer::audit_sacl_reduced_writer_worker";
const MAX_STDOUT_BYTES: usize = 4_096;
const MAX_STDOUT_LINES: usize = 8;

fn launch(worker_test: &'static str) -> Launch {
	Launch {
		worker_test,
		fixture_env: protocol::FIXTURE_ENV,
		nonce_env: protocol::NONCE_ENV,
		frame_prefix: protocol::FRAME_PREFIX,
		start_byte: protocol::START_BYTE,
		max_frame_bytes: protocol::MAX_FRAME_BYTES,
		max_stdout_bytes: MAX_STDOUT_BYTES,
		max_stdout_lines: MAX_STDOUT_LINES,
	}
}

#[test]
#[ignore = "hosted native NTFS fixture requires observer token with existing SeSecurityPrivilege"]
fn local_ntfs_transactional_audit_sacl_commit_and_rollback() -> Result<(), Box<dyn Error>> {
	for case in [Case::Commit, Case::Rollback] {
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
	let auth = reduced(|| {
		let fixture = metadata::Fixture::seed(root, protocol::SOURCE_DIRECTORY)?;
		let scope = DirectoryScope::open_parent(root)?;
		let mut nonce = [0; protocol::NONCE_BYTES];
		getrandom::fill(&mut nonce).map_err(|error| io::Error::other(error.to_string()))?;
		let auth = Authorization::new(nonce, case, scope.identity, &fixture.target)?;
		protocol::write_json(root, &auth, protocol::AUTHORIZATION, &auth)?;
		Ok(auth)
	})?;
	// No fixture/source/token handle crosses into this unchanged supervisor context.
	let mut observer = Worker::<Frame>::spawn_graceful(
		root,
		&auth.nonce,
		launch(OBSERVER_TEST),
		GracefulFrames::Two,
	)?;
	let seeded = observer.ready()?;
	validate(&seeded, &auth, Role::ObserverSeeded, BEFORE)?;
	reduced(|| {
		protocol::write_json(
			root,
			&auth,
			protocol::WRITER_AUTHORIZATION,
			&WriterAuthorization {
				authorization: auth.clone(),
				opening: seeded.stamp,
			},
		)?;
		Ok(())
	})?;
	let mut writer = Worker::<Frame>::spawn_graceful(
		root,
		&auth.nonce,
		launch(WRITER_TEST),
		GracefulFrames::One,
	)?;
	let written = writer.ready()?;
	let (role, bytes) = match case {
		Case::Commit => (Role::WriterCommitted, AFTER),
		Case::Rollback => (Role::WriterRolledBack, BEFORE),
	};
	validate(&written, &auth, role, bytes)?;
	if case == Case::Rollback && written.stamp != seeded.stamp {
		return Err(io::Error::other(
			"SACL rollback writer full stamp differs from opening",
		));
	}
	assert!(
		writer.finish()?.success(),
		"writer must exit/reap normally before observer can reopen audit handles"
	);
	observer.send_gate(protocol::OBSERVE_BYTE)?;
	let verified = observer.ready()?;
	validate(&verified, &auth, Role::ObserverVerified, bytes)?;
	if verified.stamp != written.stamp {
		return Err(io::Error::other(
			"SACL independent observer/writer full stamp differs",
		));
	}
	assert!(
		observer.finish()?.success(),
		"observer must complete, revert and reap normally"
	);
	eprintln!(
		"TxF audit SACL {case:?}: actual nonempty audit ACE/control preserved under independently reduced writer; observer-only duplicate-token privilege, both children reaped; no product privilege/power-loss claim"
	);
	Ok(())
}

fn validate(frame: &Frame, expected: &Authorization, role: Role, bytes: &[u8]) -> io::Result<()> {
	if &frame.authorization != expected || frame.role != role {
		return Err(io::Error::other(
			"audit child role/nonce/identity frame mismatch",
		));
	}
	frame.stamp.require_bytes(bytes)
}
