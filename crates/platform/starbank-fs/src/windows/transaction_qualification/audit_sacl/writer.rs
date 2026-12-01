//! Writer independently enters reduced authority; never opens an audit-security handle.
use super::{
	AFTER, BEFORE, PARTIAL, assert_same_object, handle, privilege,
	protocol::{self, Authorization, Case, Frame, Role, Stamp, reduced},
	seek_start,
};
use std::{
	error::Error,
	io::{self, Seek as _, Write as _},
	path::Path,
};

#[test]
#[ignore = "internal reduced writer: parent-owned fixture/nonce/job/START required"]
fn audit_sacl_reduced_writer_worker() -> Result<(), Box<dyn Error>> {
	let (root, nonce) = protocol::environment()?;
	let frame = reduced(|| {
		privilege::require_reduced_security_disabled()?;
		eprintln!(
			"SACL transaction writer: independently reduced token verified; SeSecurityPrivilege disabled; no ACCESS_SYSTEM_SECURITY requested"
		);
		let auth = protocol::admit(&root, nonce)?;
		write(&root, auth)
	})?;
	// All writer handles and the reduced context have closed before its completion frame.
	protocol::emit(&frame)?;
	Ok(())
}

fn write(root: &Path, auth: Authorization) -> Result<Frame, Box<dyn Error>> {
	let expected = protocol::read_writer(root, &auth)?;
	let target = auth.target(root)?;
	let opening = target.snapshot(&target.bridge)?;
	if Stamp::of(&opening) != expected {
		return Err(io::Error::other(
			"SACL writer opening differs from observer-admitted full stamp",
		)
		.into());
	}
	assert_eq!(opening.bytes(), BEFORE);
	let transaction = handle::Transaction::begin()?;
	let mut writer = target.checked_writer(&transaction, opening.fingerprint())?;
	seek_start(&writer)?;
	let prepared = match auth.case {
		Case::Commit => AFTER,
		Case::Rollback => PARTIAL,
	};
	writer.write_all(prepared)?;
	assert_eq!(writer.stream_position()?, prepared.len() as u64);
	handle::finish_at_cursor(&writer)?;
	writer.sync_all()?;
	let inside = target.snapshot(&writer)?;
	assert_eq!(inside.bytes(), prepared);
	assert_same_object(&opening, &inside);
	assert_eq!(target.snapshot(&target.bridge)?.bytes(), BEFORE);
	drop(writer);
	let role = match auth.case {
		Case::Commit => {
			transaction.commit()?;
			Role::WriterCommitted
		}
		Case::Rollback => {
			transaction.rollback()?;
			Role::WriterRolledBack
		}
	};
	let strict = target.scope.open_file(&target.leaf)?;
	let current = target.snapshot(&strict)?;
	assert_same_object(&opening, &current);
	match auth.case {
		Case::Commit => assert_eq!(current.bytes(), AFTER),
		Case::Rollback => {
			assert_eq!(current.bytes(), BEFORE);
			assert_eq!(current.fingerprint(), opening.fingerprint());
		}
	}
	privilege::require_reduced_security_disabled()?;
	eprintln!(
		"SACL reduced writer {:?}: native transaction completed and fresh exact bytes/identity verified",
		auth.case
	);
	Ok(Frame {
		authorization: auth,
		role,
		stamp: Stamp::of(&current),
	})
}
