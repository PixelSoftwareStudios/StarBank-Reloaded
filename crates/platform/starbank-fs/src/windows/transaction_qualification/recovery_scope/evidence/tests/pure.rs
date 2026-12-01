//! Structural and ambiguity handling controls without native fault injection.

use std::{
	ffi::{OsStr, OsString},
	io,
	os::windows::ffi::OsStringExt as _,
	path::PathBuf,
};

use crate::{
	CommitIssue, CommitOutcome, Fingerprint, RecoveryArtifact, StorageError,
	windows::{Identity, Observation, ObservedPath},
};

use super::super::{
	Artifact, AttemptId, CopyBinding, DESCRIPTOR_LIMIT, Descriptor, FailureCause, FormatError,
	OpeningTarget, Stage, verified_receipt,
};

#[test]
fn recovery_descriptor_preserves_raw_leaf_at_bound_and_refuses_schema_drift() {
	let leaf = OsString::from_wide(&[0xd800; 255]);
	let source_parent = identity(1);
	let source = fingerprint(source_parent, identity(2), &leaf);
	let recovery = identity(3);
	let original = fingerprint(recovery, identity(4), OsStr::new("Original.fixture"));
	let prepared = fingerprint(recovery, identity(5), OsStr::new("Prepared.fixture"));
	let document = fingerprint(recovery, identity(6), OsStr::new("Descriptor.fixture"));
	let attempt = AttemptId([0xab; 16]);
	let target = OpeningTarget::new(&source, source_parent).expect("lossless supported raw leaf");
	let descriptor = Descriptor::new(
		attempt,
		recovery,
		target.clone(),
		CopyBinding::from_fingerprint(&original),
		CopyBinding::from_fingerprint(&prepared),
	);
	let bytes = descriptor.encode().expect("maximal legal raw leaf fits");
	assert!(bytes.len() < DESCRIPTOR_LIMIT);
	let decoded = Descriptor::decode(&bytes).expect("canonical v1");
	assert_eq!(decoded, descriptor);
	decoded
		.require_bound(attempt, recovery, &target, &document)
		.expect("valid distinct bindings");
	assert!(matches!(
		decoded.require_bound(attempt, recovery, &target, &original),
		Err(StorageError::Conflict)
	));
	let mut alias = source;
	alias.windows.name = OsString::from_wide(&[0xd801; 255]);
	let wrong = OpeningTarget::new(&alias, source_parent).expect("different raw leaf");
	assert!(matches!(
		decoded.require_bound(attempt, recovery, &wrong, &document),
		Err(StorageError::Conflict)
	));
	assert!(matches!(
		Descriptor::decode(&bytes[..bytes.len() - 1]),
		Err(FormatError::InvalidJson)
	));
	let mut trailing = bytes.clone();
	trailing.push(b'\n');
	assert!(matches!(
		Descriptor::decode(&trailing),
		Err(FormatError::NonCanonical)
	));
	assert!(matches!(
		Descriptor::decode(&vec![0u8; DESCRIPTOR_LIMIT + 1]),
		Err(FormatError::TooLarge)
	));
	let mut value: serde_json::Value = serde_json::from_slice(&bytes).expect("v1 object");
	value["version"] = serde_json::Value::from(2);
	let version = serde_json::to_vec(&value).expect("unsupported version control");
	assert!(matches!(
		Descriptor::decode(&version),
		Err(FormatError::UnsupportedVersion)
	));
	value["version"] = serde_json::Value::from(1);
	value["ambient_path"] = serde_json::Value::from("not an authorized path");
	let extra = serde_json::to_vec(&value).expect("unknown field control");
	assert!(matches!(
		Descriptor::decode(&extra),
		Err(FormatError::InvalidJson)
	));
}

#[test]
fn recovery_discovery_accepts_only_canonical_descriptor_names() {
	let attempt = AttemptId([0xbb; 16]);
	let canonical = attempt.leaf(Artifact::Descriptor);
	assert_eq!(
		AttemptId::from_descriptor_leaf(OsStr::new(&canonical)),
		Some(attempt)
	);
	for candidate in [
		canonical.to_ascii_uppercase(),
		attempt.leaf(Artifact::Opening),
		format!("../{canonical}"),
		format!("{canonical} "),
		"starbank-recovery-0.attempt.json".to_owned(),
	] {
		assert!(AttemptId::from_descriptor_leaf(OsStr::new(&candidate)).is_none());
	}
}

#[test]
fn recovery_unverified_publication_keeps_native_uncertainty_hint() {
	let location = PathBuf::from("last-observed-owned-stage.fixture");
	let outcome = CommitOutcome::CommitUncertain(CommitIssue {
		error: StorageError::io(
			"injected owned publication outcome",
			io::Error::other("ambiguous"),
		),
		recovery: RecoveryArtifact {
			path: location.clone(),
		},
	});
	let (stage, cause) = verified_receipt(outcome, Stage::Publish(Artifact::Prepared))
		.expect_err("uncertainty cannot advance publication");
	assert_eq!(stage, Stage::Publish(Artifact::Prepared));
	let FailureCause::Uncertain(issue) = cause else {
		panic!("native issue must survive");
	};
	assert_eq!(issue.recovery().path(), location);
	assert_eq!(issue.error().kind(), io::ErrorKind::Other);
}

const fn identity(value: u8) -> Identity {
	Identity {
		volume: 7,
		file_id: [value; 16],
	}
}

fn fingerprint(directory: Identity, file: Identity, leaf: &OsStr) -> Fingerprint {
	Fingerprint {
		windows: ObservedPath {
			file: Observation {
				identity: file,
				len: 17,
				attributes: 32,
				created: 10,
				modified: 11,
				changed: 12,
			},
			directory,
			name: leaf.to_os_string(),
		},
		sha256: [0x55; 32],
	}
}
