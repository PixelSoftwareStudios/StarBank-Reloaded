use std::{cell::RefCell, io};

use windows_sys::Win32::Foundation::{
	ERROR_ACCESS_DENIED, ERROR_MOD_NOT_FOUND, ERROR_PROC_NOT_FOUND,
};

use super::{Export, ModuleName, Stage, resolve};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Request {
	Load(ModuleName),
	Lookup(ModuleName, Export),
}

const EXPECTED: [Request; 6] = [
	Request::Load(ModuleName::Ktm),
	Request::Load(ModuleName::Kernel),
	Request::Lookup(ModuleName::Ktm, Export::CreateTransaction),
	Request::Lookup(ModuleName::Ktm, Export::CommitTransaction),
	Request::Lookup(ModuleName::Ktm, Export::RollbackTransaction),
	Request::Lookup(ModuleName::Kernel, Export::CreateFileTransacted),
];

fn attempt<'a>(
	fail_at: Option<(Request, u32)>,
	requests: &RefCell<Vec<Request>>,
	drops: &'a RefCell<Vec<ModuleName>>,
) -> Result<super::Resolved<FakeModule<'a>, Request>, super::Unresolved> {
	let record = |request| {
		requests.borrow_mut().push(request);
		if let Some((at, code)) = fail_at
			&& request == at
		{
			return Err(io::Error::from_raw_os_error(code.cast_signed()));
		}
		Ok(request)
	};
	resolve(
		|name| {
			record(Request::Load(name))?;
			Ok(FakeModule { name, drops })
		},
		|module, export| record(Request::Lookup(module.name, export)),
	)
}

struct FakeModule<'a> {
	name: ModuleName,
	drops: &'a RefCell<Vec<ModuleName>>,
}

impl Drop for FakeModule<'_> {
	fn drop(&mut self) {
		self.drops.borrow_mut().push(self.name);
	}
}

#[test]
fn complete_resolution_needs_both_modules_and_all_exact_exports() {
	assert_eq!(ModuleName::Ktm.filename(), "ktmw32.dll");
	assert_eq!(ModuleName::Kernel.filename(), "kernel32.dll");
	assert_eq!(Export::CreateTransaction.name(), c"CreateTransaction");
	assert_eq!(Export::CommitTransaction.name(), c"CommitTransaction");
	assert_eq!(Export::RollbackTransaction.name(), c"RollbackTransaction");
	assert_eq!(
		Export::CreateFileTransacted.name(),
		c"CreateFileTransactedW"
	);

	let requests = RefCell::new(Vec::new());
	let drops = RefCell::new(Vec::new());
	let api = attempt(None, &requests, &drops).expect("all tokens present");
	assert_eq!(*requests.borrow(), EXPECTED);
	assert_eq!(api.create_transaction, EXPECTED[2]);
	assert_eq!(api.commit_transaction, EXPECTED[3]);
	assert_eq!(api.rollback_transaction, EXPECTED[4]);
	assert_eq!(api.create_file_transacted, EXPECTED[5]);
	assert!(drops.borrow().is_empty(), "API retains both references");
	drop(api);
	assert_eq!(*drops.borrow(), [ModuleName::Ktm, ModuleName::Kernel]);
}

#[test]
fn missing_each_module_or_export_cannot_produce_a_callable_api() {
	for (index, request) in EXPECTED.into_iter().enumerate() {
		let (stage, code) = match request {
			Request::Load(module) => (Stage::Load(module), ERROR_MOD_NOT_FOUND),
			Request::Lookup(_, export) => (Stage::Lookup(export), ERROR_PROC_NOT_FOUND),
		};
		let requests = RefCell::new(Vec::new());
		let drops = RefCell::new(Vec::new());
		let Err(error) = attempt(Some((request, code)), &requests, &drops) else {
			panic!("absence at {request:?} must prevent a candidate");
		};
		assert_eq!(error.stage, stage);
		assert_eq!(error.source.raw_os_error(), Some(code.cast_signed()));
		assert_eq!(io::Error::from(error).kind(), io::ErrorKind::Unsupported);
		assert_eq!(*requests.borrow(), EXPECTED[..=index]);
		let released: Vec<_> = EXPECTED[..index]
			.iter()
			.rev()
			.filter_map(|request| match request {
				Request::Load(module) => Some(*module),
				Request::Lookup(..) => None,
			})
			.collect();
		assert_eq!(
			*drops.borrow(),
			released,
			"releases partial load at {request:?}"
		);
	}
}

#[test]
fn loader_permission_failure_is_distinct_from_module_absence() {
	let requests = RefCell::new(Vec::new());
	let drops = RefCell::new(Vec::new());
	let Err(error) = attempt(Some((EXPECTED[0], ERROR_ACCESS_DENIED)), &requests, &drops) else {
		panic!("denied module load must prevent a candidate");
	};
	assert_eq!(
		error.source.raw_os_error(),
		Some(ERROR_ACCESS_DENIED.cast_signed())
	);
	assert_eq!(
		io::Error::from(error).kind(),
		io::ErrorKind::PermissionDenied
	);
	assert_eq!(*requests.borrow(), EXPECTED[..1]);
	assert!(drops.borrow().is_empty());
}
