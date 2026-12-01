use super::*;
use starbank_fs::WindowsDefaultBackupDirectory;

const APP_ID: &str = "org.starbank-reloaded.active-status-fixture";

#[test]
#[ignore = "requires native Windows with an ordinary local NTFS temporary directory"]
fn local_ntfs_active_default_status_is_metadata_only_partial_and_read_only() -> io::Result<()> {
	use std::os::windows::fs::OpenOptionsExt as _;
	let fixture = Fixture::new()?;
	fs::remove_file(&fixture.sidecar)?;
	let data = fixture._root.path().canonicalize()?.join("Data");
	fs::create_dir(&data)?;
	let host = data.join(APP_ID);
	let status = |admission| {
		app(for_selection(
			&fixture.engine,
			&fixture.inventory,
			&fixture.target(),
			admission,
		))
	};
	let absent = status(DefaultBackupStatus::Resolved(&host))?;
	assert_eq!(absent.state, Status::Unknown);
	assert!(absent.incomplete);
	assert!(
		!host.exists(),
		"status must not provision the host data namespace"
	);
	let directory = WindowsDefaultBackupDirectory::prepare(&host).map_err(io::Error::other)?;
	let guard = WindowsSourceReadGuard::open(&fixture.source).map_err(io::Error::other)?;
	let mut catalog = NativeBackupCatalog::new(NonZeroUsize::new(MAX_BYTES).expect("test bound"));
	let id = catalog
		.create_guarded_default(
			&backup_source(&fixture.source).map_err(io::Error::other)?,
			&guard,
			&directory,
		)
		.map_err(io::Error::other)?;
	let sidecar = id.path().with_extension("bak.json");
	let record = fs::read(&sidecar)?;
	drop(guard);
	drop(directory);
	let held = fs::OpenOptions::new()
		.read(true)
		.share_mode(0)
		.open(id.path())?;
	let observed = status(DefaultBackupStatus::Resolved(&host))?;
	assert_eq!(observed.state, Status::Recorded);
	assert_eq!(observed.record_count, 1);
	assert_eq!(observed.rejected_metadata, 0);
	assert!(observed.incomplete, "custom history remains unsupported");
	assert!(observed.latest_timestamp_utc.is_some());
	for admission in [
		DefaultBackupStatus::Disabled,
		DefaultBackupStatus::Unavailable,
	] {
		let negative = status(admission)?;
		assert_eq!(negative.state, Status::Unknown);
		assert_eq!(negative.record_count, 0);
		assert!(negative.incomplete);
	}
	drop(held);
	fs::remove_file(id.path())?;
	assert_eq!(
		status(DefaultBackupStatus::Resolved(&host))?.state,
		Status::Recorded
	);
	fs::write(&sidecar, b"invalid record")?;
	let suspect = status(DefaultBackupStatus::Resolved(&host))?;
	assert_eq!(suspect.state, Status::Unknown);
	assert_eq!(suspect.record_count, 0);
	assert!(suspect.rejected_metadata > 0);
	assert!(suspect.incomplete);
	fs::write(&sidecar, &record)?;
	let target = fixture.target();
	let mut stale = fixture.target();
	stale.revision = "0".into();
	assert!(
		for_selection(
			&fixture.engine,
			&fixture.inventory,
			&stale,
			DefaultBackupStatus::Resolved(&host)
		)
		.is_err()
	);
	let moved = data.join("Previous host");
	fs::rename(&host, &moved)?;
	fs::create_dir(&host)?;
	assert_eq!(
		status(DefaultBackupStatus::Resolved(&host))?.state,
		Status::Unknown
	);
	assert!(!host.join("Backups").exists());
	assert_eq!(fs::read(&fixture.source)?, utf16(LIVE));
	assert_eq!(fs::read(&fixture.stream)?, STREAM_BYTES);
	assert_eq!(
		fs::read(moved.join("Backups").join(sidecar.file_name().unwrap()))?,
		record
	);
	let before = fixture
		.engine
		.engine
		.lock()
		.expect("engine")
		.editor
		.native_active_target()
		.expect("active");
	assert_eq!(before.revision.to_string(), target.revision);
	assert_eq!(before.document_id, target.document_id);
	assert_eq!(
		fixture.command("raw", None).bytes.expect("dirty bytes"),
		utf16(&LIVE.replace("007", "009"))
	);
	let undo = fixture.command("undo", None);
	let reply: Value = serde_json::from_str(&undo.json)?;
	assert_eq!(reply["result"]["kind"], "snapshot");
	assert_eq!(reply["result"]["payload"]["dirty"], false);
	assert_eq!(
		fixture.command("raw", None).bytes.expect("undo bytes"),
		utf16(LIVE)
	);
	eprintln!(
		"Windows active default status: real managed sidecar without payload access, disabled/unavailable/absent/changed host conservative states, stale revision refusal and dirty engine/source/ADS preservation verified"
	);
	Ok(())
}
