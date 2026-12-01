use std::{fs, io, num::NonZeroUsize, path::PathBuf};

use serde_json::{Value, json};
use starbank_editor::PROTOCOL_VERSION;
use starbank_fs::{NativeBackupCatalog, read_snapshot};

use super::*;

const MAX_BYTES: usize = 4_096;
const ORIGINAL: &str =
	"<Bank><Section name='Player'><Key name='Gold'><Value int='001'/></Key></Section></Bank>\r\n";
const LIVE: &str =
	"<Bank><Section name='Player'><Key name='Gold'><Value int='007'/></Key></Section></Bank>\r\n";
const STREAM_BYTES: &[u8] = b"unchanged synthetic stream";

fn utf16(xml: &str) -> Vec<u8> {
	std::iter::once(0xfeff)
		.chain(xml.encode_utf16())
		.flat_map(u16::to_le_bytes)
		.collect()
}
fn app<T>(result: Result<T, CommandError>) -> io::Result<T> {
	result.map_err(|error| io::Error::other(format!("{error:?}")))
}

struct Fixture {
	_root: tempfile::TempDir,
	source: PathBuf,
	stream: PathBuf,
	backup: PathBuf,
	sidecar: PathBuf,
	metadata: Vec<u8>,
	engine: DesktopEngine,
	inventory: InventoryService,
}

impl Fixture {
	fn new() -> io::Result<Self> {
		let temporary = tempfile::tempdir()?;
		let root = temporary.path().canonicalize()?;
		let source = root.join("Fixture.SC2Bank");
		fs::write(&source, utf16(ORIGINAL))?;
		let mut stream = source.as_os_str().to_os_string();
		stream.push(":synthetic-stream");
		let stream = PathBuf::from(stream);
		fs::write(&stream, STREAM_BYTES)?;
		let initial = read_snapshot(&source, MAX_BYTES).map_err(io::Error::other)?;
		let guard = WindowsSourceReadGuard::open_expected(&source, initial.fingerprint())
			.map_err(io::Error::other)?;
		let mut catalog =
			NativeBackupCatalog::new(NonZeroUsize::new(MAX_BYTES).expect("test bound"));
		let id = catalog
			.create_guarded_adjacent(&backup_source(&source).map_err(io::Error::other)?, &guard)
			.map_err(io::Error::other)?;
		let backup = id.path().to_owned();
		let sidecar = backup.with_extension("bak.json");
		let metadata = fs::read(&sidecar)?;
		drop(guard);
		fs::write(&source, utf16(LIVE))?;
		let engine = DesktopEngine::default();
		let control = json!({"schema_version":PROTOCOL_VERSION,"request_id":"open","command":{"kind":"open"}}).to_string();
		app(engine
			.engine
			.lock()
			.expect("engine")
			.open_path(&control, &source))?;
		let fixture = Self {
			_root: temporary,
			source,
			stream,
			backup,
			sidecar,
			metadata,
			engine,
			inventory: InventoryService::default(),
		};
		fixture.edit("009")?;
		Ok(fixture)
	}

	fn target(&self) -> ActiveTarget {
		let active = self
			.engine
			.engine
			.lock()
			.expect("engine")
			.editor
			.native_active_target()
			.expect("active");
		ActiveTarget {
			request_id: "status".into(),
			document_id: active.document_id,
			revision: active.revision.to_string(),
		}
	}

	fn command(&self, kind: &str, bytes: Option<&[u8]>) -> starbank_editor::WireReply {
		let target = self.target();
		self.engine.engine.lock().expect("engine").dispatch(&json!({"schema_version":PROTOCOL_VERSION,"request_id":"fixture","document_id":target.document_id,"expected_revision":target.revision,"command":{"kind":kind}}).to_string(), bytes)
	}

	fn edit(&self, value: &str) -> io::Result<()> {
		let reply = self.command("replace_raw", Some(&utf16(&LIVE.replace("007", value))));
		let control: Value = serde_json::from_str(&reply.json)?;
		assert_eq!(control["result"]["kind"], "snapshot", "{control}");
		Ok(())
	}

	fn status(&self) -> io::Result<ActiveBackupStatus> {
		app(for_selection(
			&self.engine,
			&self.inventory,
			&self.target(),
			DefaultBackupStatus::Disabled,
		))
	}

	fn assert_recorded(&self) -> io::Result<()> {
		let status = self.status()?;
		assert_eq!(status.state, Status::Recorded);
		assert_eq!(status.record_count, 1);
		assert_eq!(status.rejected_metadata, 0);
		assert!(status.latest_timestamp_utc.is_some());
		assert!(status.incomplete, "managed scope was not searched");
		Ok(())
	}
}

