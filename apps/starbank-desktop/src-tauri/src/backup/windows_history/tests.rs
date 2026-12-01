use super::*;
use crate::backup::take_backup;
use serde_json::{Value, json};
use starbank_editor::PROTOCOL_VERSION;
use starbank_fs::read_snapshot;
use std::{fs, io, num::NonZeroUsize, path::PathBuf};

mod default_managed;

const MAX_BYTES: usize = 4_096;
const ORIGINAL_XML: &str =
	"<Bank><Section name='Player'><Key name='Gold'><Value int='001'/></Key></Section></Bank>\r\n";
const LIVE_XML: &str =
	"<Bank><Section name='Player'><Key name='Gold'><Value int='007'/></Key></Section></Bank>\r\n";
const STREAM_BYTES: &[u8] = b"preserved synthetic source named stream";

#[test]
fn qualified_history_keeps_other_storage_capabilities_separate() {
	assert!(crate::backup::windows_default_managed_backups_qualified());
	assert_eq!(
		serde_json::to_value(crate::batch_backup::batch_backup_capability())
			.expect("shipping manual-backup capability"),
		"adjacent_and_default_managed"
	);
	assert!(crate::backup::can_browse_bank_backups());
	assert!(crate::export::can_create_bank_copy());
	assert!(!crate::export::can_export_bank());
	assert!(starbank_fs::check_replace_scope(Path::new(r"C:\PolicyOnly.SC2Bank")).is_err());
}

fn utf16(text: &str) -> Vec<u8> {
	std::iter::once(0xfeff)
		.chain(text.encode_utf16())
		.flat_map(u16::to_le_bytes)
		.collect()
}
fn app_result<T>(result: Result<T, CommandError>) -> io::Result<T> {
	result.map_err(|error| io::Error::other(format!("{error:?}")))
}
struct Fixture {
	_root: tempfile::TempDir,
	root: PathBuf,
	source: PathBuf,
	stream: PathBuf,
	backup: PathBuf,
	sidecar: PathBuf,
	sidecar_bytes: Vec<u8>,
	session: DesktopSession,
	inventory: InventoryService,
}
impl Fixture {
	fn new() -> io::Result<Self> {
		let temporary = tempfile::tempdir()?;
		let root = temporary.path().canonicalize()?;
		let source = root.join("Fixture.SC2Bank");
		fs::write(&source, utf16(ORIGINAL_XML))?;
		let mut stream_name = source.as_os_str().to_os_string();
		stream_name.push(":synthetic-stream");
		let stream = PathBuf::from(stream_name);
		fs::write(&stream, STREAM_BYTES)?;
		let before = read_snapshot(&source, MAX_BYTES).map_err(io::Error::other)?;
		let guard = WindowsSourceReadGuard::open_expected(&source, before.fingerprint())
			.map_err(io::Error::other)?;
		let mut catalog =
			NativeBackupCatalog::new(NonZeroUsize::new(MAX_BYTES).expect("test bound"));
		let id = catalog
			.create_guarded_adjacent(&backup_source(&source).map_err(io::Error::other)?, &guard)
			.map_err(io::Error::other)?;
		let backup = id.path().to_owned();
		let sidecar = backup.with_extension("bak.json");
		let sidecar_bytes = fs::read(&sidecar)?;
		drop(guard);
		fs::write(&source, utf16(LIVE_XML))?;
		let mut session = DesktopSession::default();
		let control = json!({"schema_version":PROTOCOL_VERSION,"request_id":"open","command":{"kind":"open"}}).to_string();
		app_result(session.open_path(&control, &source))?;
		let mut fixture = Self {
			_root: temporary,
			root,
			source,
			stream,
			backup,
			sidecar,
			sidecar_bytes,
			session,
			inventory: InventoryService::default(),
		};
		fixture.edit("009")?;
		Ok(fixture)
	}
	fn target(&self) -> ActiveTarget {
		let active = self
			.session
			.editor
			.native_active_target()
			.expect("active engine");
		ActiveTarget {
			request_id: "history".into(),
			document_id: active.document_id,
			revision: active.revision.to_string(),
		}
	}
	fn raw(&mut self) -> Vec<u8> {
		let target = self.target();
		self.session.dispatch(&json!({"schema_version":PROTOCOL_VERSION,"request_id":"raw","document_id":target.document_id,"expected_revision":target.revision,"command":{"kind":"raw"}}).to_string(), None).bytes.expect("engine raw")
	}
	fn edit(&mut self, value: &str) -> io::Result<()> {
		let active = self
			.session
			.editor
			.native_active_target()
			.expect("active engine");
		let control = json!({"schema_version":PROTOCOL_VERSION,"request_id":"snapshot","document_id":active.document_id,"expected_revision":active.revision.to_string(),"command":{"kind":"snapshot"}}).to_string();
		let snapshot: Value = serde_json::from_str(&self.session.dispatch(&control, None).json)?;
		let id = snapshot["result"]["payload"]["sections"][0]["keys"][0]["values"][0]["id"]
			.as_str()
			.expect("value ID");
		let reply = self.session.dispatch(&json!({"schema_version":PROTOCOL_VERSION,"request_id":"edit","document_id":active.document_id,"expected_revision":active.revision.to_string(),"command":{"kind":"set_values","payload":{"edits":[{"id":id,"value":value}]}}}).to_string(),None);
		let changed: Value = serde_json::from_str(&reply.json)?;
		assert_eq!(changed["result"]["kind"], "snapshot", "{changed}");
		Ok(())
	}
	fn choose(&mut self) -> io::Result<(ActiveTarget, SelectedBackup)> {
		let target = self.target();
		let listed = app_result(list(
			&mut self.session,
			&target,
			&self.inventory,
			DefaultHistory::Excluded,
		))?;
		assert_eq!(listed.records.len(), 1);
		assert_eq!(listed.rejected_metadata, 0);
		assert_eq!(listed.unavailable_locations, 0);
		let view = serde_json::to_value(listed)?;
		assert_eq!(view["scope"], "adjacent_only");
		assert_eq!(view["records"][0]["placement"], "adjacent");
		assert_eq!(view["records"][0]["health"], "verified");
		let revision = app_result(target.expected())?;
		let backup = app_result(take_backup(&mut self.session, &target, revision, 0))?;
		assert!(take_backup(&mut self.session, &target, revision, 0).is_err());
		Ok((target, backup))
	}
}

