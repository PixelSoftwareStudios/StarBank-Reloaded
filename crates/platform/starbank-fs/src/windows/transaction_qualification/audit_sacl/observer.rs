//! Separate observer retains only owned snapshot data between seed/verify phases.
use super::{
	AFTER, BEFORE, FileSnapshot, assert_same_object,
	metadata::MetadataSnapshot,
	privilege,
	protocol::{self, Authorization, Case, Frame, Role, Stamp, reduced},
	snapshot,
};
use std::{error::Error, io, path::Path};

struct Expected {
	audit: snapshot::Snapshot,
	opening: FileSnapshot,
	metadata: MetadataSnapshot,
}

#[test]
#[ignore = "internal isolated observer: parent-owned fixture/nonce/job/START required"]
fn audit_sacl_observer_worker() -> Result<(), Box<dyn Error>> {
	let (root, nonce) = protocol::environment()?;
	let auth = reduced(|| Ok(protocol::admit(&root, nonce)?))?;
	let expected = seed(&root, &auth)?;
	// seed returned only data: every fixture/file/token context is closed before readiness.
	protocol::emit(&Frame {
		authorization: auth.clone(),
		role: Role::ObserverSeeded,
		stamp: Stamp::of(&expected.opening),
	})?;
	protocol::gate(protocol::OBSERVE_BYTE)?;
	let observed_auth = reduced(|| Ok(protocol::admit(&root, nonce)?))?;
	if observed_auth != auth {
		return Err(io::Error::other("SACL observer phase authorization changed").into());
	}
	let opening = reduced(|| Ok(protocol::read_writer(&root, &auth)?))?;
	if opening != Stamp::of(&expected.opening) {
		return Err(
			io::Error::other("SACL observer writer baseline differs from seeded snapshot").into(),
		);
	}
	let current = verify(&root, &auth, &expected)?;
	protocol::emit(&Frame {
		authorization: auth,
		role: Role::ObserverVerified,
		stamp: Stamp::of(&current),
	})?;
	Ok(())
}

fn seed(root: &Path, auth: &Authorization) -> io::Result<Expected> {
	let target = reduced(|| Ok(auth.target(root)?))?;
	reduced(|| {
		assert_eq!(
			target.snapshot(&target.bridge)?.bytes(),
			BEFORE,
			"only the authorized opening fixture may receive its audit marker"
		);
		Ok(())
	})?;
	let audit = privilege::observer(|| {
		let file = snapshot::open(&target)?;
		let expected = snapshot::seed(&file)?;
		drop(file);
		let independent = snapshot::open(&target)?;
		let observed = snapshot::read(&independent)?;
		if observed != expected {
			return Err(io::Error::other("SACL seed independent readback differs"));
		}
		Ok(observed)
	})?;
	let (opening, metadata) = reduced(|| {
		let opening = target.snapshot(&target.bridge)?;
		assert_eq!(opening.bytes(), BEFORE);
		let metadata = MetadataSnapshot::read(&target.bridge)?;
		Ok((opening, metadata))
	})?;
	drop(target);
	eprintln!(
		"SACL observer seeded one protected nonempty audit ACE; independent readback passed; all handles/private privilege context closed before writer"
	);
	Ok(Expected {
		audit,
		opening,
		metadata,
	})
}

fn verify(root: &Path, auth: &Authorization, expected: &Expected) -> io::Result<FileSnapshot> {
	let target = reduced(|| Ok(auth.target(root)?))?;
	let audit = privilege::observer(|| {
		let independent = snapshot::open(&target)?;
		snapshot::read(&independent)
	})?;
	if audit != expected.audit {
		return Err(io::Error::other(
			"audit SACL/control changed after transaction; qualified=false",
		));
	}
	let current = reduced(|| {
		let strict = target.scope.open_file(&target.leaf)?;
		let current = target.snapshot(&strict)?;
		assert_same_object(&expected.opening, &current);
		let metadata = MetadataSnapshot::read(&strict)?;
		match auth.case {
			Case::Commit => {
				assert_eq!(current.bytes(), AFTER);
				expected
					.metadata
					.require_preserved(&metadata, expected.metadata.basic_marker())?;
			}
			Case::Rollback => {
				assert_eq!(current.bytes(), BEFORE);
				assert_eq!(current.fingerprint(), expected.opening.fingerprint());
				assert_eq!(metadata, expected.metadata);
			}
		}
		Ok(current)
	})?;
	drop(target);
	eprintln!(
		"SACL observer {:?}: fresh exact nonempty audit ACE/control, source/parent identity, bytes and selected rich metadata verified; no audit-policy/event-log or product privilege change",
		auth.case
	);
	Ok(current)
}
