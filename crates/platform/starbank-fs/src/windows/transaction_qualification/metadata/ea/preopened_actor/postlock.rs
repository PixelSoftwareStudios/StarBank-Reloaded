//! Ordinary EA-only handle admission after preparing and closing a TxF data writer.

use std::{error::Error, io};

use super::{
	AFTER, Fixture, SetReport, abort_before_join,
	actor::{self, Client, OpenResult, Purpose},
	check_active_view, commit_preserving, fresh_control, handle, prepare, prepare_reduced_fixture,
	require_active_eas, require_active_source_view, require_ordinary_marker, with_reduced_token,
};

enum Boundary {
	OpenRefused(i32),
	SetRefused(SetReport),
}

#[test]
#[ignore = "native NTFS diagnostic; an active EA write deliberately fails strict qualification"]
fn local_ntfs_transactional_postlock_ea_actor_refuses_change() -> Result<(), Box<dyn Error>> {
	let temporary = tempfile::tempdir()?;
	let root = prepare_reduced_fixture(&temporary)?;
	with_reduced_token(move || {
		let control = Fixture::seed(&root, "postlock-ea-control")?;
		fresh_control(&control)?;
		eprintln!("TxF post-lock EA actor: fresh bridge-only marker control passed");
		let active = Fixture::seed(&root, "postlock-ea-transaction")?;
		actor::with_session(&active.target, |actor| qualify(&active, actor))?;
		Ok(())
	})?;
	temporary.close()?;
	Ok(())
}

fn qualify(fixture: &Fixture, actor: &Client) -> io::Result<()> {
	let target = &fixture.target;
	let transaction = handle::Transaction::begin().map_err(io::Error::other)?;
	let prepared = (|| {
		let writer = target
			.checked_writer(&transaction, fixture.opening.fingerprint())
			.map_err(|error| {
				io::Error::other(format!(
					"prepare checked TxF writer with no EA actor handle: {error}"
				))
			})?;
		prepare(target, &fixture.opening, &writer)
	})();
	if let Err(error) = prepared {
		return Err(abort_before_join(transaction, error));
	}
	// No EA actor handle exists yet. The checked writer is closed and TxF remains active.
	let boundary = match observe_active(fixture, actor) {
		Ok(boundary) => boundary,
		Err(error) => return Err(abort_before_join(transaction, error)),
	};
	commit_preserving(fixture, transaction)?;
	if matches!(boundary, Boundary::OpenRefused(_)) {
		// A refused open never produced a handle. Prove release with a fresh open on
		// the same independently reduced actor. Set-refused cases retain their handle.
		actor.require_opened(&fixture.metadata.ea)?;
	}
	require_ordinary_marker(fixture, actor, AFTER)?;
	match boundary {
		Boundary::OpenRefused(code) => eprintln!(
			"TxF post-lock EA actor: boundary=active_open_exclusion win32={code} qualified=true replacement_completed=true"
		),
		Boundary::SetRefused(report) => eprintln!(
			"TxF post-lock EA actor: boundary=active_set_exclusion {report} qualified=true replacement_completed=true"
		),
	}
	Ok(())
}

fn observe_active(fixture: &Fixture, actor: &Client) -> io::Result<Boundary> {
	match actor.open(Purpose::Active)? {
		OpenResult::Refused(code) => {
			eprintln!("TxF post-lock EA actor: active open refused win32={code}");
			require_active_eas(fixture)?;
			require_active_source_view(fixture)?;
			Ok(Boundary::OpenRefused(code))
		}
		OpenResult::Opened(snapshot) => {
			if snapshot != fixture.metadata.ea {
				eprintln!(
					"TxF post-lock EA actor: boundary=unsupported_ea_mutation qualified=false"
				);
				return Err(io::Error::other(
					"newly opened active actor EAs differ from the baseline",
				));
			}
			let report = actor.set(Purpose::Active)?;
			eprintln!("TxF post-lock EA actor: active set {report}");
			check_active_view(fixture, report)?;
			Ok(Boundary::SetRefused(report))
		}
	}
}
