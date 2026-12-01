//! Native refusals preserve occupants and reject incomplete or mismatched evidence.

use std::{
	collections::BTreeSet,
	error::Error,
	ffi::{OsStr, OsString},
	fs, io,
};

use super::{
	super::{
		Artifact, ArtifactHint, AttemptId, DESCRIPTOR_LIMIT, FailureCause, FormatError, Stage,
		open_sealed, seal, seal_attempt,
	},
	BANK_BYTES, Fixture, MAX_BYTES, OCCUPANT, PREPARED, assert_conflict, attempt_names, names,
	seed, seed_private_directory,
};
use crate::{
	FileSnapshot, StorageError, windows::transaction_qualification::recovery_scope::RecoveryScope,
};

pub(super) fn assert_collisions(
	fixture: &Fixture,
	scope: &RecoveryScope,
) -> Result<(), Box<dyn Error>> {
	let artifacts = [Artifact::Opening, Artifact::Prepared, Artifact::Descriptor];
	for (attempt, occupant) in [AttemptId([1; 16]), AttemptId([2; 16]), AttemptId([3; 16])]
		.into_iter()
		.zip(artifacts)
	{
		let leaf = attempt.leaf(occupant);
		let fp = seed(scope, &leaf, OCCUPANT)?;
		let failure = seal_attempt(
			scope,
			&fixture.source,
			&fixture.opening,
			PREPARED,
			MAX_BYTES,
			attempt,
		)
		.expect_err("exclusive publication refuses occupant");
		assert_eq!(failure.attempt, Some(attempt));
		assert_eq!(failure.stage, Stage::Publish(occupant));
		assert!(
			matches!(failure.cause, FailureCause::Storage(error) if error.kind() == io::ErrorKind::AlreadyExists)
		);
		let mut prefix = true;
		let mut expected = BTreeSet::from([leaf.clone()]);
		let mut retained = *failure.retained;
		for artifact in artifacts {
			prefix &= artifact != occupant;
			let name = attempt.leaf(artifact);
			let actual = retained.slot(artifact).take();
			if prefix {
				let expected_fingerprint = match actual {
					Some(ArtifactHint::ReadBack(fingerprint)) => fingerprint,
					Some(ArtifactHint::Receipt(fingerprint)) => {
						panic!("readback missing for {fingerprint:?}")
					}
					None => panic!("prefix should contain verified copy evidence"),
				};
				let observed = scope.read_snapshot(OsStr::new(&name), MAX_BYTES)?;
				assert_eq!(observed.fingerprint(), &expected_fingerprint);
				assert_eq!(
					observed.bytes(),
					if artifact == Artifact::Opening {
						BANK_BYTES
					} else {
						PREPARED
					}
				);
				expected.insert(name);
			} else {
				assert!(
					actual.is_none(),
					"never record an occupant or unattempted leaf as owned"
				);
			}
		}
		let listed = names(scope)?;
		assert_eq!(
			listed
				.intersection(&attempt_names(attempt))
				.cloned()
				.collect::<BTreeSet<_>>(),
			expected
		);
		let unchanged = scope.read_snapshot(OsStr::new(&leaf), MAX_BYTES)?;
		assert_eq!(unchanged.bytes(), OCCUPANT);
		assert_eq!(unchanged.fingerprint(), &fp);
		assert!(
			open_sealed(
				scope,
				&fixture.source,
				fixture.opening.fingerprint(),
				attempt,
				MAX_BYTES
			)
			.is_err()
		);
	}
	Ok(())
}

