use std::collections::BTreeMap;

use crate::backup_status::windows_default::DefaultBackupStatus;
use starbank_fs::{
	BackupPresence, WindowsDefaultBackupDirectory, backup_source, scan_guarded_backup_presence,
};

use super::{super::BankAuthority, InventoryBackupStatus};

pub(super) fn observe(
	targets: BTreeMap<String, BankAuthority>,
	default: DefaultBackupStatus<'_>,
) -> Vec<InventoryBackupStatus> {
	let mut report = Vec::with_capacity(targets.len());
	let mut admitted = Vec::new();
	for (bank_id, authority) in targets {
		let position = report.len();
		if let Ok(guard) = authority.hold_current()
			&& let Ok(source) = backup_source(authority.path())
		{
			admitted.push((position, source, guard));
		}
		report.push(InventoryBackupStatus {
			bank_id,
			state: BackupPresence::Unknown,
		});
	}
	let sources = admitted
		.iter()
		.map(|(_, source, guard)| (source, guard))
		.collect::<Vec<_>>();
	let directory = match default {
		DefaultBackupStatus::Resolved(path) => WindowsDefaultBackupDirectory::open_existing(path)
			.ok()
			.flatten(),
		DefaultBackupStatus::Disabled | DefaultBackupStatus::Unavailable => None,
	};
	let states = scan_guarded_backup_presence(&sources, directory.as_ref());
	for ((position, _, _), state) in admitted.iter().zip(states) {
		// The DTO reports overall history. Even an empty adjacent/default scan
		// cannot rule out unsupported custom managed history.
		if state == BackupPresence::Recorded {
			report[*position].state = state;
		}
	}
	report
}

#[cfg(test)]
mod tests;
