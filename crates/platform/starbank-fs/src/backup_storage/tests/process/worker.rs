use std::{
	error::Error,
	fs,
	io::{self, BufRead, BufReader, Read, Write},
	os::unix::process::ExitStatusExt,
	path::{Path, PathBuf},
	process::{Child, Command, ExitStatus, Stdio},
	sync::mpsc,
	thread::JoinHandle,
	time::{Duration, Instant},
};

use starbank_backup::{
	BackupCatalog, BackupRecord, BackupStorage, CommitState, Overwrite, OverwriteBackup,
	ReadFailure, RecordFailure, Snapshot, StorageIntent,
};

use crate::{BackupDirectory, CommitIssue, CommitReceipt, Fingerprint, StorageError};

use super::{BANK_NAME, EDITED, LIMIT, MANAGED_NAME, NativeStorage, ORIGINAL, limit, request};

pub(super) const ROOT_PREFIX: &str = "starbank-backup-crash-";
const CHILD_TEST: &str = "backup_storage::tests::process::worker::pause_at_backup_checkpoint";
const CHILD_ROOT: &str = "STARBANK_BACKUP_CRASH_ROOT";
const CHILD_CHECKPOINT: &str = "STARBANK_BACKUP_CRASH_CHECKPOINT";
const CHILD_NONCE: &str = "STARBANK_BACKUP_CRASH_NONCE";
const MARKER: &str = ".starbank-backup-crash-fixture";
const READY: &str = "STARBANK_BACKUP_CRASH_READY";
const TIMEOUT: Duration = Duration::from_secs(15);
const REAP_INTERVAL: Duration = Duration::from_millis(10);
const MAX_OUTPUT_BYTES: usize = 4096;
const NONCE_BYTES: usize = 16;
const NONCE_HEX_BYTES: usize = NONCE_BYTES * 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Checkpoint {
	PayloadVerified,
	SidecarVerified,
}

impl Checkpoint {
	fn name(self) -> &'static str {
		match self {
			Self::PayloadVerified => "payload-verified",
			Self::SidecarVerified => "sidecar-verified",
		}
	}
}

pub(super) struct PausedWorker {
	child: Child,
	reader: Option<JoinHandle<()>>,
}

impl PausedWorker {
	pub(super) fn start(root: &Path, checkpoint: Checkpoint) -> Result<Self, Box<dyn Error>> {
		let mut random = [0; NONCE_BYTES];
		getrandom::fill(&mut random)?;
		let nonce = hex::encode(random);
		fs::write(root.join(MARKER), &nonce)?;
		let mut worker = Self {
			child: Command::new(std::env::current_exe()?)
				.args([CHILD_TEST, "--exact", "--ignored", "--nocapture"])
				.env(CHILD_ROOT, root)
				.env(CHILD_CHECKPOINT, checkpoint.name())
				.env(CHILD_NONCE, &nonce)
				.stdin(Stdio::piped())
				.stdout(Stdio::piped())
				.spawn()?,
			reader: None,
		};
		let input = worker
			.child
			.stdin
			.as_mut()
			.ok_or_else(|| io::Error::other("missing worker stdin"))?;
		writeln!(input, "{nonce}")?;
		input.flush()?;
		let output = worker
			.child
			.stdout
			.take()
			.ok_or_else(|| io::Error::other("missing worker stdout"))?;
		let expected = format!("{READY}:{nonce}:{}", checkpoint.name());
		let (send, receive) = mpsc::sync_channel(1);
		worker.reader = Some(std::thread::spawn(move || {
			let observed = BufReader::new(output).take(MAX_OUTPUT_BYTES as u64);
			for line in observed.lines() {
				match line {
					Ok(line) if line == expected => {
						let _ = send.send(Ok(()));
						return;
					}
					Err(error) => {
						let _ = send.send(Err(error));
						return;
					}
					Ok(_) => {}
				}
			}
			let _ = send.send(Err(io::Error::other(
				"worker ended before exact checkpoint",
			)));
		}));
		receive.recv_timeout(TIMEOUT)??;
		Ok(worker)
	}

	pub(super) fn kill(&mut self) -> io::Result<()> {
		let _pause = self.child.stdin.take();
		self.child.kill()?;
		let status = self.reap()?;
		assert_eq!(status.signal(), Some(libc::SIGKILL), "actual process kill");
		Ok(())
	}

	fn reap(&mut self) -> io::Result<ExitStatus> {
		let deadline = Instant::now() + TIMEOUT;
		loop {
			if let Some(status) = self.child.try_wait()? {
				if let Some(reader) = self.reader.take() {
					reader
						.join()
						.map_err(|_| io::Error::other("checkpoint reader panicked"))?;
				}
				return Ok(status);
			}
			if Instant::now() >= deadline {
				return Err(io::Error::new(
					io::ErrorKind::TimedOut,
					"backup worker did not exit after SIGKILL",
				));
			}
			std::thread::sleep(REAP_INTERVAL);
		}
	}
}

