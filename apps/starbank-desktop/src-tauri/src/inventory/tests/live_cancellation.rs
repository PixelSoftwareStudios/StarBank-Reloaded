//! External-thread cancellation at a real map archive progress handoff.

use std::{
	fs, io,
	num::NonZeroUsize,
	path::PathBuf,
	sync::mpsc,
	thread,
	time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::Value;

use super::{ALPHA, RIVAL, manual_snapshot, serialize_snapshot, write};
use crate::inventory::{InventoryError, InventoryService, InventorySnapshot, ScanMode};

const ARCHIVE_COUNT: usize = 4;
const WORKER_LIMIT: usize = 2;
const HANDOFF_TIMEOUT: Duration = Duration::from_secs(15);
const ARCHIVE_STAGE: &str = "inspecting_archives";
const INITIAL_ARCHIVE_SECONDS: u64 = 60;
const CHANGED_ARCHIVE_SECONDS: u64 = 120;
const INITIAL_PROGRESS_STAGES: usize = 3;

fn archive_time(base: u64, index: usize) -> SystemTime {
	UNIX_EPOCH + Duration::from_secs(base + u64::try_from(index).expect("fixture index fits u64"))
}

fn set_archive_time(path: &std::path::Path, time: SystemTime) -> io::Result<()> {
	fs::OpenOptions::new()
		.write(true)
		.open(path)?
		.set_modified(time)
}

struct ObservedScan {
	result: Result<InventorySnapshot, InventoryError>,
	progress: Vec<Value>,
}

fn scan_with_handoff(
	service: &InventoryService,
	roots: &[PathBuf],
	at_first_archive: impl FnOnce(&Value),
) -> io::Result<ObservedScan> {
	thread::scope(|scope| {
		let (ready, first_archive) = mpsc::sync_channel(1);
		let (release, resume) = mpsc::sync_channel(1);
		let (finished, result) = mpsc::sync_channel(1);
		let worker = scope.spawn(move || {
			let mut progress = Vec::new();
			let mut handed_off = false;
			let result = service.scan_with_workers(
				ScanMode::Refresh,
				roots,
				NonZeroUsize::new(WORKER_LIMIT),
				|event| {
					let event = serde_json::to_value(event).expect("fixture progress serializes");
					if event["stage"] == ARCHIVE_STAGE && !handed_off {
						handed_off = true;
						ready
							.send(event.clone())
							.expect("controller receives handoff");
						resume
							.recv_timeout(HANDOFF_TIMEOUT)
							.expect("controller releases the real archive callback");
					}
					progress.push(event);
				},
			);
			let _ = finished.send(ObservedScan { result, progress });
		});
		let event = first_archive
			.recv_timeout(HANDOFF_TIMEOUT)
			.map_err(io::Error::other)?;
		assert_eq!(
			event["completed"], 1,
			"handoff follows the first real archive"
		);
		assert_eq!(event["total"], ARCHIVE_COUNT);
		at_first_archive(&event);
		release.send(()).map_err(io::Error::other)?;
		let observed = result
			.recv_timeout(HANDOFF_TIMEOUT)
			.map_err(io::Error::other)?;
		worker
			.join()
			.map_err(|_| io::Error::other("background inventory fixture panicked"))?;
		Ok(observed)
	})
}

#[test]
fn background_scan_cancel_preserves_published_state_and_next_generation_ignores_late_cancel()
-> io::Result<()> {
	let fixture = tempfile::tempdir()?;
	let root = fixture.path().canonicalize()?;
	let banks = root.join("Banks");
	let bank = write(&banks, "Shared.SC2Bank", b"<Bank/>")?;
	let maps = root.join("Maps");
	let mut archives = Vec::new();
	for index in 0..ARCHIVE_COUNT {
		let archive = write(&maps, &format!("map-{index}.s2ma"), ALPHA)?;
		set_archive_time(&archive, archive_time(INITIAL_ARCHIVE_SECONDS, index))?;
		archives.push(archive);
	}
	let roots = [maps];
	let cache = root.join("map-metadata.json");
	let service = InventoryService::with_cache_path(Some(cache.clone()));
	let initial = manual_snapshot(&service, &banks, &roots)?;
	assert_eq!(initial["generation"], "1");
	assert_eq!(
		initial["maps"].as_array().expect("map projection").len(),
		ARCHIVE_COUNT
	);
	let bank_id = initial["banks"][0]["id"]
		.as_str()
		.expect("published bank id");
	let old_cache = fs::read(&cache)?;
	let old_members = service
		.state
		.lock()
		.expect("inventory state")
		.map_members
		.clone();
	for (index, archive) in archives.iter().enumerate() {
		fs::write(archive, RIVAL)?;
		set_archive_time(archive, archive_time(CHANGED_ARCHIVE_SECONDS, index))?;
	}

	let cancelled = scan_with_handoff(&service, &roots, |event| {
		assert_eq!(event["generation"], "2");
		assert!(matches!(
			service.start_scan(ScanMode::Refresh),
			Err(InventoryError::Busy)
		));
		assert!(matches!(
			service.authorize_bank(bank_id),
			Err(InventoryError::Busy)
		));
		service.cancel(1).expect("stale cancellation is harmless");
		assert!(
			!service
				.state
				.lock()
				.expect("inventory state")
				.active
				.as_ref()
				.expect("live scan")
				.is_cancelled(),
			"previous generation cannot cancel the current background scan"
		);
		service
			.cancel(2)
			.expect("cancel the current background scan");
	})?;
	assert!(matches!(cancelled.result, Err(InventoryError::Cancelled)));
	assert_eq!(
		cancelled.progress.len(),
		INITIAL_PROGRESS_STAGES + 1,
		"no progress follows the cancelled handoff"
	);
	assert_eq!(
		cancelled.progress.last().expect("archive event")["completed"],
		1
	);
	assert!(
		cancelled
			.progress
			.iter()
			.all(|event| event["generation"] == "2")
	);
	assert_eq!(
		fs::read(&cache)?,
		old_cache,
		"cancel preserves the published cache"
	);
	{
		let state = service.state.lock().expect("inventory state");
		assert!(
			state.active.is_none(),
			"cancelled worker released its scan lease"
		);
		assert_eq!(
			state.map_members, old_members,
			"published map authority survives"
		);
	}
	assert_eq!(
		service.picker_directory().expect("published root"),
		Some(banks)
	);
	assert_eq!(
		service
			.authorize_bank(bank_id)
			.expect("retained bank authority")
			.path(),
		bank
	);
	assert_eq!(fs::read(&bank)?, b"<Bank/>");

	let next = scan_with_handoff(&service, &roots, |event| {
		assert_eq!(event["generation"], "3");
		service
			.cancel(2)
			.expect("late cancellation from the old scan");
		assert!(
			!service
				.state
				.lock()
				.expect("inventory state")
				.active
				.as_ref()
				.expect("new live scan")
				.is_cancelled(),
			"late cancellation cannot affect the next generation"
		);
	})?;
	let snapshot = serialize_snapshot(next.result.expect("new generation completes"))?;
	assert_eq!(snapshot["generation"], "3");
	assert_eq!(snapshot["status"], "ready");
	assert_eq!(snapshot["incomplete"], false);
	assert_eq!(
		snapshot["banks"], initial["banks"],
		"same live bank authority"
	);
	let fresh_maps = snapshot["maps"].as_array().expect("fresh map projection");
	assert_eq!(fresh_maps.len(), ARCHIVE_COUNT);
	assert!(
		fresh_maps
			.iter()
			.all(|map| map["name"] == "A Different Map")
	);
	assert!(next.progress.iter().all(|event| event["generation"] == "3"));
	assert_eq!(
		next.progress.last().expect("completion progress")["completed"],
		ARCHIVE_COUNT
	);
	assert_ne!(
		fs::read(&cache)?,
		old_cache,
		"new metadata actually publishes"
	);
	assert!(
		service
			.state
			.lock()
			.expect("inventory state")
			.active
			.is_none()
	);
	assert_eq!(
		service
			.authorize_bank(bank_id)
			.expect("bank remains authorized")
			.path(),
		bank
	);
	for (index, archive) in archives.into_iter().enumerate() {
		assert_eq!(
			fs::read(&archive)?,
			RIVAL,
			"indexing never writes map inputs"
		);
		assert_eq!(
			fs::metadata(archive)?.modified()?,
			archive_time(CHANGED_ARCHIVE_SECONDS, index)
		);
	}
	assert_eq!(fs::read(bank)?, b"<Bank/>");
	Ok(())
}
