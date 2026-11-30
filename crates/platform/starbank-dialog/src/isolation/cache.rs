use std::cell::RefCell;

use crate::DialogError;

pub(super) enum Cache<T: 'static> {
	Cold,
	Building,
	Ready(&'static T),
}

/// Retains the first complete outcome, including failure, for process lifetime.
pub(super) fn get_or_initialize<T: 'static>(
	cache: &RefCell<Cache<T>>,
	initialize: impl FnOnce() -> T,
) -> Result<&'static T, DialogError> {
	{
		let mut slot = cache.try_borrow_mut().map_err(|_| DialogError::Busy)?;
		match *slot {
			Cache::Ready(outcome) => return Ok(outcome),
			Cache::Building => return Err(DialogError::Busy),
			Cache::Cold => *slot = Cache::Building,
		}
	}
	// No RefCell borrow crosses initialization, which can reenter this cache.
	let outcome = Box::leak(Box::new(initialize()));
	*cache.try_borrow_mut().map_err(|_| DialogError::Busy)? = Cache::Ready(outcome);
	Ok(outcome)
}

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;
