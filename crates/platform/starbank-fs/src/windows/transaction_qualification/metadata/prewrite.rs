//! Diagnostic observations through an open, checked TxF writer before any mutation.
//!
//! Complete exact basic/EA/owner-group-DACL/stream reads support only this selected
//! fixture profile. Direct sharing violation from the actual stream observation can
//! complete the diagnostic with admission_supported=false, never qualify admission.
//! Every completed trial closes its writer, confirms rollback and independently proves
//! the entire opening source/metadata baseline. No write, EOF, commit or new FFI occurs.

#![forbid(unsafe_code)]

use std::{
	error::Error,
	fs::File,
	io::{self, Write as _},
};

use windows_sys::Win32::Foundation::{ERROR_SHARING_VIOLATION, STATUS_EAS_NOT_SUPPORTED};

use super::{
	BEFORE, BasicSnapshot, Fixture, MetadataSnapshot, ea, handle, prepare_reduced_fixture,
	security, streams, with_reduced_token,
};

#[derive(Clone, Copy, Debug)]
enum Stage {
	Basic,
	ExtendedAttributes,
	OwnerGroupDacl,
	NamedStreams,
	BasicRecheck,
}

#[derive(Debug)]
enum Observation {
	CompleteExact,
	SharingUnavailable { stage: Stage, code: i32 },
	Mismatch { stage: Stage },
	Failed { stage: Stage, error: io::Error },
}

