use std::path::{Path, PathBuf};

use sc2bank::{Limits, parse};
use serde::Serialize;
use starbank_editor::{ExportSigning, Session};
use starbank_fs::{
	BackupPlacement, CommitIntent, CommitOutcome, Fingerprint, NativeBackupPolicy, backup_source,
	check_replace_scope, commit,
};

use crate::{
	args::{BankArgs, DestinationArgs, OptionalSigningArgs},
	backup,
	bank::{SignatureState, invalid_context, signing_context},
	diff::BankDiff,
	discovery::DisplayPath,
	failure::{ErrorCode, Failure, Status},
	input,
	output::{self, CommandName, Publication},
	patch::Patch,
};

pub(crate) struct Target {
	path: Option<PathBuf>,
	overwrite: Option<BackupPreference>,
	dry_run: bool,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum BackupPreference {
	Automatic,
	Requested,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum EffectPlan<'target> {
	PreviewOnly,
	CreateNew {
		#[serde(skip)] // The report already carries the destination.
		path: &'target Path,
	},
	ReplaceWithAdjacentBackup {
		#[serde(skip)]
		path: &'target Path,
		backup_policy: BackupPreference,
	},
	Unchanged,
}

impl Target {
	pub(crate) fn amend(args: DestinationArgs, input: &Path) -> Self {
		Self {
			path: args
				.output
				.or_else(|| args.in_place.then(|| input.to_owned())),
			overwrite: args.in_place.then_some(if args.backup {
				BackupPreference::Requested
			} else {
				BackupPreference::Automatic
			}),
			dry_run: args.dry_run,
		}
	}

	pub(crate) fn export(path: PathBuf, dry_run: bool) -> Self {
		Self {
			path: Some(path),
			overwrite: None,
			dry_run,
		}
	}

	fn effect(&self, source_changed: bool) -> EffectPlan<'_> {
		match (self.path.as_deref(), self.overwrite) {
			(None, _) => EffectPlan::PreviewOnly,
			(Some(_), Some(_)) if !source_changed => EffectPlan::Unchanged,
			(Some(path), Some(backup_policy)) => EffectPlan::ReplaceWithAdjacentBackup {
				path,
				backup_policy,
			},
			(Some(path), None) => EffectPlan::CreateNew { path },
		}
	}
}

pub(crate) enum Operation {
	Sign,
	Edit(PathBuf, OptionalSigningArgs),
	Export(OptionalSigningArgs),
}

impl Operation {
	fn command_name(&self) -> CommandName {
		match self {
			Self::Sign => CommandName::Sign,
			Self::Edit(..) => CommandName::Edit,
			Self::Export(_) => CommandName::Export,
		}
	}

	fn signing_args(&self) -> Option<&OptionalSigningArgs> {
		match self {
			Self::Sign => None,
			Self::Edit(_, args) | Self::Export(args) => Some(args),
		}
	}
}

