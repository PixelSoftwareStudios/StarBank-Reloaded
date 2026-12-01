//! One prewrite attempt composes fixed metadata views with actual same-KTM ADS reads.
//!
//! EAs always use the ordinary bridge; both security views are required. No failed
//! observer falls back to another view. The same-KTM ADS handles request read access,
//! although TxF assigns them writer isolation semantics after writer admission.
//! No source write, EOF change, commit, metadata restoration or runtime activation.

#![forbid(unsafe_code)]

use std::{error::Error, fmt, fs::File, io, io::Write as _};

use super::{
	BEFORE, BasicSnapshot, FileSnapshot, Fixture, MetadataSnapshot, ea, handle,
	prepare_reduced_fixture, security, streams, with_reduced_token,
};

#[derive(Clone, Copy, Debug)]
enum Stage {
	OrdinaryControl,
	BeginTransaction,
	WriterAdmission,
	BeforeNamedStreams,
	SameKtmNamedStreams,
	AfterNamedStreams,
	Rollback,
	StrictBaseline,
}

#[derive(Clone, Copy, Debug)]
enum Field {
	BasicWriter,
	BasicBridge,
	EaOrdinaryBridge,
	SecurityWriter,
	SecurityBridge,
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
			"composed prewrite {:?}: {}",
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
struct FieldError {
	field: Field,
	source: io::Error,
}

impl fmt::Display for FieldError {
	fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(
			output,
			"fixed metadata view {:?}: {}",
			self.field, self.source
		)
	}
}

impl Error for FieldError {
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
		write!(output, "composed prewrite teardown: {self:?}")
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

#[test]
#[ignore = "native NTFS diagnostic; every selected field and same-KTM ADS must pass before mutation"]
fn local_ntfs_transactional_prewrite_composed_metadata_and_same_ktm_streams()
-> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(move || {
		let fixture = Fixture::seed(&root, "prewrite-composed-metadata-and-ads")?;
		require_strict_baseline(&fixture).map_err(|error| staged(Stage::OrdinaryControl, error))?;
		eprintln!(
			"TxF composed prewrite: actual ordinary full rich-metadata positive control passed"
		);
		qualify(&fixture)?;
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

fn qualify(fixture: &Fixture) -> io::Result<()> {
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
				transaction,
				None,
				Err(staged(Stage::WriterAdmission, io::Error::other(error))),
			);
		}
	};
	let observed = (|| {
		observe_fields(fixture, &writer)
			.map_err(|error| staged(Stage::BeforeNamedStreams, error))?;
		let named = streams::read_transacted(&writer, &transaction)
			.map_err(|error| staged(Stage::SameKtmNamedStreams, error))?;
		if named != fixture.metadata.streams {
			return Err(staged(
				Stage::SameKtmNamedStreams,
				io::Error::other(
					"same-KTM complete named-stream snapshot differs from ordinary baseline",
				),
			));
		}
		// Every ADS handle has closed before this same-attempt complete field recheck.
		observe_fields(fixture, &writer).map_err(|error| staged(Stage::AfterNamedStreams, error))
	})();
	let _ = writeln!(
		io::stderr().lock(),
		"TxF composed prewrite: writer_open=true before_mutation=true observation={observed:?}; rollback/full-baseline pending"
	);
	finish(fixture, transaction, Some(writer), observed)?;
	eprintln!(
		"TxF composed prewrite: selected_profile_observed=true same_attempt=true before_mutation=true basic_views=writer_and_bridge ea_view=ordinary_bridge security_views=writer_and_bridge ads_view=same_ktm all_fixture_named_streams_exact=true confirmed_rollback=true full_strict_baseline=true replacement_completed=false"
	);
	Ok(())
}

fn observe_fields(fixture: &Fixture, writer: &File) -> io::Result<()> {
	let target = &fixture.target;
	target
		.require_expected(writer, fixture.opening.fingerprint())
		.map_err(io::Error::other)?;
	check(
		Field::BasicWriter,
		BasicSnapshot::read(writer),
		&fixture.metadata.basic,
	)?;
	check(
		Field::BasicBridge,
		BasicSnapshot::read(&target.bridge),
		&fixture.metadata.basic,
	)?;
	check(
		Field::EaOrdinaryBridge,
		ea::read(&target.bridge),
		&fixture.metadata.ea,
	)?;
	check(
		Field::SecurityWriter,
		security::read(writer),
		fixture.metadata.security(),
	)?;
	check(
		Field::SecurityBridge,
		security::read(&target.bridge),
		fixture.metadata.security(),
	)?;
	// The final expected check repeats parent/source IDs, raw leaf, unnamed bytes/hash
	// and the complete observed basic fields, rather than trusting cached identity.
	target
		.require_expected(writer, fixture.opening.fingerprint())
		.map_err(io::Error::other)
}

fn check<T: PartialEq>(field: Field, result: io::Result<T>, expected: &T) -> io::Result<()> {
	let actual =
		result.map_err(|source| io::Error::new(source.kind(), FieldError { field, source }))?;
	if &actual != expected {
		let _ = writeln!(
			io::stderr().lock(),
			"TxF composed prewrite: field={field:?} differs selected_profile_observed=false"
		);
		return Err(io::Error::other(FieldError {
			field,
			source: io::Error::other("selected metadata differs from exact baseline"),
		}));
	}
	Ok(())
}

fn require_strict_baseline(fixture: &Fixture) -> io::Result<()> {
	let file = fixture
		.target
		.scope
		.open_file(&fixture.target.leaf)
		.map_err(io::Error::other)?;
	let current: FileSnapshot = fixture.target.snapshot(&file).map_err(io::Error::other)?;
	let metadata = MetadataSnapshot::read(&file)?;
	if current.bytes() != BEFORE
		|| current.fingerprint() != fixture.opening.fingerprint()
		|| metadata != fixture.metadata
	{
		return Err(io::Error::other(
			"strict original bytes/fingerprint/full selected metadata differ",
		));
	}
	Ok(())
}

fn finish(
	fixture: &Fixture,
	transaction: handle::Transaction,
	writer: Option<File>,
	observed: io::Result<()>,
) -> io::Result<()> {
	drop(writer);
	let rollback = transaction
		.rollback()
		.map_err(|error| staged(Stage::Rollback, io::Error::other(error)));
	// Consuming rollback drops the owned transaction even on error. Full strict
	// baseline proof is attempted after teardown before any outcome is accepted.
	let strict =
		require_strict_baseline(fixture).map_err(|error| staged(Stage::StrictBaseline, error));
	match (observed, rollback, strict) {
		(Ok(()), Ok(()), Ok(())) => Ok(()),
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
