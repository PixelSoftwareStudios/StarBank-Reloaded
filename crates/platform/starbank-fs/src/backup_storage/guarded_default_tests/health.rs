//! Real paired files under the held default grant; no fabricated storage outcomes.
//!
//! Payload missing maps to Missing; corrupt/oversized/nonprivate maps to Unverified.
//! Invalid private or inherited sidecars reject metadata; missing sidecars add no record.
//! A valid changed sidecar may load, but must fail an earlier reviewed-record read.

use super::*;
use crate::backup_metadata::MAX_METADATA_BYTES;

#[derive(Clone, Copy, Debug)]
enum Profile {
	MissingPayload,
	CorruptPayload,
	OversizedPayload,
	InheritedPayload,
	MissingSidecar,
	CorruptSidecar,
	OversizedSidecar,
	InheritedSidecar,
	ChangedSidecarRecord,
}

#[test]
#[ignore = "requires verified reduced-token execution on native local NTFS"]
fn local_ntfs_default_catalog_health_uses_scoped_private_pair_reads() -> Result<(), Box<dyn Error>>
{
	for profile in [
		Profile::MissingPayload,
		Profile::CorruptPayload,
		Profile::OversizedPayload,
		Profile::InheritedPayload,
		Profile::MissingSidecar,
		Profile::CorruptSidecar,
		Profile::OversizedSidecar,
		Profile::InheritedSidecar,
		Profile::ChangedSidecarRecord,
	] {
		let temporary = tempfile::tempdir()?;
		let root = prepare_reduced_fixture(&temporary)?;
		with_reduced_token(|| qualify(&root, profile))?;
		temporary.close()?;
	}
	Ok(())
}

fn qualify(root: &Path, profile: Profile) -> Result<(), Box<dyn Error>> {
	let fixture = Fixture::new(root)?;
	let mut created = catalog();
	let id = created.create_guarded_default(&fixture.source, &fixture.guard, &fixture.directory)?;
	let reviewed = created.get(&id).expect("real published pair").0.clone();
	let sidecar = sidecar_path(id.path());
	let metadata = fs::read(&sidecar)?;
	match profile {
		Profile::MissingPayload => fs::remove_file(id.path())?,
		Profile::CorruptPayload => {
			fs::remove_file(id.path())?;
			let mut changed = BANK.to_vec();
			changed[0] ^= 1;
			private_file(&fixture.directory, id.path(), &changed)?;
		}
		Profile::OversizedPayload => {
			fs::remove_file(id.path())?;
			private_file(&fixture.directory, id.path(), &vec![b'x'; MAX_BYTES + 1])?;
		}
		Profile::InheritedPayload => {
			fs::remove_file(id.path())?;
			fs::write(id.path(), BANK)?;
			assert_eq!(read_snapshot(id.path(), MAX_BYTES)?.bytes(), BANK);
			assert!(matches!(
				fixture
					.directory
					.read_snapshot(id.path().file_name().expect("payload"), 0),
				Err(StorageError::UnsafeMetadata(_))
			));
		}
		Profile::MissingSidecar => fs::remove_file(&sidecar)?,
		Profile::CorruptSidecar => {
			fs::remove_file(&sidecar)?;
			private_file(&fixture.directory, &sidecar, b"{")?;
		}
		Profile::OversizedSidecar => {
			fs::remove_file(&sidecar)?;
			private_file(
				&fixture.directory,
				&sidecar,
				&vec![b' '; MAX_METADATA_BYTES + 1],
			)?;
		}
		Profile::InheritedSidecar => {
			fs::remove_file(&sidecar)?;
			fs::write(&sidecar, &metadata)?;
			assert_eq!(read_snapshot(&sidecar, MAX_BYTES)?.bytes(), metadata);
			assert!(matches!(
				fixture
					.directory
					.read_snapshot(sidecar.file_name().expect("sidecar"), 0),
				Err(StorageError::UnsafeMetadata(_))
			));
		}
		Profile::ChangedSidecarRecord => {
			let mut changed: serde_json::Value = serde_json::from_slice(&metadata)?;
			changed["reason"] = serde_json::Value::String("before_restore".to_owned());
			fs::remove_file(&sidecar)?;
			private_file(&fixture.directory, &sidecar, &serde_json::to_vec(&changed)?)?;
		}
	}
	let before_load = contents(fixture.directory.path())?;
	let mut loaded = catalog();
	let rejected = loaded.load_guarded_default(
		&fixture.source,
		&fixture.guard,
		&fixture.directory,
		BackupVerification::Verify,
	)?;
	match profile {
		Profile::MissingPayload => {
			assert_eq!(rejected, 0);
			assert_eq!(
				loaded.get(&id).expect("missing payload record visible").1,
				BackupHealth::Missing
			);
		}
		Profile::CorruptPayload | Profile::OversizedPayload | Profile::InheritedPayload => {
			assert_eq!(rejected, 0);
			assert_eq!(
				loaded.get(&id).expect("suspect payload record visible").1,
				BackupHealth::Unverified
			);
		}
		Profile::MissingSidecar => {
			assert_eq!(rejected, 0);
			assert!(loaded.history(&fixture.source).is_empty());
		}
		Profile::CorruptSidecar | Profile::OversizedSidecar | Profile::InheritedSidecar => {
			assert_eq!(rejected, 1);
			assert!(loaded.history(&fixture.source).is_empty());
		}
		Profile::ChangedSidecarRecord => {
			assert_eq!(rejected, 0);
			let (record, health) = loaded.get(&id).expect("new valid record observed");
			assert_ne!(record, &reviewed);
			assert_eq!(health, BackupHealth::Verified);
		}
	}
	assert!(
		loaded
			.read_verified_guarded_default(&reviewed, &fixture.guard, &fixture.directory)
			.is_err(),
		"reviewed read rejects changed pair: {profile:?}"
	);
	assert_eq!(
		contents(fixture.directory.path())?,
		before_load,
		"health observation does not mutate fixture: {profile:?}"
	);
	fixture.unchanged()?;
	eprintln!(
		"Default guarded catalog exact observed health and reviewed-read refusal: {profile:?}"
	);
	Ok(())
}