pub(crate) fn write(
	bank: BankArgs,
	target: Target,
	operation: Operation,
	json: bool,
) -> Result<Status, Failure> {
	let limits = Limits::default();
	let source = input::read(&bank.file, limits.document_bytes)?;
	let patch = match &operation {
		Operation::Edit(path, _) => {
			Some(Patch::read_for_bank(path, source.fingerprint().sha256())?)
		}
		_ => None,
	};
	let context_path = target.path.as_deref().unwrap_or(&bank.file);
	let context = signing_context(context_path, bank.context)?;
	let mut session = Session::open(source.bytes(), limits, context.clone())?;
	if let Some(patch) = patch {
		patch.apply(&mut session)?;
	}

	let flags = operation.signing_args();
	let policy = match (flags, context.as_ref()) {
		(None, context) => ExportSigning::Sign(context.ok_or_else(invalid_context)?),
		(Some(options), Some(context)) if !options.no_resign => ExportSigning::Sign(context),
		_ => ExportSigning::Preserve,
	};
	let prepared = session.prepare(session.revision(), policy)?;
	let status = SignatureState::from(prepared.signature_status());
	let needs_confirmation = matches!(
		status,
		SignatureState::Malformed
			| SignatureState::MissingContext
			| SignatureState::Unsupported
			| SignatureState::Invalid
	) && !flags.is_some_and(|options| options.allow_stale_signature);
	let before = parse(source.bytes(), limits)?;
	let after = parse(prepared.bytes(), limits)?;
	let diff = BankDiff::new(&before, &after);
	let effect = target.effect(diff.source_changed);
	let mut report = WriteReport {
		destination: target.path.as_deref().map(DisplayPath::new),
		revision: prepared.revision().to_string(),
		signature: status,
		diff,
		effect,
		outcome: Outcome::Prepared,
		requires_signature_confirmation: needs_confirmation,
		backup: None,
		recovery: None,
	};

	let status = match (target.dry_run, effect) {
		(true, _) => Status::Success,
		(false, EffectPlan::Unchanged) => {
			report.outcome = Outcome::Unchanged;
			Status::Success
		}
		(false, _) if needs_confirmation => {
			return Err(Failure::new(
				Status::Validation,
				ErrorCode::StaleSignature,
				"The prepared signature needs verification or explicit --allow-stale-signature.",
			));
		}
		(false, EffectPlan::PreviewOnly) => {
			return Err(Failure::new(
				Status::Usage,
				ErrorCode::InvalidArguments,
				"Choose --output, --in-place or --dry-run.",
			));
		}
		(false, EffectPlan::CreateNew { path }) => apply_effect(
			commit(
				path,
				prepared.bytes(),
				CommitIntent::CreateNew,
				limits.document_bytes,
			),
			&mut report,
		)?,
		(
			false,
			EffectPlan::ReplaceWithAdjacentBackup {
				path,
				backup_policy,
			},
		) => publish_replacement(
			path,
			backup_policy,
			prepared.bytes(),
			source.fingerprint(),
			limits,
			&mut report,
		)?,
	};

	let publication = match report.outcome {
		Outcome::Prepared | Outcome::Unchanged => Publication::None,
		Outcome::CommittedVerified | Outcome::CommitUncertain => Publication::Possible,
	};
	let delivery = output::report(json, operation.command_name(), &report, |out| {
		writeln!(
			out,
			"{:?}. Signature {:?}. {} projected section changes.",
			report.outcome,
			report.signature,
			report.diff.sections.len()
		)?;
		if report.requires_signature_confirmation {
			writeln!(out, "Writing these bytes requires signature confirmation.")?;
		}
		if let Some(path) = &report.recovery {
			writeln!(
				out,
				"Recovery location: {:?}. Inspect it before retrying.",
				path
			)?;
		}
		Ok(())
	});
	Ok(output::finish(delivery, status, publication))
}

fn publish_replacement(
	path: &Path,
	backup_policy: BackupPreference,
	bytes: &[u8],
	expected: &Fingerprint,
	limits: Limits,
	report: &mut WriteReport<'_>,
) -> Result<Status, Failure> {
	let source = backup_source(path)?;
	check_replace_scope(path)?;
	let policy = match backup_policy {
		BackupPreference::Automatic => {
			NativeBackupPolicy::FirstInSession(BackupPlacement::Adjacent)
		}
		BackupPreference::Requested => NativeBackupPolicy::Explicit,
	};
	let effect = backup::catalog(limits)?.overwrite(&source, expected, bytes, policy)?;
	report.backup = effect
		.backup
		.as_ref()
		.map(|id| id.path().to_string_lossy().into_owned());
	apply_effect(effect.commit, report).map_err(|failure| match effect.backup {
		Some(id) => failure.with_backup_path(id.path()),
		None => failure,
	})
}

fn apply_effect(effect: CommitOutcome, report: &mut WriteReport<'_>) -> Result<Status, Failure> {
	match effect {
		CommitOutcome::CommittedVerified(receipt) => {
			report.outcome = Outcome::CommittedVerified;
			report.recovery = receipt
				.recovery()
				.map(|artifact| artifact.path().to_string_lossy().into_owned());
			Ok(Status::Success)
		}
		CommitOutcome::RejectedUnchanged(error) => Err(error.into()),
		CommitOutcome::CommitUncertain(issue) => {
			report.outcome = Outcome::CommitUncertain;
			report.recovery = Some(issue.recovery().path().to_string_lossy().into_owned());
			Ok(Status::Uncertain)
		}
	}
}

#[derive(Debug, Serialize)]
struct WriteReport<'source> {
	destination: Option<DisplayPath<'source>>,
	revision: String,
	signature: SignatureState,
	diff: BankDiff<'source>,
	effect: EffectPlan<'source>,
	outcome: Outcome,
	requires_signature_confirmation: bool,
	backup: Option<String>,
	recovery: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
	Prepared,
	Unchanged,
	CommittedVerified,
	CommitUncertain,
}
