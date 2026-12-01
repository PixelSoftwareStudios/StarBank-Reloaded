//! Explicit ordinary-bridge EA admission while a checked TxF writer is open.
//!
//! This is a separate prewrite profile, never a fallback from a failed transacted
//! EA query. It makes no active writer-view security or named-stream claim.

#![forbid(unsafe_code)]

use std::{error::Error, fmt, fs::File, io, io::Write as _};

use crate::windows::Identity;

use super::super::super::BasicSnapshot;
use super::{
	BEFORE, EaSnapshot, FileSnapshot, Fixture, MetadataSnapshot, SetReport, actor, fresh_control,
	handle, marked_snapshot, prepare_reduced_fixture, read, require_ordinary_marker, strict_view,
	with_reduced_token,
};

#[derive(Clone, Copy, Debug)]
enum Stage {
	FreshMarkerControl,
	FreshnessCapture,
	BeginTransaction,
	WriterAdmission,
	BridgeBeforeActor,
	ActorOpen,
	ActorSet,
	BridgeAfterActor,
	Rollback,
	StrictRollback,
	ReleasedControl,
}

#[derive(Debug)]
struct StageError {
	stage: Stage,
	source: io::Error,
}

impl fmt::Display for StageError {
	fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(
			output,
			"prewrite bridge EA {:?}: {}",
			self.stage, self.source
		)
	}
}

impl Error for StageError {
	fn source(&self) -> Option<&(dyn Error + 'static)> {
		Some(&self.source)
	}
}

#[derive(Debug)]
struct FinishError {
	observation: Option<io::Error>,
	rollback: Option<io::Error>,
	strict_baseline: Option<io::Error>,
}

impl fmt::Display for FinishError {
	fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(output, "prewrite bridge EA teardown: {self:?}")
	}
}

