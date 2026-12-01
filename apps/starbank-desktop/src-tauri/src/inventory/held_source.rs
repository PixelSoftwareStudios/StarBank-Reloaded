use std::path::Path;

use starbank_fs::WindowsSourceReadGuard;

use super::{InventoryError, InventoryService};

impl InventoryService {
	/// Checks the published inventory authority for an already guarded active bank.
	///
	/// The caller opens the guard for this exact path using the active bank's trusted
	/// fingerprint. An unmatched path retains that explicit open authority.
	pub(crate) fn validate_held_bank_source(
		&self,
		path: &Path,
		guard: &WindowsSourceReadGuard,
	) -> Result<(), InventoryError> {
		let authorities = {
			let state = self.state.lock().map_err(|_| InventoryError::Unavailable)?;
			if state.active.is_some() {
				return Err(InventoryError::Busy);
			}
			state
				.banks
				.values()
				.filter(|authority| authority.path() == path)
				.cloned()
				.collect::<Vec<_>>()
		};
		for authority in authorities {
			authority.validate_held_root(guard)?;
		}
		Ok(())
	}
}

#[cfg(test)]
mod tests;
