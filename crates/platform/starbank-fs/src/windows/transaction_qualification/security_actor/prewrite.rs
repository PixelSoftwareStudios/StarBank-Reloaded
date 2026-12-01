//! Paired security observations and DACL exclusion before any TxF data mutation.
//!
//! Both queried views must pass independently. No security-view virtualization,
//! WRITE_OWNER, privileged actor, audit SACL or complete metadata admission is inferred.

#![forbid(unsafe_code)]

use std::{error::Error, fmt, fs::File, io, io::Write as _, path::Path};

use cap_primitives::fs::{OpenOptions, OpenOptionsExt as _};
use windows_sys::Win32::Storage::FileSystem::{
	FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, READ_CONTROL, SYNCHRONIZE, WRITE_DAC,
};

use crate::windows::{
	Identity, NO_REPARSE_OR_RECALL, Observation,
	transaction_qualification::metadata::security::{self, SecuritySnapshot},
};

use super::{
	BEFORE, FileSnapshot, Fixture, MetadataSnapshot, SetResult, actor, bridge_control, handle,
	marker, prepare_reduced_fixture, released_control, with_reduced_token,
};

#[derive(Clone, Copy, Debug)]
enum Stage {
	FreshControl,
	FreshnessCapture,
	BeginTransaction,
	WriterAdmission,
	BeforeActor,
	WriterSecurity,
	BridgeSecurity,
	ActorAdmission,
	ActorSet,
	AfterActor,
	Rollback,
	StrictBaseline,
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
			"prewrite security {:?}: {}",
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
	strict: Option<io::Error>,
}

impl fmt::Display for FinishError {
	fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(output, "prewrite security teardown: {self:?}")
	}
}