impl Error for FinishError {
	fn source(&self) -> Option<&(dyn Error + 'static)> {
		self.observation
			.as_ref()
			.or(self.rollback.as_ref())
			.or(self.strict_baseline.as_ref())
			.map(|error| error as &(dyn Error + 'static))
	}
}

#[derive(Debug)]
struct ActiveSetError {
	report: SetReport,
	readback: Option<io::Error>,
}

impl fmt::Display for ActiveSetError {
	fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(
			output,
			"active EA set did not establish exclusion: {}; readback={:?}",
			self.report, self.readback
		)
	}
}

impl Error for ActiveSetError {
	fn source(&self) -> Option<&(dyn Error + 'static)> {
		self.readback
			.as_ref()
			.map(|error| error as &(dyn Error + 'static))
	}
}

#[derive(Debug)]
enum Boundary {
	OpenRefused(i32),
	SetRefused(SetReport),
}

#[test]
#[ignore = "native NTFS diagnostic; active EA mutation fails this exact prewrite profile"]
fn local_ntfs_transactional_prewrite_bridge_eas_are_fresh_and_actor_excluded()
-> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(move || {
		let control = Fixture::seed(&root, "prewrite-bridge-ea-control")?;
		fresh_control(&control).map_err(|error| staged(Stage::FreshMarkerControl, error))?;
		eprintln!("TxF prewrite bridge EA: fresh actual marker control passed");

		let freshness = Fixture::seed(&root, "prewrite-bridge-ea-freshness")?;
		qualify_freshness(&freshness)?;

		let active = Fixture::seed(&root, "prewrite-bridge-ea-exclusion")?;
		actor::with_session(&active.target, |actor| qualify_exclusion(&active, actor))?;
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

fn qualify_freshness(fixture: &Fixture) -> io::Result<()> {
	// Fixture::seed already opened this bridge. The separate control intentionally
	// changes its owned EAs before Tx admission; no user's expected version is rebased.
	fresh_control(fixture).map_err(|error| staged(Stage::FreshMarkerControl, error))?;
	let (fresh, metadata) =
		strict_view(&fixture.target).map_err(|error| staged(Stage::FreshnessCapture, error))?;
	if metadata.ea != marked_snapshot(&fixture.metadata.ea)? {
		return Err(staged(
			Stage::FreshnessCapture,
			io::Error::other("fresh control did not capture the actual changed EA marker"),
		));
	}
	let transaction = handle::Transaction::begin()
		.map_err(|error| staged(Stage::BeginTransaction, io::Error::other(error)))?;
	let writer = match fixture
		.target
		.checked_writer(&transaction, fresh.fingerprint())
	{
		Ok(writer) => writer,
		Err(error) => {
			return finish(
				fixture,
				&fresh,
				&metadata,
				transaction,
				None,
				Err(staged(Stage::WriterAdmission, io::Error::other(error))),
			);
		}
	};
	let observed = observe_bridge(fixture, &writer, &fresh, &metadata)
		.map_err(|error| staged(Stage::BridgeBeforeActor, error))
		.and_then(|()| {
			observe_bridge(fixture, &writer, &fresh, &metadata)
				.map_err(|error| staged(Stage::BridgeAfterActor, error))
		});
	finish(
		fixture,
		&fresh,
		&metadata,
		transaction,
		Some(writer),
		observed,
	)?;
	eprintln!(
		"TxF prewrite bridge EA: freshness_control=true bridge_opened_before_actual_marker=true writer_open_before_mutation=true exact_marked_eas=true confirmed_rollback=true full_fresh_control_baseline=true"
	);
	Ok(())
}

fn qualify_exclusion(fixture: &Fixture, actor: &actor::Client) -> io::Result<()> {
	let transaction = handle::Transaction::begin()
		.map_err(|error| staged(Stage::BeginTransaction, io::Error::other(error)))?;
	let writer = match fixture
		.target
		.checked_writer(&transaction, fixture.opening.fingerprint())
	{
		Ok(writer) => writer,
		Err(error) => {
			return finish(
				fixture,
				&fixture.opening,
				&fixture.metadata,
				transaction,
				None,
				Err(staged(Stage::WriterAdmission, io::Error::other(error))),
			);
		}
	};
	let observed = (|| {
		observe_bridge(fixture, &writer, &fixture.opening, &fixture.metadata)
			.map_err(|error| staged(Stage::BridgeBeforeActor, error))?;
		let boundary = active_actor(fixture, actor)?;
		observe_bridge(fixture, &writer, &fixture.opening, &fixture.metadata)
			.map_err(|error| staged(Stage::BridgeAfterActor, error))?;
		Ok(boundary)
	})();
	let _ = writeln!(
		io::stderr().lock(),
		"TxF prewrite bridge EA: writer_open_before_mutation=true observation={observed:?}; rollback/full-baseline pending"
	);
	let boundary = finish(
		fixture,
		&fixture.opening,
		&fixture.metadata,
		transaction,
		Some(writer),
		observed,
	)?;
	if matches!(boundary, Boundary::OpenRefused(_)) {
		actor
			.require_opened(&fixture.metadata.ea)
			.map_err(|error| staged(Stage::ReleasedControl, error))?;
	}
	// Set-refused retains the same actor handle; open-refused obtains a fresh one.
	// This separate fixture still has original EAs, so the control changes real bytes.
	require_ordinary_marker(fixture, actor, BEFORE)
		.map_err(|error| staged(Stage::ReleasedControl, error))?;
	match boundary {
		Boundary::OpenRefused(code) => eprintln!(
			"TxF prewrite bridge EA: boundary=active_open_exclusion win32={code} qualified=true before_mutation=true confirmed_rollback=true released_actual_marker=true replacement_completed=false"
		),
		Boundary::SetRefused(report) => eprintln!(
			"TxF prewrite bridge EA: boundary=active_set_exclusion {report} qualified=true before_mutation=true confirmed_rollback=true released_actual_marker=true replacement_completed=false"
		),
	}
	Ok(())
}

fn active_actor(fixture: &Fixture, actor: &actor::Client) -> io::Result<Boundary> {
	match actor
		.open(actor::Purpose::Active)
		.map_err(|error| staged(Stage::ActorOpen, error))?
	{
		actor::OpenResult::Refused(code) => Ok(Boundary::OpenRefused(code)),
		actor::OpenResult::Opened(snapshot) => {
			require_eas(&snapshot, &fixture.metadata.ea)
				.map_err(|error| staged(Stage::ActorOpen, error))?;
			let report = actor
				.set(actor::Purpose::Active)
				.map_err(|error| staged(Stage::ActorSet, error))?;
			if report.returned_success() {
				let _ = writeln!(
					io::stderr().lock(),
					"TxF prewrite bridge EA: active set accepted qualified=false {report}"
				);
			}
			// Preserve actual changed observations even when the native set failed.
			let readback = read(&fixture.target.bridge)
				.and_then(|actual| require_eas(&actual, &fixture.metadata.ea))
				.map_err(|error| staged(Stage::BridgeAfterActor, error));
			if report.returned_success() || !report.refused_by_conflict() || readback.is_err() {
				return Err(staged(
					Stage::ActorSet,
					io::Error::other(ActiveSetError {
						report,
						readback: readback.err(),
					}),
				));
			}
			Ok(Boundary::SetRefused(report))
		}
	}
}

fn observe_bridge(
	fixture: &Fixture,
	writer: &File,
	expected: &FileSnapshot,
	metadata: &MetadataSnapshot,
) -> io::Result<()> {
	let target = &fixture.target;
	target
		.require_expected(writer, expected.fingerprint())
		.map_err(io::Error::other)?;
	let before = BasicSnapshot::read(&target.bridge)?;
	if before != metadata.basic || BasicSnapshot::read(writer)? != before {
		return Err(io::Error::other(
			"prewrite basic bracket differs from admission baseline",
		));
	}
	require_eas(&read(&target.bridge)?, &metadata.ea)?;
	if Identity::read(&target.scope.parent).map_err(io::Error::other)?
		!= expected.fingerprint().windows.directory
		|| Identity::read(&target.bridge).map_err(io::Error::other)?
			!= expected.fingerprint().windows.file.identity
		|| BasicSnapshot::read(&target.bridge)? != before
		|| BasicSnapshot::read(writer)? != before
	{
		return Err(io::Error::other(
			"prewrite EA identity/basic bracket changed",
		));
	}
	target
		.require_expected(writer, expected.fingerprint())
		.map_err(io::Error::other)
}

fn require_eas(actual: &EaSnapshot, expected: &EaSnapshot) -> io::Result<()> {
	if actual != expected {
		let _ = writeln!(
			io::stderr().lock(),
			"TxF prewrite bridge EA: observed unexpected EAs qualified=false"
		);
		return Err(io::Error::other("complete ordinary bridge EAs differ"));
	}
	Ok(())
}

fn finish<T>(
	fixture: &Fixture,
	expected: &FileSnapshot,
	metadata: &MetadataSnapshot,
	transaction: handle::Transaction,
	writer: Option<File>,
	observed: io::Result<T>,
) -> io::Result<T> {
	drop(writer);
	let rolled_back = transaction
		.rollback()
		.map_err(|error| staged(Stage::Rollback, io::Error::other(error)));
	// rollback consumes/drops the transaction even on error, before actor resolution.
	let strict = strict_view(&fixture.target)
		.and_then(|(current, current_metadata)| {
			if current.bytes() != expected.bytes()
				|| current.fingerprint() != expected.fingerprint()
				|| &current_metadata != metadata
			{
				return Err(io::Error::other(
					"strict rollback bytes/fingerprint/full metadata differ",
				));
			}
			Ok(())
		})
		.map_err(|error| staged(Stage::StrictRollback, error));
	match (observed, rolled_back, strict) {
		(Ok(value), Ok(()), Ok(())) => Ok(value),
		(observed, rollback, strict) => Err(io::Error::other(FinishError {
			observation: observed.err(),
			rollback: rollback.err(),
			strict_baseline: strict.err(),
		})),
	}
}

fn staged(stage: Stage, source: io::Error) -> io::Error {
	io::Error::new(source.kind(), StageError { stage, source })
}