#[test]
#[ignore = "requires a native Windows host with an ordinary local NTFS temporary directory"]
fn local_ntfs_history_copy_preserves_dirty_editor_live_bank_and_named_stream() -> io::Result<()> {
	let mut fixture = Fixture::new()?;
	let dirty = fixture.raw();
	assert_eq!(dirty, utf16(&LIVE_XML.replace("007", "009")));
	let current = read_snapshot(&fixture.source, MAX_BYTES).map_err(io::Error::other)?;
	let (target, backup) = fixture.choose()?;
	app_result(validate_export(
		&fixture.session,
		&target,
		&backup,
		&fixture.inventory,
	))?;
	let output = fixture.root.join("Recovered.SC2Bank");
	assert_eq!(
		app_result(publish(
			&fixture.session,
			&target,
			&backup,
			&output,
			&fixture.inventory
		))?,
		"Recovered.SC2Bank"
	);
	assert_eq!(fs::read(&output)?, utf16(ORIGINAL_XML));
	let occupied = fixture.root.join("Occupied.SC2Bank");
	fs::write(&occupied, b"independent occupant")?;
	assert!(
		publish(
			&fixture.session,
			&target,
			&backup,
			&occupied,
			&fixture.inventory
		)
		.is_err()
	);
	assert_eq!(fs::read(&occupied)?, b"independent occupant");
	assert!(
		publish(
			&fixture.session,
			&target,
			&backup,
			&fixture.source,
			&fixture.inventory
		)
		.is_err()
	);
	assert_eq!(
		read_snapshot(&fixture.source, MAX_BYTES)
			.map_err(io::Error::other)?
			.fingerprint(),
		current.fingerprint()
	);
	assert_eq!(fs::read(&fixture.stream)?, STREAM_BYTES);
	assert_eq!(fs::read(&fixture.backup)?, utf16(ORIGINAL_XML));
	assert_eq!(fs::read(&fixture.sidecar)?, fixture.sidecar_bytes);
	assert_eq!(fixture.raw(), dirty);
	assert!(
		fixture
			.session
			.editor
			.native_active_target()
			.expect("active")
			.dirty
	);
	let selected = app_result(fixture.session.selected_for(&target))?.0;
	assert_eq!(selected.fingerprint.as_ref(), Some(current.fingerprint()));
	let undo = fixture.session.dispatch(&json!({"schema_version":PROTOCOL_VERSION,"request_id":"undo","document_id":target.document_id,"expected_revision":target.revision,"command":{"kind":"undo"}}).to_string(),None);
	let undone: Value = serde_json::from_str(&undo.json)?;
	assert_eq!(undone["result"]["kind"], "snapshot");
	assert_eq!(undone["result"]["payload"]["dirty"], false);
	assert_eq!(fixture.raw(), utf16(LIVE_XML));
	Ok(())
}