impl Error for FinishError {
	fn source(&self) -> Option<&(dyn Error + 'static)> {
		self.observation
			.as_ref()
			.or(self.rollback.as_ref())
			.or(self.strict.as_ref())
			.map(|error| error as &(dyn Error + 'static))
	}
}

#[derive(Debug)]
struct PairedQueryError {
	writer: Option<io::Error>,
	bridge: Option<io::Error>,
}

impl fmt::Display for PairedQueryError {
	fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(output, "independent prewrite security queries: {self:?}")
	}
}

impl Error for PairedQueryError {
	fn source(&self) -> Option<&(dyn Error + 'static)> {
		self.writer
			.as_ref()
			.or(self.bridge.as_ref())
			.map(|error| error as &(dyn Error + 'static))
	}
}

#[derive(Debug)]
enum Boundary {
	OpenRefused(i32),
	SetRefused(u32),
}

#[test]
#[ignore = "native NTFS diagnostic; active DACL acceptance or change fails this prewrite profile"]
fn local_ntfs_transactional_prewrite_security_views_are_fresh_and_dacl_actor_excluded()
-> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(move || {
		let control = Fixture::seed(&root, "prewrite-security-control")?;
		bridge_control(&control).map_err(|error| staged(Stage::FreshControl, error))?;
		let freshness = Fixture::seed(&root, "prewrite-security-freshness")?;
		qualify_freshness(&freshness)?;
		let active = Fixture::seed(&root, "prewrite-security-exclusion")?;
		qualify_exclusion(&active)?;
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

fn qualify_freshness(fixture: &Fixture) -> io::Result<()> {
	// The fixture bridge predates this reduced-controller-owned DACL change.
	// This is a separate owned control, never a rebase of a user's edit fingerprint.
	let target = &fixture.target;
	let mut options = OpenOptions::new();
	options
		.access_mode(READ_CONTROL | WRITE_DAC | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
		.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
		.custom_flags(NO_REPARSE_OR_RECALL);
	let control = cap_primitives::fs::open(&target.scope.parent, Path::new(&target.leaf), &options)
		.map_err(|error| staged(Stage::FreshControl, error))?;
	check_control_identity(fixture, &control)?;
	let applied = marker::set_freshness_control(&control)
		.map_err(|error| staged(Stage::FreshControl, error))?;
	let SetResult::Applied(security) = applied else {
		return Err(staged(
			Stage::FreshControl,
			io::Error::other("freshness control did not actually change its DACL"),
		));
	};
	check_control_identity(fixture, &control)?;
	require_security(&security::read(&control)?, &security)?;
	drop(control);
	let (fresh, metadata) =
		strict_view(fixture).map_err(|error| staged(Stage::FreshnessCapture, error))?;
	let current = fresh.fingerprint();
	let original = fixture.opening.fingerprint();
	if fresh.bytes() != fixture.opening.bytes()
		|| current.windows.directory != original.windows.directory
		|| current.windows.file.identity != original.windows.file.identity
		|| current.windows.name != original.windows.name
	{
		return Err(staged(
			Stage::FreshnessCapture,
			io::Error::other(
				"DACL control changed unnamed bytes or native parent/file/leaf identity",
			),
		));
	}
	fixture
		.metadata
		.require_with_security(&metadata, &security)
		.map_err(|error| staged(Stage::FreshnessCapture, error))?;
	if metadata.security() == fixture.metadata.security() {
		return Err(staged(
			Stage::FreshnessCapture,
			io::Error::other("freshness control left the selected security unchanged"),
		));
	}
	let transaction = begin()?;
	let writer = match target.checked_writer(&transaction, fresh.fingerprint()) {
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
	let observed = observe_pair(fixture, &writer, &fresh, metadata.security())
		.map_err(|error| staged(Stage::BeforeActor, error))
		.and_then(|()| {
			observe_pair(fixture, &writer, &fresh, metadata.security())
				.map_err(|error| staged(Stage::AfterActor, error))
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
		"TxF prewrite security: freshness_control=true reduced_controller_marker=true bridge_opened_before_actual_dacl_change=true paired_writer_bridge_exact=true confirmed_rollback=true full_fresh_control_baseline=true"
	);
	Ok(())
}

fn qualify_exclusion(fixture: &Fixture) -> io::Result<()> {
	let transaction = begin()?;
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
	let before = observe_pair(
		fixture,
		&writer,
		&fixture.opening,
		fixture.metadata.security(),
	)
	.map_err(|error| staged(Stage::BeforeActor, error));
	if let Err(error) = before {
		return finish(
			fixture,
			&fixture.opening,
			&fixture.metadata,
			transaction,
			Some(writer),
			Err(error),
		);
	}
	// Actor creation/admission occurs only after the checked writer is open. The
	// controller owns writer and transaction before waiting on any actor result.
	let mut pending = Some((transaction, writer));
	let result = actor::with_client(&fixture.target, |actor| {
		let Some((transaction, writer)) = pending.take() else {
			return Err(io::Error::other(
				"prewrite controller was invoked more than once",
			));
		};
		let observed = active_actor(fixture, actor).and_then(|boundary| {
			observe_pair(
				fixture,
				&writer,
				&fixture.opening,
				fixture.metadata.security(),
			)
			.map_err(|error| staged(Stage::AfterActor, error))?;
			Ok(boundary)
		});
		let _ = writeln!(
			io::stderr().lock(),
			"TxF prewrite security: writer_open_before_mutation=true observation={observed:?}; rollback/full-baseline pending"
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
			actor::with_actor(&fixture.target, fixture.metadata.security(), |released| {
				released_control(fixture, released, BEFORE)
			})
			.map_err(|error| staged(Stage::ReleasedControl, error))?;
		} else {
			released_control(fixture, actor, BEFORE)
				.map_err(|error| staged(Stage::ReleasedControl, error))?;
		}
		match boundary {
			Boundary::OpenRefused(code) => eprintln!(
				"TxF prewrite security: boundary=active_open_exclusion win32={code} qualified=true paired_writer_bridge_exact=true confirmed_rollback=true released_actual_dacl_marker=true replacement_completed=false"
			),
			Boundary::SetRefused(code) => eprintln!(
				"TxF prewrite security: boundary=active_set_exclusion dword={code} qualified=true paired_writer_bridge_exact=true confirmed_rollback=true released_actual_dacl_marker=true replacement_completed=false"
			),
		}
		Ok(())
	});
	// with_client can fail to clone/check its scope before invoking the controller.
	// No actor exists at that point; retain explicit rollback and strict proof there too.
	if let Some((transaction, writer)) = pending {
		finish(
			fixture,
			&fixture.opening,
			&fixture.metadata,
			transaction,
			Some(writer),
			result,
		)
	} else {
		result
	}
}

fn active_actor(fixture: &Fixture, actor: &actor::Client) -> io::Result<Boundary> {
	match actor
		.opened()
		.map_err(|error| staged(Stage::ActorAdmission, error))?
	{
		actor::Admission::Refused(code) => Ok(Boundary::OpenRefused(code)),
		actor::Admission::Opened(security) => {
			require_security(&security, fixture.metadata.security())
				.map_err(|error| staged(Stage::ActorAdmission, error))?;
			match actor
				.set_active()
				.map_err(|error| staged(Stage::ActorSet, error))?
			{
				SetResult::Refused(code) => Ok(Boundary::SetRefused(code)),
				SetResult::Applied(_) => {
					let _ = writeln!(
						io::stderr().lock(),
						"TxF prewrite security: active DACL accepted qualified=false"
					);
					Err(staged(
						Stage::ActorSet,
						io::Error::other("active DACL set was accepted; no strict exclusion"),
					))
				}
			}
		}
	}
}

fn observe_pair(
	fixture: &Fixture,
	writer: &File,
	expected: &FileSnapshot,
	security: &SecuritySnapshot,
) -> io::Result<()> {
	let target = &fixture.target;
	target
		.require_expected(writer, expected.fingerprint())
		.map_err(io::Error::other)?;
	let writer_before = Observation::read(writer).map_err(io::Error::other)?;
	let bridge_before = Observation::read(&target.bridge).map_err(io::Error::other)?;
	if writer_before != expected.fingerprint().windows.file || bridge_before != writer_before {
		return Err(io::Error::other(
			"paired prewrite basic/identity observations differ",
		));
	}
	let writer_query = security::read(writer)
		.and_then(|actual| require_security(&actual, security))
		.map_err(|error| staged(Stage::WriterSecurity, error));
	let bridge_query = security::read(&target.bridge)
		.and_then(|actual| require_security(&actual, security))
		.map_err(|error| staged(Stage::BridgeSecurity, error));
	if writer_query.is_err() || bridge_query.is_err() {
		return Err(io::Error::other(PairedQueryError {
			writer: writer_query.err(),
			bridge: bridge_query.err(),
		}));
	}
	if Observation::read(writer).map_err(io::Error::other)? != writer_before
		|| Observation::read(&target.bridge).map_err(io::Error::other)? != bridge_before
	{
		return Err(io::Error::other(
			"paired security basic/identity bracket changed",
		));
	}
	target
		.require_expected(writer, expected.fingerprint())
		.map_err(io::Error::other)
}

fn require_security(actual: &SecuritySnapshot, expected: &SecuritySnapshot) -> io::Result<()> {
	if actual != expected {
		let _ = writeln!(
			io::stderr().lock(),
			"TxF prewrite security: observed changed selected security qualified=false"
		);
		return Err(io::Error::other(
			"selected owner/group/DACL/control/revision differs",
		));
	}
	Ok(())
}

fn check_control_identity(fixture: &Fixture, file: &File) -> io::Result<()> {
	if Identity::read(&fixture.target.scope.parent).map_err(io::Error::other)?
		!= fixture.target.scope.identity
		|| Identity::read(file).map_err(io::Error::other)?
			!= fixture.opening.fingerprint().windows.file.identity
	{
		return Err(staged(
			Stage::FreshControl,
			io::Error::other("freshness control parent/source identity changed"),
		));
	}
	Ok(())
}

fn strict_view(fixture: &Fixture) -> io::Result<(FileSnapshot, MetadataSnapshot)> {
	let file = fixture
		.target
		.scope
		.open_file(&fixture.target.leaf)
		.map_err(io::Error::other)?;
	Ok((
		fixture.target.snapshot(&file).map_err(io::Error::other)?,
		MetadataSnapshot::read(&file)?,
	))
}

fn begin() -> io::Result<handle::Transaction> {
	handle::Transaction::begin()
		.map_err(|error| staged(Stage::BeginTransaction, io::Error::other(error)))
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
	let rollback = transaction
		.rollback()
		.map_err(|error| staged(Stage::Rollback, io::Error::other(error)));
	// Consuming rollback drops the transaction even on failure, before any actor join.
	let strict = strict_view(fixture)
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
		.map_err(|error| staged(Stage::StrictBaseline, error));
	match (observed, rollback, strict) {
		(Ok(value), Ok(()), Ok(())) => Ok(value),
		(observation, rollback, strict) => Err(io::Error::other(FinishError {
			observation: observation.err(),
			rollback: rollback.err(),
			strict: strict.err(),
		})),
	}
}

fn staged(stage: Stage, source: io::Error) -> io::Error {
	io::Error::new(source.kind(), StageError { stage, source })
}
