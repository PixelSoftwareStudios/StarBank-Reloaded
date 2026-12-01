//! Bounded test-child handshake and lifetime. No handle or process outside this spawn is used.
use serde::de::DeserializeOwned;
use std::io::{self, BufRead as _, Read as _, Write as _};
use std::mem::size_of;
use std::os::windows::{
	io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle},
	process::CommandExt as _,
};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::ptr;
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows_sys::Win32::System::JobObjects::{
	AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
	JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
	SetInformationJobObject,
};

use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
const REAP_TIMEOUT: Duration = Duration::from_secs(10);
const JOIN_TIMEOUT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(10);

#[derive(Clone, Copy)]
pub(super) struct Launch {
	pub(super) worker_test: &'static str,
	pub(super) fixture_env: &'static str,
	pub(super) nonce_env: &'static str,
	pub(super) frame_prefix: &'static str,
	pub(super) start_byte: u8,
	pub(super) max_frame_bytes: usize,
	pub(super) max_stdout_bytes: usize,
	pub(super) max_stdout_lines: usize,
}

pub(super) struct Worker<T: DeserializeOwned + Send + 'static> {
	child: Child,
	input: Option<ChildStdin>,
	job: Option<OwnedHandle>,
	reader: Option<JoinHandle<()>>,
	ready: Receiver<io::Result<T>>,
	reaped: bool,
}

impl<T: DeserializeOwned + Send + 'static> Worker<T> {
	pub(super) fn spawn(root: &Path, nonce: &[u8], launch: Launch) -> io::Result<Self> {
		let job = create_job()?;
		let child = Command::new(std::env::current_exe()?)
			.creation_flags(CREATE_NO_WINDOW)
			.args([
				"--ignored",
				"--exact",
				launch.worker_test,
				"--nocapture",
				"--test-threads=1",
			])
			.env(launch.fixture_env, root)
			.env(launch.nonce_env, hex::encode(nonce))
			.stdin(Stdio::piped())
			.stdout(Stdio::piped())
			.stderr(Stdio::inherit())
			.spawn()
			.map_err(|error| operation_error("spawn exact owned test executable", error))?;
		let (send, ready) = mpsc::channel();
		let mut worker = Self {
			child,
			input: None,
			job: Some(job),
			reader: None,
			ready,
			reaped: false,
		};
		// SAFETY: only this newly spawned child's borrowed process handle is assigned to the
		// live owned job. No START byte is sent until assignment succeeds; failure has no writes.
		let assigned = unsafe {
			AssignProcessToJobObject(
				worker.job.as_ref().expect("owned job").as_raw_handle(),
				worker.child.as_raw_handle(),
			)
		};
		if assigned == 0 {
			return Err(operation_error(
				"AssignProcessToJobObject",
				io::Error::last_os_error(),
			));
		}
		worker.input = worker.child.stdin.take();
		let output = worker
			.child
			.stdout
			.take()
			.ok_or_else(|| io::Error::other("missing worker stdout"))?;
		worker.reader = Some(thread::spawn(move || {
			let result = read_frame(output, launch);
			let _ = send.send(result);
		}));
		let input = worker
			.input
			.as_mut()
			.ok_or_else(|| io::Error::other("missing worker stdin"))?;
		input
			.write_all(&[launch.start_byte])
			.map_err(|error| operation_error("write owned-child START gate", error))?;
		input
			.flush()
			.map_err(|error| operation_error("flush owned-child START gate", error))?;
		Ok(worker)
	}

	pub(super) fn ready(&self) -> io::Result<T> {
		self.ready
			.recv_timeout(HANDSHAKE_TIMEOUT)
			.map_err(io::Error::other)?
	}

	pub(super) fn terminate(&mut self) -> io::Result<ExitStatus> {
		// Request explicit child termination, then always close its kill-on-close job
		// before any fallible wait. Neither the panic nor error path detaches the child.
		let killed = self.child.kill();
		drop(self.job.take());
		if let Err(error) = killed {
			// The assigned job is already closed. A failed explicit kill still requires the
			// bounded reap below: termination by last-job-handle closure can be asynchronous.
			eprintln!(
				"Explicit owned-child kill returned {error}; awaiting closed-job termination"
			);
		}
		let deadline = Instant::now() + REAP_TIMEOUT;
		let status = loop {
			if let Some(status) = self.child.try_wait()? {
				self.reaped = true;
				break status;
			}
			if Instant::now() >= deadline {
				return Err(io::Error::new(
					io::ErrorKind::TimedOut,
					"owned child did not terminate",
				));
			}
			thread::sleep(POLL);
		};
		drop(self.input.take());
		if let Some(reader) = self.reader.take() {
			let deadline = Instant::now() + JOIN_TIMEOUT;
			while !reader.is_finished() {
				if Instant::now() >= deadline {
					// The job is already closed. Abort this test binary instead of detaching a
					// blocked pipe reader after the owned child's writers should have closed.
					eprintln!("Owned child pipe-reader lifetime invariant failed");
					std::process::abort();
				}
				thread::sleep(POLL);
			}
			reader
				.join()
				.map_err(|_| io::Error::other("owned pipe reader panicked"))?;
		}
		Ok(status)
	}
}

impl<T: DeserializeOwned + Send + 'static> Drop for Worker<T> {
	fn drop(&mut self) {
		if (!self.reaped || self.reader.is_some()) && self.terminate().is_err() {
			// Job closure precedes abort: no owned subprocess or reader is detached.
			eprintln!("Owned child teardown failed after closing its kill-on-close job");
			std::process::abort();
		}
	}
}

fn create_job() -> io::Result<OwnedHandle> {
	// SAFETY: unnamed job, default token DACL, non-inherited handle, no privileges enabled.
	let raw = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
	if raw.is_null() {
		return Err(operation_error(
			"CreateJobObjectW",
			io::Error::last_os_error(),
		));
	}
	// SAFETY: successful creation transferred one owned job handle.
	let job = unsafe { OwnedHandle::from_raw_handle(raw) };
	let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
	limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
	// SAFETY: exact SDK structure/class, live job. No breakaway or UI limits are enabled.
	let result = unsafe {
		SetInformationJobObject(
			job.as_raw_handle(),
			JobObjectExtendedLimitInformation,
			(&raw const limits).cast(),
			size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
		)
	};
	if result == 0 {
		return Err(operation_error(
			"SetInformationJobObject kill-on-close",
			io::Error::last_os_error(),
		));
	}
	Ok(job)
}

fn read_frame<T: DeserializeOwned>(
	output: std::process::ChildStdout,
	launch: Launch,
) -> io::Result<T> {
	let mut reader = io::BufReader::new(output.take(launch.max_stdout_bytes as u64));
	for _ in 0..launch.max_stdout_lines {
		let mut line = String::new();
		if reader.read_line(&mut line)? == 0 {
			break;
		}
		if let Some(offset) = line.find(launch.frame_prefix) {
			let payload = line[offset + launch.frame_prefix.len()..].trim_end();
			if payload.len() > launch.max_frame_bytes {
				return Err(io::Error::other("worker frame exceeds limit"));
			}
			return serde_json::from_str(payload).map_err(io::Error::other);
		}
	}
	Err(io::Error::other(
		"worker exited or exceeded its bounded output without a ready frame",
	))
}

fn operation_error(operation: &'static str, error: io::Error) -> io::Error {
	io::Error::new(
		error.kind(),
		format!("owned test child {operation}: {error}"),
	)
}