#[test]
#[ignore = "native NTFS diagnostic; completion with unavailable streams does not qualify metadata admission"]
fn local_ntfs_transactional_prewrite_metadata_observes_profile_before_mutation()
-> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(move || {
		let fixture = Fixture::seed(&root, "prewrite-rich-metadata-observation")?;
		require_full_baseline(&fixture, "fresh positive control")?;
		eprintln!(
			"TxF prewrite metadata diagnostic: actual full basic/EA/owner-group-DACL/all-stream positive control passed"
		);
		let transaction = handle::Transaction::begin().map_err(io::Error::other)?;
		let writer = match fixture
			.target
			.checked_writer(&transaction, fixture.opening.fingerprint())
		{
			Ok(writer) => writer,
			Err(error) => {
				transaction.rollback().map_err(io::Error::other)?;
				require_full_baseline(&fixture, "after failed checked-writer admission")?;
				return Err(io::Error::other(format!(
					"prewrite metadata checked-writer admission failed, diagnostic incomplete: {error}"
				))
				.into());
			}
		};
		let observation = observe(&writer, &fixture.metadata);
		// Report the actual observation while its writer is still open. Neither an
		// error nor sharing unavailability can bypass writer close and owned rollback.
		let _ = writeln!(
			io::stderr().lock(),
			"TxF prewrite metadata diagnostic: writer_open=true before_mutation=true observation={observation:?}; rollback/full-baseline proof pending"
		);
		drop(writer);
		transaction.rollback().map_err(|error| {
			io::Error::other(format!(
				"prewrite metadata diagnostic rollback failed: {error}"
			))
		})?;
		require_full_baseline(&fixture, "fresh read after confirmed rollback")?;
		match observation {
			Observation::CompleteExact => eprintln!(
				"TxF prewrite metadata diagnostic: diagnostic_complete=true admission_supported=true; actual open-writer selected metadata exact, no mutation, confirmed rollback and full baseline preserved"
			),
			Observation::SharingUnavailable { stage, code } => eprintln!(
				"TxF prewrite metadata diagnostic: diagnostic_complete=true admission_supported=false stage={stage:?} native_error={code}; stream sharing unavailable, profile unqualified; confirmed rollback and full baseline preserved"
			),
			other => return Err(observation_error("open writer", other).into()),
		}
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

#[test]
#[ignore = "native NTFS negative witness; observed transacted EA query failure does not qualify admission"]
fn local_ntfs_transactional_prewrite_ea_query_reports_typed_unsupported_without_mutation()
-> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(move || {
		let fixture = Fixture::seed(&root, "prewrite-ea-query-negative-witness")?;
		require_full_baseline(
			&fixture,
			"EA negative witness fresh ordinary positive control",
		)?;
		eprintln!(
			"TxF EA query negative witness: fresh ordinary complete metadata and nonempty EA positive control passed"
		);
		let transaction = handle::Transaction::begin().map_err(io::Error::other)?;
		let writer = match fixture
			.target
			.checked_writer(&transaction, fixture.opening.fingerprint())
		{
			Ok(writer) => writer,
			Err(error) => {
				transaction.rollback().map_err(io::Error::other)?;
				require_full_baseline(
					&fixture,
					"EA negative witness after failed checked admission",
				)?;
				return Err(io::Error::other(format!(
					"EA negative witness checked writer admission failed: {error}"
				))
				.into());
			}
		};
		let queried = ea::read(&writer);
		let _ = writeln!(
			io::stderr().lock(),
			"TxF EA query negative witness: writer_open=true before_mutation=true query_outcome={:?}; rollback/full-baseline proof pending",
			queried.as_ref().map(|_| "success")
		);
		drop(writer);
		transaction.rollback().map_err(|error| {
			io::Error::other(format!("EA negative witness rollback failed: {error}"))
		})?;
		eprintln!("TxF EA query negative witness: writer_closed=true rollback_confirmed=true");
		require_full_baseline(
			&fixture,
			"EA negative witness fresh full baseline after rollback",
		)?;
		eprintln!("TxF EA query negative witness: fresh_full_baseline_verified=true");
		let query_index = match queried {
			Err(error) => ea::QueryError::returned_query(&error, STATUS_EAS_NOT_SUPPORTED)
				.ok_or_else(|| {
					io::Error::other(format!(
						"EA negative witness did not observe direct typed STATUS_EAS_NOT_SUPPORTED: {error}"
					))
				})?,
			Ok(_) => {
				return Err(io::Error::other(
					"EA negative witness query unexpectedly succeeded; no unsupported-query witness observed",
				)
				.into());
			}
		};
		eprintln!(
			"TxF EA query negative witness: negative_witness_complete=true admission_supported=false query_index={query_index} returned_ntstatus={STATUS_EAS_NOT_SUPPORTED:#010x}; no empty-EA substitution, fallback or prewrite admission claim"
		);
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

/// Direct observers preserve native errors. No assertion, fallback or error-string parsing.
fn observe(file: &File, expected: &MetadataSnapshot) -> Observation {
	let result = (|| {
		check(Stage::Basic, BasicSnapshot::read(file), &expected.basic)?;
		check(Stage::ExtendedAttributes, ea::read(file), &expected.ea)?;
		check(
			Stage::OwnerGroupDacl,
			security::read(file),
			&expected.security,
		)?;
		let named = streams::read(file).map_err(|error| match error.raw_os_error() {
			Some(code) if code == ERROR_SHARING_VIOLATION.cast_signed() => {
				Observation::SharingUnavailable {
					stage: Stage::NamedStreams,
					code,
				}
			}
			_ => Observation::Failed {
				stage: Stage::NamedStreams,
				error,
			},
		})?;
		if named != expected.streams {
			return Err(Observation::Mismatch {
				stage: Stage::NamedStreams,
			});
		}
		check(
			Stage::BasicRecheck,
			BasicSnapshot::read(file),
			&expected.basic,
		)
	})();
	match result {
		Ok(()) => Observation::CompleteExact,
		Err(observation) => observation,
	}
}

fn check<T: PartialEq>(
	stage: Stage,
	actual: io::Result<T>,
	expected: &T,
) -> Result<(), Observation> {
	let actual = actual.map_err(|error| Observation::Failed { stage, error })?;
	if &actual != expected {
		return Err(Observation::Mismatch { stage });
	}
	Ok(())
}

fn require_full_baseline(fixture: &Fixture, phase: &'static str) -> io::Result<()> {
	let file = fixture
		.target
		.scope
		.open_file(&fixture.target.leaf)
		.map_err(|error| {
			io::Error::other(format!(
				"prewrite metadata {phase} strict source open: {error}"
			))
		})?;
	let current = fixture.target.snapshot(&file).map_err(|error| {
		io::Error::other(format!(
			"prewrite metadata {phase} source snapshot: {error}"
		))
	})?;
	if current.bytes() != BEFORE || current.fingerprint() != fixture.opening.fingerprint() {
		return Err(io::Error::other(format!(
			"prewrite metadata {phase} source bytes/fingerprint differ"
		)));
	}
	match observe(&file, &fixture.metadata) {
		Observation::CompleteExact => Ok(()),
		other => Err(observation_error(phase, other)),
	}
}

fn observation_error(phase: &'static str, observation: Observation) -> io::Error {
	match observation {
		Observation::CompleteExact => {
			io::Error::other("complete metadata observation was not an error")
		}
		Observation::SharingUnavailable { stage, code } => io::Error::other(format!(
			"prewrite metadata {phase}: unexpected sharing unavailability stage={stage:?} native_error={code}"
		)),
		Observation::Mismatch { stage } => io::Error::other(format!(
			"prewrite metadata {phase}: observed metadata mismatch stage={stage:?}"
		)),
		Observation::Failed { stage, error } => io::Error::other(format!(
			"prewrite metadata {phase}: observation failed stage={stage:?} raw_os_error={:?}: {error}",
			error.raw_os_error()
		)),
	}
}
