//! Actual native callbacks on owned NTFS fixtures; no picker UI or power-loss proof.
//! Preflight releases grants; publish reacquires and verifies the exact reviewed pair.
mod fixture;

use super::windows_default::publish;
use crate::commands::CommandError;
use fixture::{DIRTY, Fixture, LIVE, MAX_BYTES, ORIGINAL, STREAM, app_result, utf16};
use serde_json::{Value, json};
use starbank_editor::PROTOCOL_VERSION;
use starbank_fs::{CommitOutcome, WindowsDefaultBackupDirectory, read_snapshot};
use std::{fs, io};
const OCCUPANT: &[u8] = b"unchanged independent occupant";

#[test]
#[ignore = "requires native Windows and ordinary local NTFS"]
fn local_ntfs_default_history_copy_preserves_dirty_editor_source_and_review() -> io::Result<()> {
	let mut f = Fixture::new()?;
	let current = read_snapshot(&f.source, MAX_BYTES).map_err(io::Error::other)?;
	let payload = fs::read(f.record.id().path())?;
	let sidecar = f.record.id().path().with_extension("bak.json");
	let metadata = fs::read(&sidecar)?;
	let (target, cancelled) = f.choose()?;
	f.preflight(&target, &cancelled)?;
	drop(cancelled);
	assert!(
		f.session.backup_selection.is_none(),
		"cancel does not restore consumed review"
	);
	f.unchanged(current.fingerprint())?;
	let (target, selected) = f.choose()?;
	f.preflight(&target, &selected)?;
	let output = f.root.join("Recovered.SC2Bank");
	assert_eq!(
		app_result(publish(
			&f.session,
			&target,
			&selected,
			&output,
			&f.inventory,
			&f.host
		))?,
		"Recovered.SC2Bank"
	);
	assert_eq!(fs::read(output)?, utf16(ORIGINAL));
	let occupied = f.root.join("Occupied.SC2Bank");
	fs::write(&occupied, OCCUPANT)?;
	for path in [&occupied, &f.source] {
		assert!(matches!(
			publish(&f.session, &target, &selected, path, &f.inventory, &f.host),
			Err(CommandError::WriteRejected(_))
		));
	}
	assert_eq!(fs::read(occupied)?, OCCUPANT);
	assert_eq!(fs::read(f.record.id().path())?, payload);
	assert_eq!(fs::read(sidecar)?, metadata);
	f.unchanged(current.fingerprint())?;
	let target = f.target();
	let undo = f.session.dispatch(&json!({"schema_version":PROTOCOL_VERSION,"request_id":"undo","document_id":target.document_id,"expected_revision":target.revision,"command":{"kind":"undo"}}).to_string(), None);
	let undone: Value = serde_json::from_str(&undo.json)?;
	assert_eq!(undone["result"]["payload"]["dirty"], false);
	assert_eq!(f.raw(), utf16(LIVE));
	Ok(())
}

#[test]
#[ignore = "requires native Windows and ordinary local NTFS"]
fn local_ntfs_default_history_export_rejects_replaced_directory() -> io::Result<()> {
	let mut f = Fixture::new()?;
	let current = read_snapshot(&f.source, MAX_BYTES).map_err(io::Error::other)?;
	let (target, selected) = f.choose()?;
	f.preflight(&target, &selected)?;
	let backup = f.record.id().path();
	let path = backup.parent().expect("directory");
	let payload = fs::read(backup)?;
	let sidecar = backup.with_extension("bak.json");
	let metadata = fs::read(&sidecar)?;
	// A real rename proves that preflight released its complete directory grant.
	fs::rename(path, f.host.join("RetiredBackups"))?;
	fs::create_dir(path)?;
	let replacement = WindowsDefaultBackupDirectory::open_existing(&f.host)
		.map_err(io::Error::other)?
		.expect("replacement");
	assert_ne!(replacement.identity(), f.directory_id);
	for (path, bytes) in [
		(backup, payload.as_slice()),
		(sidecar.as_path(), metadata.as_slice()),
	] {
		assert!(matches!(
			replacement.create_new(path.file_name().expect("leaf"), bytes, MAX_BYTES),
			CommitOutcome::CommittedVerified(_)
		));
	}
	drop(replacement);
	let output = f.root.join("Refused.SC2Bank");
	assert!(matches!(
		publish(
			&f.session,
			&target,
			&selected,
			&output,
			&f.inventory,
			&f.host
		),
		Err(CommandError::InvalidControl)
	));
	assert!(!output.try_exists()?);
	assert_eq!(fs::read(backup)?, payload);
	assert_eq!(fs::read(sidecar)?, metadata);
	f.unchanged(current.fingerprint())?;
	Ok(())
}

#[derive(Clone, Copy, Debug)]
enum Changed {
	Record,
	Source,
	Target,
	MissingFolder,
}

#[test]
#[ignore = "requires native Windows and ordinary local NTFS"]
fn local_ntfs_default_history_export_rechecks_picker_changes() -> io::Result<()> {
	for phase in [
		Changed::Record,
		Changed::Source,
		Changed::Target,
		Changed::MissingFolder,
	] {
		let mut f = Fixture::new()?;
		let current = read_snapshot(&f.source, MAX_BYTES).map_err(io::Error::other)?;
		let (target, selected) = f.choose()?;
		f.preflight(&target, &selected)?;
		let output = f.root.join("Refused.SC2Bank");
		match phase {
			Changed::Record => {
				let sidecar = f.record.id().path().with_extension("bak.json");
				let mut changed: Value = serde_json::from_slice(&fs::read(&sidecar)?)?;
				changed["reason"] = json!("before_restore");
				fs::remove_file(&sidecar)?;
				let directory = WindowsDefaultBackupDirectory::open_existing(&f.host)
					.map_err(io::Error::other)?
					.expect("existing");
				assert!(matches!(
					directory.create_new(
						sidecar.file_name().expect("sidecar"),
						&serde_json::to_vec(&changed)?,
						MAX_BYTES
					),
					CommitOutcome::CommittedVerified(_)
				));
			}
			Changed::Source => fs::write(&f.source, utf16(ORIGINAL))?,
			Changed::Target => f.edit(ORIGINAL)?,
			Changed::MissingFolder => fs::rename(
				f.record.id().path().parent().expect("directory"),
				f.host.join("RetiredBackups"),
			)?,
		}
		assert!(
			publish(
				&f.session,
				&target,
				&selected,
				&output,
				&f.inventory,
				&f.host
			)
			.is_err(),
			"changed phase {phase:?}"
		);
		assert!(!output.try_exists()?);
		assert_eq!(fs::read(&f.stream)?, STREAM);
		match phase {
			Changed::Source => {
				assert_eq!(fs::read(&f.source)?, utf16(ORIGINAL));
				assert_eq!(f.raw(), utf16(DIRTY));
			}
			Changed::Target => {
				assert_eq!(
					read_snapshot(&f.source, MAX_BYTES)
						.map_err(io::Error::other)?
						.fingerprint(),
					current.fingerprint()
				);
				assert_eq!(f.raw(), utf16(ORIGINAL));
			}
			Changed::Record | Changed::MissingFolder => f.unchanged(current.fingerprint())?,
		}
		if matches!(phase, Changed::MissingFolder) {
			assert!(
				!f.host.join("Backups").try_exists()?,
				"export never provisions missing folder"
			);
		}
	}
	Ok(())
}