pub(super) fn assert_admission_and_descriptor_refusals(
	fixture: &Fixture,
	scope: &RecoveryScope,
) -> Result<(), Box<dyn Error>> {
	let entries = names(scope)?;
	let failed_id = AttemptId([4; 16]);
	let too_large = seal_attempt(
		scope,
		&fixture.source,
		&fixture.opening,
		PREPARED,
		BANK_BYTES.len(),
		failed_id,
	)
	.expect_err("prepared byte cap checked before all publications");
	assert_eq!(too_large.stage, Stage::Admission);
	assert!(matches!(
		too_large.cause,
		FailureCause::Storage(StorageError::TooLarge { .. })
	));
	let mut invalid = fixture.opening.fingerprint().clone();
	invalid.windows.name = OsString::from("Bank:stream");
	let bad_leaf = FileSnapshot {
		bytes: BANK_BYTES.to_vec(),
		fingerprint: invalid,
	};
	let bad_leaf = seal_attempt(
		scope,
		&fixture.source,
		&bad_leaf,
		PREPARED,
		MAX_BYTES,
		failed_id,
	)
	.expect_err("target name checked before any recovery writes");
	assert!(matches!(
		bad_leaf.cause,
		FailureCause::Storage(StorageError::UnsafePath(_))
	));
	let bad_bytes = FileSnapshot {
		bytes: PREPARED.to_vec(),
		fingerprint: fixture.opening.fingerprint().clone(),
	};
	assert_conflict(
		seal_attempt(
			scope,
			&fixture.source,
			&bad_bytes,
			b"",
			MAX_BYTES,
			failed_id,
		),
		Stage::Admission,
	);
	assert_eq!(names(scope)?, entries);

	let valid = seal(
		scope,
		&fixture.source,
		&fixture.opening,
		PREPARED,
		MAX_BYTES,
	)
	.expect("positive control");
	let attempt = valid.descriptor.attempt;
	let cap = open_sealed(
		scope,
		&fixture.source,
		fixture.opening.fingerprint(),
		attempt,
		BANK_BYTES.len(),
	)
	.expect_err("prepared cap checked before artifact reads");
	assert_eq!(cap.stage, Stage::Verify(Artifact::Prepared));
	assert!(matches!(
		cap.cause,
		FailureCause::Storage(StorageError::TooLarge { .. })
	));
	let malformed = AttemptId([5; 16]);
	seed(scope, &malformed.leaf(Artifact::Descriptor), b"{")?;
	let malformed = open_sealed(
		scope,
		&fixture.source,
		fixture.opening.fingerprint(),
		malformed,
		MAX_BYTES,
	)
	.expect_err("malformed private descriptor");
	assert!(matches!(
		malformed.cause,
		FailureCause::Format(FormatError::InvalidJson)
	));
	let oversized = AttemptId([6; 16]);
	seed(
		scope,
		&oversized.leaf(Artifact::Descriptor),
		&vec![b' '; DESCRIPTOR_LIMIT + 1],
	)?;
	let oversized = open_sealed(
		scope,
		&fixture.source,
		fixture.opening.fingerprint(),
		oversized,
		MAX_BYTES,
	)
	.expect_err("descriptor cap");
	assert_eq!(oversized.stage, Stage::Verify(Artifact::Descriptor));
	assert!(matches!(
		oversized.cause,
		FailureCause::Storage(StorageError::TooLarge { .. })
	));
	let other = fixture.scratch.with_file_name("OtherScratch");
	fs::create_dir(&other)?;
	seed_private_directory(&other)?;
	let foreign = RecoveryScope::open_existing(&other, &fixture.source)?;
	seed(
		&foreign,
		&attempt.leaf(Artifact::Descriptor),
		&valid.descriptor.encode().expect("encoded descriptor"),
	)?;
	assert_conflict(
		open_sealed(
			&foreign,
			&fixture.source,
			fixture.opening.fingerprint(),
			attempt,
			MAX_BYTES,
		),
		Stage::Verify(Artifact::Descriptor),
	);
	Ok(())
}

pub(super) fn assert_copy_refusals(
	fixture: &Fixture,
	scope: &RecoveryScope,
) -> Result<(), Box<dyn Error>> {
	let sealed = seal(
		scope,
		&fixture.source,
		&fixture.opening,
		PREPARED,
		MAX_BYTES,
	)
	.expect("positive copy control");
	let attempt = sealed.descriptor.attempt;
	let opening_leaf = attempt.leaf(Artifact::Opening);
	let prepared_leaf = attempt.leaf(Artifact::Prepared);
	let opening_path = scope.path.join(&opening_leaf);
	let prepared_path = scope.path.join(&prepared_leaf);
	fs::write(&prepared_path, vec![0x5a; PREPARED.len()])?;
	assert_conflict(
		open_sealed(
			scope,
			&fixture.source,
			fixture.opening.fingerprint(),
			attempt,
			MAX_BYTES,
		),
		Stage::Verify(Artifact::Prepared),
	);
	fs::write(&prepared_path, PREPARED)?;
	fs::rename(
		&prepared_path,
		scope.path.join("MovedOwnedPrepared.fixture"),
	)?;
	let missing = open_sealed(
		scope,
		&fixture.source,
		fixture.opening.fingerprint(),
		attempt,
		MAX_BYTES,
	)
	.expect_err("missing prepared leaf");
	assert_eq!(missing.stage, Stage::Verify(Artifact::Prepared));
	assert!(
		matches!(missing.cause, FailureCause::Storage(error) if error.kind() == io::ErrorKind::NotFound)
	);
	seed(scope, &prepared_leaf, PREPARED)?;
	assert_conflict(
		open_sealed(
			scope,
			&fixture.source,
			fixture.opening.fingerprint(),
			attempt,
			MAX_BYTES,
		),
		Stage::Verify(Artifact::Prepared),
	);
	fs::rename(&opening_path, scope.path.join("MovedOwnedOpening.fixture"))?;
	fs::write(&opening_path, BANK_BYTES)?;
	assert_eq!(fs::read(&opening_path)?, BANK_BYTES);
	let insecure = open_sealed(
		scope,
		&fixture.source,
		fixture.opening.fingerprint(),
		attempt,
		MAX_BYTES,
	)
	.expect_err("readable replacement must be private before data");
	assert_eq!(insecure.stage, Stage::Verify(Artifact::Opening));
	assert!(matches!(
		insecure.cause,
		FailureCause::Storage(StorageError::UnsafeMetadata(_))
	));
	Ok(())
}
