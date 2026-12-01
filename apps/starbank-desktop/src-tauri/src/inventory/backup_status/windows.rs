use std::collections::BTreeMap;

use starbank_fs::{BackupPresence, backup_source, scan_guarded_adjacent_backup_presence};

use super::{super::BankAuthority, InventoryBackupStatus};

pub(super) fn observe(targets: BTreeMap<String, BankAuthority>) -> Vec<InventoryBackupStatus> {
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
	let states = scan_guarded_adjacent_backup_presence(&sources);
	for ((position, _, _), state) in admitted.iter().zip(states) {
		// The DTO reports overall history. Adjacent absence cannot rule out managed
		// history, which this Windows route deliberately does not access.
		if state == BackupPresence::Recorded {
			report[*position].state = state;
		}
	}
	report
}

#[cfg(test)]
mod tests;
