use std::{error::Error, ffi::CStr, fmt, io};

use windows_sys::Win32::Foundation::{ERROR_MOD_NOT_FOUND, ERROR_PROC_NOT_FOUND};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ModuleName {
	Ktm,
	Kernel,
}

impl ModuleName {
	pub(super) fn filename(self) -> &'static str {
		match self {
			Self::Ktm => "ktmw32.dll",
			Self::Kernel => "kernel32.dll",
		}
	}
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Export {
	CreateTransaction,
	CommitTransaction,
	RollbackTransaction,
	CreateFileTransacted,
}

impl Export {
	pub(super) fn name(self) -> &'static CStr {
		match self {
			Self::CreateTransaction => c"CreateTransaction",
			Self::CommitTransaction => c"CommitTransaction",
			Self::RollbackTransaction => c"RollbackTransaction",
			Self::CreateFileTransacted => c"CreateFileTransactedW",
		}
	}
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Stage {
	Load(ModuleName),
	Lookup(Export),
}

#[derive(Debug)]
pub(super) struct Unresolved {
	stage: Stage,
	source: io::Error,
}

impl From<Unresolved> for io::Error {
	fn from(error: Unresolved) -> Self {
		let raw = error.source.raw_os_error();
		let unavailable = match error.stage {
			Stage::Load(_) => raw == Some(ERROR_MOD_NOT_FOUND.cast_signed()),
			Stage::Lookup(_) => raw == Some(ERROR_PROC_NOT_FOUND.cast_signed()),
		};
		if unavailable {
			Self::new(io::ErrorKind::Unsupported, error)
		} else {
			Self::new(error.source.kind(), error)
		}
	}
}

impl fmt::Display for Unresolved {
	fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self.stage {
			Stage::Load(module) => {
				write!(
					out,
					"load system DLL {}: {}",
					module.filename(),
					self.source
				)
			}
			Stage::Lookup(export) => {
				write!(
					out,
					"lookup TxF export {:?}: {}",
					export.name(),
					self.source
				)
			}
		}
	}
}

impl Error for Unresolved {
	fn source(&self) -> Option<&(dyn Error + 'static)> {
		Some(&self.source)
	}
}

pub(super) struct Resolved<M, F> {
	pub(super) ktm: M,
	pub(super) kernel: M,
	pub(super) create_transaction: F,
	pub(super) commit_transaction: F,
	pub(super) rollback_transaction: F,
	pub(super) create_file_transacted: F,
}

/// Resolves every export before returning an API candidate. Resolution never invokes an export.
pub(super) fn resolve<M, F>(
	mut load: impl FnMut(ModuleName) -> io::Result<M>,
	mut lookup: impl FnMut(&M, Export) -> io::Result<F>,
) -> Result<Resolved<M, F>, Unresolved> {
	let mut load = |module| {
		load(module).map_err(|source| Unresolved {
			stage: Stage::Load(module),
			source,
		})
	};
	let mut lookup = |module: &M, export| {
		lookup(module, export).map_err(|source| Unresolved {
			stage: Stage::Lookup(export),
			source,
		})
	};
	let ktm = load(ModuleName::Ktm)?;
	let kernel = load(ModuleName::Kernel)?;
	let create_transaction = lookup(&ktm, Export::CreateTransaction)?;
	let commit_transaction = lookup(&ktm, Export::CommitTransaction)?;
	let rollback_transaction = lookup(&ktm, Export::RollbackTransaction)?;
	let create_file_transacted = lookup(&kernel, Export::CreateFileTransacted)?;
	Ok(Resolved {
		ktm,
		kernel,
		create_transaction,
		commit_transaction,
		rollback_transaction,
		create_file_transacted,
	})
}

#[cfg(test)]
#[path = "resolution/tests.rs"]
mod tests;
