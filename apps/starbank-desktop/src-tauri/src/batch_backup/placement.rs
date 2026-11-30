use serde::{Deserialize, Serialize};

// Keep Windows disabled until held-source snapshot and sidecar creation are qualified.
const WINDOWS_ADJACENT_BATCH_QUALIFIED: bool = true;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BatchBackupPlacement {
	Managed,
	Adjacent,
}

impl BatchBackupPlacement {
	pub(super) fn describe(self) -> &'static str {
		match self {
			Self::Managed => "The verified copies will be stored in StarBank's Backups folder.",
			Self::Adjacent => "Each verified copy will be stored beside its source bank.",
		}
	}
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BatchBackupCapability {
	Unavailable,
	AdjacentOnly,
	ManagedAndAdjacent,
}

impl BatchBackupCapability {
	pub(super) const fn current() -> Self {
		if cfg!(any(target_os = "macos", target_os = "linux")) {
			Self::ManagedAndAdjacent
		} else if cfg!(windows) && WINDOWS_ADJACENT_BATCH_QUALIFIED {
			Self::AdjacentOnly
		} else {
			Self::Unavailable
		}
	}

	pub(super) const fn allows(self, placement: BatchBackupPlacement) -> bool {
		match self {
			Self::Unavailable => false,
			Self::AdjacentOnly => matches!(placement, BatchBackupPlacement::Adjacent),
			Self::ManagedAndAdjacent => true,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::{BatchBackupCapability, BatchBackupPlacement};

	#[test]
	fn capability_reports_and_enforces_each_placement() {
		use BatchBackupCapability::{AdjacentOnly, ManagedAndAdjacent, Unavailable};
		use BatchBackupPlacement::{Adjacent, Managed};

		for (capability, tag, adjacent, managed) in [
			(Unavailable, "unavailable", false, false),
			(AdjacentOnly, "adjacent_only", true, false),
			(ManagedAndAdjacent, "managed_and_adjacent", true, true),
		] {
			assert_eq!(
				serde_json::to_value(capability).expect("capability reply"),
				tag
			);
			assert_eq!(capability.allows(Adjacent), adjacent, "{tag}");
			assert_eq!(capability.allows(Managed), managed, "{tag}");
		}
	}

	#[test]
	fn shipping_capability_preserves_each_platform_placement_scope() {
		let expected = if cfg!(any(target_os = "macos", target_os = "linux")) {
			"managed_and_adjacent"
		} else if cfg!(windows) {
			"adjacent_only"
		} else {
			"unavailable"
		};
		assert_eq!(
			serde_json::to_value(super::super::batch_backup_capability())
				.expect("capability reply"),
			expected
		);
	}
}