#[test]
#[ignore = "requires a native Windows host with an ordinary local NTFS temporary directory"]
fn local_ntfs_history_export_refuses_stale_target_record_and_source_after_picker() -> io::Result<()>
{
	let mut fixture = Fixture::new()?;
	let dirty = fixture.raw();
	let current = read_snapshot(&fixture.source, MAX_BYTES).map_err(io::Error::other)?;
	let (target, backup) = fixture.choose()?;
	app_result(validate_export(
		&fixture.session,
		&target,
		&backup,
		&fixture.inventory,
	))?;
	let output = fixture.root.join("Refused.SC2Bank");
	let mut changed: Value = serde_json::from_slice(&fixture.sidecar_bytes)?;
	changed["reason"] = json!("explicit_save");
	fs::write(&fixture.sidecar, serde_json::to_vec(&changed)?)?;
	assert!(
		publish(
			&fixture.session,
			&target,
			&backup,
			&output,
			&fixture.inventory
		)
		.is_err()
	);
	assert!(!output.try_exists()?);
	fs::write(&fixture.sidecar, &fixture.sidecar_bytes)?;
	fs::write(&fixture.backup, utf16(LIVE_XML))?;
	assert!(
		publish(
			&fixture.session,
			&target,
			&backup,
			&output,
			&fixture.inventory
		)
		.is_err()
	);
	assert!(!output.try_exists()?);
	fs::write(&fixture.backup, utf16(ORIGINAL_XML))?;
	let mut wrong = fixture.target();
	wrong.document_id = "foreign-document".into();
	assert!(
		publish(
			&fixture.session,
			&wrong,
			&backup,
			&output,
			&fixture.inventory
		)
		.is_err()
	);
	assert_eq!(fixture.raw(), dirty);
	assert_eq!(
		read_snapshot(&fixture.source, MAX_BYTES)
			.map_err(io::Error::other)?
			.fingerprint(),
		current.fingerprint()
	);
	fixture.edit("010")?;
	assert!(
		publish(
			&fixture.session,
			&target,
			&backup,
			&output,
			&fixture.inventory
		)
		.is_err()
	);
	assert!(!output.try_exists()?);
	let target = fixture.target();
	app_result(validate_export(
		&fixture.session,
		&target,
		&backup,
		&fixture.inventory,
	))?;
	// The preflight guard has been dropped: this external writer must be admitted.
	let external = utf16(&LIVE_XML.replace("007", "011"));
	fs::write(&fixture.source, &external)?;
	assert!(
		publish(
			&fixture.session,
			&target,
			&backup,
			&output,
			&fixture.inventory
		)
		.is_err()
	);
	assert!(!output.try_exists()?);
	assert_eq!(fs::read(&fixture.source)?, external);
	assert_eq!(fixture.raw(), utf16(&LIVE_XML.replace("007", "010")));
	assert_eq!(fs::read(&fixture.stream)?, STREAM_BYTES);
	Ok(())
}
