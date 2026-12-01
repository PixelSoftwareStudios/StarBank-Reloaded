//! Actual observed EA query failure source; NTSTATUS is never a Win32 last-error code.

use std::{error::Error, fmt, io};
use windows_sys::Win32::Foundation::NTSTATUS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::windows::transaction_qualification::metadata) enum QueryError {
	/// Direct failure: the existing reader did not inspect completion fields on this branch.
	Returned {
		query_index: usize,
		returned_ntstatus: NTSTATUS,
	},
	/// Direct call succeeded, then the reader observed a failing completion Status.
	Completion {
		query_index: usize,
		returned_ntstatus: NTSTATUS,
		completion_ntstatus: NTSTATUS,
	},
}

impl QueryError {
	/// Matches only this direct typed I/O source and a failure returned by the native call.
	pub(in crate::windows::transaction_qualification::metadata) fn returned_query(
		error: &io::Error,
		wanted: NTSTATUS,
	) -> Option<usize> {
		match error.get_ref()?.downcast_ref::<Self>()? {
			Self::Returned {
				query_index,
				returned_ntstatus,
			} if *returned_ntstatus == wanted => Some(*query_index),
			Self::Returned { .. } | Self::Completion { .. } => None,
		}
	}
}

impl fmt::Display for QueryError {
	fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
		// Retain the existing display strings; structured source carries query/stage detail.
		match self {
			Self::Returned {
				returned_ntstatus, ..
			} => {
				write!(
					output,
					"enumerate fixture EAs: NTSTATUS {returned_ntstatus:#010x}"
				)
			}
			Self::Completion {
				completion_ntstatus,
				..
			} => write!(
				output,
				"enumerate fixture EAs: completion NTSTATUS {completion_ntstatus:#010x}"
			),
		}
	}
}

impl Error for QueryError {}

#[cfg(test)]
mod tests {
	use super::*;
	use windows_sys::Win32::Foundation::{
		ERROR_EAS_NOT_SUPPORTED, STATUS_EAS_NOT_SUPPORTED, STATUS_SHARING_VIOLATION, STATUS_SUCCESS,
	};

	const QUERY_INDEX: usize = 2;

	fn returned() -> QueryError {
		QueryError::Returned {
			query_index: QUERY_INDEX,
			returned_ntstatus: STATUS_EAS_NOT_SUPPORTED,
		}
	}

	#[test]
	fn typed_direct_failure_retains_query_and_existing_io_display() {
		let error = io::Error::other(returned());
		assert_eq!(error.kind(), io::ErrorKind::Other);
		assert_eq!(error.raw_os_error(), None);
		assert_eq!(
			error.to_string(),
			"enumerate fixture EAs: NTSTATUS 0xc000004f"
		);
		assert_eq!(
			QueryError::returned_query(&error, STATUS_EAS_NOT_SUPPORTED),
			Some(QUERY_INDEX)
		);
	}

	#[test]
	fn matching_native_value_in_completion_is_not_a_direct_failure() {
		let error = io::Error::other(QueryError::Completion {
			query_index: QUERY_INDEX,
			returned_ntstatus: STATUS_SUCCESS,
			completion_ntstatus: STATUS_EAS_NOT_SUPPORTED,
		});
		assert_eq!(
			error.to_string(),
			"enumerate fixture EAs: completion NTSTATUS 0xc000004f"
		);
		assert_eq!(
			QueryError::returned_query(&error, STATUS_EAS_NOT_SUPPORTED),
			None
		);
	}

	#[test]
	fn rejects_unrelated_native_win32_text_and_nested_errors() {
		for error in [
			io::Error::other(QueryError::Returned {
				query_index: QUERY_INDEX,
				returned_ntstatus: STATUS_SHARING_VIOLATION,
			}),
			io::Error::from_raw_os_error(STATUS_EAS_NOT_SUPPORTED),
			io::Error::from_raw_os_error(ERROR_EAS_NOT_SUPPORTED.cast_signed()),
			io::Error::other("enumerate fixture EAs: NTSTATUS 0xc000004f"),
			io::Error::other(io::Error::other(returned())),
		] {
			assert_eq!(
				QueryError::returned_query(&error, STATUS_EAS_NOT_SUPPORTED),
				None,
				"unrelated or indirectly wrapped error: {error:?}"
			);
		}
	}
}
