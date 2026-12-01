//! Synthetic native engine and paired managed backup; all grants dropped before return.

use crate::{
	backup::{BackupSelection, Location, SelectedBackup, take_backup},
	commands::CommandError,
	inventory::InventoryService,
	save::{ActiveTarget, DesktopSession},
};
use serde_json::{Value, json};
use starbank_editor::PROTOCOL_VERSION;
use starbank_fs::{
	BackupRecord, NativeBackupCatalog, WindowsDefaultBackupDirectory, WindowsDirectoryIdentity,
	WindowsSourceReadGuard, backup_source, read_snapshot,
};
use std::{fs, io, num::NonZeroUsize, path::PathBuf};

pub(super) const MAX_BYTES: usize = 4_096;
const APP_ID: &str = "org.starbank.export.synthetic";
pub(super) const ORIGINAL: &str =
	"<Bank><Section name='Player'><Key name='Gold'><Value int='001'/></Key></Section></Bank>\r\n";
pub(super) const LIVE: &str =
	"<Bank><Section name='Player'><Key name='Gold'><Value int='007'/></Key></Section></Bank>\r\n";
pub(super) const DIRTY: &str =
	"<Bank><Section name='Player'><Key name='Gold'><Value int='009'/></Key></Section></Bank>\r\n";
pub(super) const STREAM: &[u8] = b"preserved owned source named stream";

pub(super) fn utf16(text: &str) -> Vec<u8> {
	std::iter::once(0xfeff)
		.chain(text.encode_utf16())
		.flat_map(u16::to_le_bytes)
		.collect()
}
pub(super) fn app_result<T>(result: Result<T, CommandError>) -> io::Result<T> {
	result.map_err(|error| io::Error::other(format!("{error:?}")))
}
pub(super) struct Fixture {
	_owned: tempfile::TempDir,
	pub(super) root: PathBuf,
	pub(super) host: PathBuf,
	pub(super) source: PathBuf,
	pub(super) stream: PathBuf,
	pub(super) record: BackupRecord,
	pub(super) directory_id: WindowsDirectoryIdentity,
	pub(super) session: DesktopSession,
	pub(super) inventory: InventoryService,
}
impl Fixture {
	pub(super) fn new() -> io::Result<Self> {
		let owned = tempfile::tempdir()?;
		let root = owned.path().canonicalize()?;
		let source = root.join("Fixture.SC2Bank");
		fs::write(&source, utf16(ORIGINAL))?;
		let stream = root.join("Fixture.SC2Bank:ExportFixture:$DATA");
		fs::write(&stream, STREAM)?;
		let original = read_snapshot(&source, MAX_BYTES).map_err(io::Error::other)?;
		let guard = WindowsSourceReadGuard::open_expected(&source, original.fingerprint())
			.map_err(io::Error::other)?;
		let base = root.join("AppDataRoot");
		fs::create_dir(&base)?;
		let host = base.join(APP_ID);
		let directory = WindowsDefaultBackupDirectory::prepare(&host).map_err(io::Error::other)?;
		let directory_id = directory.identity();
		let mut catalog =
			NativeBackupCatalog::new(NonZeroUsize::new(MAX_BYTES).expect("fixture bound"));
		let id = catalog
			.create_guarded_default(
				&backup_source(&source).map_err(io::Error::other)?,
				&guard,
				&directory,
			)
			.map_err(io::Error::other)?;
		let record = catalog.get(&id).expect("actual paired backup").0.clone();
		drop(catalog);
		drop(directory);
		drop(guard);
		fs::write(&source, utf16(LIVE))?;
		let mut session = DesktopSession::default();
		app_result(session.open_path(&json!({"schema_version":PROTOCOL_VERSION,"request_id":"open","command":{"kind":"open"}}).to_string(), &source))?;
		let mut fixture = Self {
			_owned: owned,
			root,
			host,
			source,
			stream,
			record,
			directory_id,
			session,
			inventory: InventoryService::default(),
		};
		fixture.edit(DIRTY)?;
		Ok(fixture)
	}
	pub(super) fn target(&self) -> ActiveTarget {
		let active = self
			.session
			.editor
			.native_active_target()
			.expect("active owned bank");
		ActiveTarget {
			request_id: "default-history".into(),
			document_id: active.document_id,
			revision: active.revision.to_string(),
		}
	}
	pub(super) fn edit(&mut self, text: &str) -> io::Result<()> {
		let target = self.target();
		let reply = self.session.dispatch(&json!({"schema_version":PROTOCOL_VERSION,"request_id":"edit","document_id":target.document_id,"expected_revision":target.revision,"command":{"kind":"replace_raw"}}).to_string(), Some(&utf16(text)));
		let result: Value = serde_json::from_str(&reply.json)?;
		assert_eq!(result["result"]["kind"], "snapshot");
		Ok(())
	}
	pub(super) fn raw(&mut self) -> Vec<u8> {
		let target = self.target();
		self.session.dispatch(&json!({"schema_version":PROTOCOL_VERSION,"request_id":"raw","document_id":target.document_id,"expected_revision":target.revision,"command":{"kind":"raw"}}).to_string(), None).bytes.expect("owned raw bank")
	}
	pub(super) fn choose(&mut self) -> io::Result<(ActiveTarget, SelectedBackup)> {
		let target = self.target();
		let revision = app_result(target.expected())?;
		self.session.backup_selection = Some(BackupSelection {
			request_id: target.request_id.clone(),
			document_id: target.document_id.clone(),
			revision,
			records: vec![SelectedBackup {
				record: self.record.clone(),
				location: Location::WindowsDefaultManaged {
					directory_id: self.directory_id,
				},
			}],
			reviewed_restore: None,
		});
		let selected = app_result(take_backup(&mut self.session, &target, revision, 0))?;
		assert!(
			take_backup(&mut self.session, &target, revision, 0).is_err(),
			"review consumed before picker/cancel/error"
		);
		Ok((target, selected))
	}
	pub(super) fn preflight(
		&self,
		target: &ActiveTarget,
		selected: &SelectedBackup,
	) -> io::Result<()> {
		app_result(super::super::windows_default::validate_export(
			&self.session,
			target,
			selected,
			&self.inventory,
			&self.host,
		))
	}
	pub(super) fn unchanged(&mut self, expected: &starbank_fs::Fingerprint) -> io::Result<()> {
		assert_eq!(
			read_snapshot(&self.source, MAX_BYTES)
				.map_err(io::Error::other)?
				.fingerprint(),
			expected
		);
		assert_eq!(fs::read(&self.stream)?, STREAM);
		assert_eq!(self.raw(), utf16(DIRTY));
		assert!(
			self.session
				.editor
				.native_active_target()
				.expect("active")
				.dirty
		);
		assert_eq!(
			self.session
				.selected
				.as_ref()
				.expect("selected")
				.fingerprint
				.as_ref(),
			Some(expected)
		);
		Ok(())
	}
}
