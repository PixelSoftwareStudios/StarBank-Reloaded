use std::{collections::BTreeMap, path::Path};

use crate::{
	WindowsDefaultBackupDirectory, WindowsSourceReadGuard,
	backup_metadata::{MAX_METADATA_BYTES, Metadata, source_scope},
	backup_storage::NativeStorage,
};

use super::{
	BackupPresence, BankSource, Folder, MAX_ENTRIES, MAX_SIDECARS, MAX_SOURCES, Scan, Stems,
};

struct HeldFolder<'a> {
	path: &'a Path,
	source: &'a BankSource,
	guard: &'a WindowsSourceReadGuard,
	folder: Folder<'a>,
	ambiguous: bool,
}

/// Observes adjacent metadata using already admitted, retained Windows sources.
///
/// Callers must admit each guard against their source/root authority and retain it
/// throughout this call. No managed location or ambient path read is used. Each held
/// parent is enumerated once, with the same aggregate source, entry and sidecar bounds
/// as [`super::scan_backup_presence`]. Results retain input order, including duplicates.
/// Unsafe bindings and conflicting aliases produce `Unknown`. Incomplete observations
/// cannot establish absence, but retain any already recorded presence. `NeverBackedUp`
/// means only that no adjacent record was found in the complete scan.
#[must_use]
pub fn scan_guarded_adjacent_backup_presence(
	sources: &[(&BankSource, &WindowsSourceReadGuard)],
) -> Vec<BackupPresence> {
	scan_guarded_backup_presence(sources, None)
}

/// Observes adjacent and optional default-managed metadata under retained Windows grants.
///
/// All source/root authorities must be admitted by the caller. Each adjacent parent and
/// the optional default directory is enumerated once, sharing the existing aggregate
/// entry and sidecar budgets. Each sidecar is bounded by the metadata byte limit; no
/// snapshot payload is opened. Results retain input order. A failed default grant's
/// tentative positives are discarded while prior adjacent positives remain valid.
#[must_use]
pub fn scan_guarded_backup_presence(
	sources: &[(&BankSource, &WindowsSourceReadGuard)],
	default: Option<&WindowsDefaultBackupDirectory>,
) -> Vec<BackupPresence> {
	scan_all_with_limits(sources, default, MAX_ENTRIES, MAX_SIDECARS)
}

#[cfg(test)]
fn scan_with_limits(
	sources: &[(&BankSource, &WindowsSourceReadGuard)],
	entries_left: usize,
	sidecars_left: usize,
) -> Vec<BackupPresence> {
	scan_all_with_limits(sources, None, entries_left, sidecars_left)
}

fn scan_all_with_limits(
	sources: &[(&BankSource, &WindowsSourceReadGuard)],
	default: Option<&WindowsDefaultBackupDirectory>,
	entries_left: usize,
	sidecars_left: usize,
) -> Vec<BackupPresence> {
	if sources.len() > MAX_SOURCES {
		return vec![BackupPresence::Unknown; sources.len()];
	}
	let mut scan = Scan {
		sources: Vec::new(),
		by_path: Default::default(),
		by_digest: Default::default(),
		states: Vec::new(),
		entries_left,
		sidecars_left,
	};
	let mut held_paths = BTreeMap::new();
	let mut folders = BTreeMap::<_, HeldFolder<'_>>::new();
	let mut positions = Vec::with_capacity(sources.len());
	for &(source, guard) in sources {
		let Some(parent) = source.path().parent() else {
			positions.push(None);
			continue;
		};
		let Ok(identity) = guard
			.require_source_path(source.path())
			.and_then(|()| guard.ancestor_identity(parent))
		else {
			positions.push(None);
			continue;
		};
		let key = (identity.volume_serial(), identity.file_id());
		let binding = (key, guard.identity());
		if let Some(previous) = held_paths.insert(source.path(), binding)
			&& previous != binding
		{
			// The same displayed source cannot mean two retained objects in one report.
			return vec![BackupPresence::Unknown; sources.len()];
		}
		let next = scan.sources.len();
		let position = *scan.by_path.entry(source.path()).or_insert(next);
		positions.push(Some(position));
		if position != next {
			continue;
		}
		scan.by_digest.insert(source_scope(source), position);
		scan.sources.push(source);
		scan.states.push(BackupPresence::NeverBackedUp);
		let held = folders.entry(key).or_insert_with(|| HeldFolder {
			path: parent,
			source,
			guard,
			folder: Folder::default(),
			ambiguous: false,
		});
		held.ambiguous |= held.path != parent;
		held.folder.adjacent.push(position);
	}
	let all_stems = Stems::from_positions(&scan.sources, 0..scan.sources.len());
	for (key, held) in folders {
		if default.is_some_and(|directory| {
			let identity = directory.identity();
			key == (identity.volume_serial(), identity.file_id())
		}) {
			// One default-directory enumeration covers both adjacent and managed
			// records if a supplied source itself happens to live there.
			continue;
		}
		let complete = scan.entries_left != 0
			&& !held.ambiguous
			&& match held.guard.adjacent_entries(held.source.path()) {
				Ok(entries) => scan.inspect_entries(
					held.path,
					&held.folder,
					&all_stems,
					|entry| {
						Metadata::read_at(
							entry,
							&NativeStorage::read_guarded_adjacent(held.source.path(), held.guard),
						)
					},
					entries,
				),
				Err(_) => false,
			};
		if !complete {
			for position in held.folder.adjacent {
				scan.states[position].mark_unknown();
			}
		}
	}
	if let Some(directory) = default {
		inspect_default(&mut scan, &all_stems, directory);
	}
	positions
		.into_iter()
		.map(|position| position.map_or(BackupPresence::Unknown, |index| scan.states[index]))
		.collect()
}

#[cfg(test)]
mod tests;

fn inspect_default(
	scan: &mut Scan<'_>,
	stems: &Stems<'_>,
	directory: &WindowsDefaultBackupDirectory,
) {
	let before = scan.states.clone();
	let folder = Folder {
		managed: Some(super::BackupPresenceDirectory::Default(directory.path())),
		adjacent: Vec::new(),
	};
	let complete = scan.entries_left != 0
		&& directory.validate().is_ok()
		&& match directory.entries() {
			Ok(entries) => scan.inspect_entries(
				directory.path(),
				&folder,
				stems,
				|entry| {
					let leaf = entry
						.file_name()
						.ok_or(crate::NativeBackupError::MetadataMismatch)?;
					let snapshot = directory.read_snapshot(leaf, MAX_METADATA_BYTES)?;
					Metadata::from_bytes(snapshot.bytes())
				},
				entries.map(|entry| entry.map(|leaf| directory.path().join(leaf))),
			),
			Err(_) => false,
		};
	// This validation is independent of enumeration/read success. Failed bindings must
	// not leak tentative positives from a directory no longer authorized by its name.
	let valid = directory.validate().is_ok();
	if !complete || !valid {
		scan.states = before;
		scan.states
			.iter_mut()
			.for_each(BackupPresence::mark_unknown);
	}
}

#[cfg(test)]
mod default_tests;
