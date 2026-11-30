use std::cell::{Cell, RefCell};

use super::{Cache, get_or_initialize};
use crate::DialogError;

#[test]
fn failed_initialization_is_retained_without_a_second_attempt() {
	let cache = RefCell::new(Cache::Cold);
	let attempts = Cell::new(0);
	let first = get_or_initialize(&cache, || {
		attempts.set(attempts.get() + 1);
		Err::<(), _>(DialogError::ContextUnavailable)
	})
	.expect("initial admission");
	let second = get_or_initialize(&cache, || {
		attempts.set(attempts.get() + 1);
		Ok(())
	})
	.expect("cached outcome");
	assert!(std::ptr::eq(first, second));
	assert_eq!(*second, Err(DialogError::ContextUnavailable));
	assert_eq!(attempts.get(), 1);
}

#[test]
fn reentry_refuses_before_attempting_another_initialization() {
	let cache = RefCell::new(Cache::Cold);
	let nested_attempts = Cell::new(0);
	let result = get_or_initialize(&cache, || {
		assert!(matches!(
			get_or_initialize(&cache, || {
				nested_attempts.set(nested_attempts.get() + 1);
				false
			}),
			Err(DialogError::Busy)
		));
		true
	})
	.expect("outer initialization");
	assert!(*result);
	assert_eq!(nested_attempts.get(), 0);
}