impl Drop for PausedWorker {
	fn drop(&mut self) {
		let _pause = self.child.stdin.take();
		if !matches!(self.child.try_wait(), Ok(Some(_))) {
			let _ = self.child.kill();
		}
		if let Err(error) = self.reap() {
			if std::thread::panicking() {
				eprintln!("backup worker {} cleanup failed: {error}", self.child.id());
			} else {
				panic!("backup worker {} cleanup failed: {error}", self.child.id());
			}
		}
	}
}

struct CheckpointStorage<'a> {
	native: NativeStorage<'a>,
	checkpoint: Checkpoint,
	nonce: String,
}

impl CheckpointStorage<'_> {
	fn pause(&self) -> Result<(), RecordFailure<StorageError, CommitIssue>> {
		let mut output = io::stdout().lock();
		writeln!(
			output,
			"\n{READY}:{}:{}",
			self.nonce,
			self.checkpoint.name()
		)
		.and_then(|()| output.flush())
		.and_then(|()| io::stdin().read_exact(&mut [0]))
		.map_err(|error| {
			RecordFailure::Rejected(StorageError::io("hold backup checkpoint", error))
		})?;
		Err(RecordFailure::Rejected(StorageError::io(
			"hold backup checkpoint",
			io::Error::other("worker must be killed, never resumed"),
		)))
	}
}

impl BackupStorage for CheckpointStorage<'_> {
	type Fingerprint = Fingerprint;
	type Receipt = CommitReceipt;
	type Error = StorageError;
	type Issue = CommitIssue;

	fn read(
		&mut self,
		path: &Path,
		max_bytes: usize,
	) -> Result<Snapshot<Fingerprint>, ReadFailure<StorageError>> {
		self.native.read(path, max_bytes)
	}

	fn commit(
		&mut self,
		path: &Path,
		bytes: &[u8],
		intent: StorageIntent<'_, Fingerprint>,
		max_bytes: usize,
	) -> CommitState<CommitReceipt, StorageError, CommitIssue> {
		self.native.commit(path, bytes, intent, max_bytes)
	}

	fn record_backup(
		&mut self,
		record: &BackupRecord,
	) -> Result<(), RecordFailure<StorageError, CommitIssue>> {
		if self.checkpoint == Checkpoint::PayloadVerified {
			return self.pause();
		}
		self.native.record_backup(record)?;
		self.pause()
	}
}

#[test]
#[ignore = "internal worker: requires a parent-owned fixture, nonce and stdin gate"]
fn pause_at_backup_checkpoint() -> Result<(), Box<dyn Error>> {
	let root = PathBuf::from(std::env::var_os(CHILD_ROOT).ok_or("missing worker root")?);
	assert!(root.is_absolute() && root.canonicalize()? == root);
	assert!(
		root.file_name()
			.and_then(|name| name.to_str())
			.is_some_and(|name| name.starts_with(ROOT_PREFIX))
	);
	let nonce = std::env::var(CHILD_NONCE)?;
	assert!(nonce.len() == NONCE_HEX_BYTES && nonce.bytes().all(|byte| byte.is_ascii_hexdigit()));
	assert_eq!(fs::read_to_string(root.join(MARKER))?, nonce);
	let mut gate = vec![0; NONCE_HEX_BYTES + 1];
	io::stdin().read_exact(&mut gate)?;
	assert_eq!(gate, format!("{nonce}\n").as_bytes());
	let checkpoint = match std::env::var(CHILD_CHECKPOINT)?.as_str() {
		"payload-verified" => Checkpoint::PayloadVerified,
		"sidecar-verified" => Checkpoint::SidecarVerified,
		_ => return Err("unknown backup checkpoint".into()),
	};
	let target = root.join(BANK_NAME);
	let before = crate::read_snapshot(&target, LIMIT)?;
	assert_eq!(before.bytes(), ORIGINAL);
	let source = crate::backup_source(&target)?;
	let managed = root.join(MANAGED_NAME);
	let grant = BackupDirectory::capture(&managed)?;
	let mut storage = CheckpointStorage {
		native: NativeStorage::new(Some(&grant)),
		checkpoint,
		nonce,
	};
	let mut catalog = BackupCatalog::new(limit());
	let outcome = catalog.overwrite(
		&mut storage,
		&source,
		Overwrite {
			expected: before.fingerprint(),
			bytes: EDITED,
			backup: OverwriteBackup::FirstInSession(request(&managed)),
		},
	);
	Err(format!("worker unexpectedly left {checkpoint:?}: {outcome:?}").into())
}
