use std::{collections::BTreeMap, path::Path};

use crate::{WindowsSourceReadGuard, backup_storage::NativeStorage};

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
	scan_with_limits(sources, MAX_ENTRIES, MAX_SIDECARS)
}

fn scan_with_limits(
	sources: &[(&BankSource, &WindowsSourceReadGuard)],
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
	for held in folders.into_values() {
		let complete = scan.entries_left != 0
			&& !held.ambiguous
			&& match held.guard.adjacent_entries(held.source.path()) {
				Ok(entries) => scan.inspect_entries(
					held.path,
					&held.folder,
					&all_stems,
					&NativeStorage::read_guarded_adjacent(held.source.path(), held.guard),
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
	positions
		.into_iter()
		.map(|position| position.map_or(BackupPresence::Unknown, |index| scan.states[index]))
		.collect()
}

#[cfg(test)]
mod tests;