#[test]
#[ignore = "requires a native Windows host with an ordinary local NTFS temporary directory"]
fn local_ntfs_active_status_is_partial_recorded_metadata_without_payload_integrity_claims()
-> io::Result<()> {
	use std::os::windows::fs::OpenOptionsExt as _;
	const SHARE_NONE: u32 = 0;
	let fixture = Fixture::new()?;
	let target = fixture.target();
	let before = selected(&fixture.engine, &target).expect("pinned selection");
	fixture.assert_recorded()?;

	// The record remains visible when the payload cannot be read, is corrupt, or
	// is absent. Recorded status must never be presented as verified contents.
	let writer = fs::OpenOptions::new()
		.write(true)
		.share_mode(SHARE_NONE)
		.open(&fixture.backup)?;
	assert!(read_snapshot(&fixture.backup, MAX_BYTES).is_err());
	fixture.assert_recorded()?;
	drop(writer);
	fs::write(&fixture.backup, b"unverified synthetic contents")?;
	fixture.assert_recorded()?;
	fs::remove_file(&fixture.backup)?;
	fixture.assert_recorded()?;

	fs::write(&fixture.sidecar, b"{}")?;
	let rejected = fixture.status()?;
	assert_eq!(rejected.state, Status::Unknown);
	assert_eq!(rejected.record_count, 0);
	assert_eq!(rejected.rejected_metadata, 1);
	assert!(rejected.incomplete);
	assert!(rejected.latest_timestamp_utc.is_none());
	fs::write(&fixture.sidecar, &fixture.metadata)?;
	fixture.assert_recorded()?;
	fs::remove_file(&fixture.sidecar)?;
	let empty = fixture.status()?;
	assert_eq!(empty.state, Status::Unknown);
	assert_eq!(empty.record_count, 0);
	assert_eq!(empty.rejected_metadata, 0);
	assert!(empty.incomplete);
	assert!(empty.latest_timestamp_utc.is_none());
	let rendered = serde_json::to_string(&empty)?;
	assert!(!rendered.contains(fixture.source.to_string_lossy().as_ref()));

	assert_eq!(
		selected(&fixture.engine, &target).expect("same selection"),
		before
	);
	assert_eq!(
		read_snapshot(&fixture.source, MAX_BYTES)
			.map_err(io::Error::other)?
			.fingerprint(),
		&before.fingerprint
	);
	assert_eq!(fs::read(&fixture.source)?, utf16(LIVE));
	assert_eq!(fs::read(&fixture.stream)?, STREAM_BYTES);
	assert_eq!(
		fixture.command("raw", None).bytes.expect("dirty bytes"),
		utf16(&LIVE.replace("007", "009"))
	);
	let undo: Value = serde_json::from_str(&fixture.command("undo", None).json)?;
	assert_eq!(undo["result"]["kind"], "snapshot");
	assert_eq!(undo["result"]["payload"]["dirty"], false);
	assert_eq!(
		fixture.command("raw", None).bytes.expect("restored bytes"),
		utf16(LIVE)
	);
	Ok(())
}

#[test]
#[ignore = "requires a native Windows host with an ordinary local NTFS temporary directory"]
fn local_ntfs_active_status_refuses_stale_target_and_changed_source() -> io::Result<()> {
	let fixture = Fixture::new()?;
	let stale = fixture.target();
	let mut foreign = fixture.target();
	foreign.document_id = "foreign-document".into();
	assert!(
		for_selection(
			&fixture.engine,
			&fixture.inventory,
			&foreign,
			DefaultBackupStatus::Disabled
		)
		.is_err()
	);
	fixture.edit("010")?;
	assert!(
		for_selection(
			&fixture.engine,
			&fixture.inventory,
			&stale,
			DefaultBackupStatus::Disabled
		)
		.is_err()
	);
	fixture.assert_recorded()?;
	let target = fixture.target();
	let before = selected(&fixture.engine, &target).expect("pinned selection");
	let external = utf16(&LIVE.replace("007", "011"));
	fs::write(&fixture.source, &external)?;
	assert!(
		for_selection(
			&fixture.engine,
			&fixture.inventory,
			&target,
			DefaultBackupStatus::Disabled
		)
		.is_err()
	);
	assert_eq!(
		selected(&fixture.engine, &target).expect("cached selection unchanged"),
		before
	);
	assert_eq!(
		fixture.command("raw", None).bytes.expect("dirty bytes"),
		utf16(&LIVE.replace("007", "010"))
	);
	assert_eq!(fs::read(&fixture.source)?, external);
	assert_eq!(fs::read(&fixture.stream)?, STREAM_BYTES);
	assert_eq!(fs::read(&fixture.sidecar)?, fixture.metadata);
	assert_eq!(fs::read(&fixture.backup)?, utf16(ORIGINAL));
	Ok(())
}

mod default;
