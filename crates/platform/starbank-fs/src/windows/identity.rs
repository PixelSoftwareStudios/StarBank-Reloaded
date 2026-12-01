use std::{
	fmt,
	fs::File,
	path::{Component, Path, PathBuf},
};

use crate::{FileSnapshot, Fingerprint, StorageError};

use super::{
	DirectoryScope, Identity, Observation, absolute_path, file_snapshot, read_directory,
	read_file_bytes, terminal_name,
};

/// An observed Windows volume and file identifier for an ordinary local file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowsFileIdentity(Identity);

impl WindowsFileIdentity {
	/// Checks the snapshot storage policy and returns an identity without reading payload bytes.
	///
	/// The identity is useful for rechecking in-session file membership. A filesystem can
	/// reuse identifiers after a file is removed.
	///
	/// # Errors
	///
	/// Rejects paths and file types outside the Windows snapshot policy, or unavailable
	/// metadata or file identifiers.
	pub fn read(path: &Path) -> Result<Self, StorageError> {
		WindowsSourceReadGuard::open(path).map(|source| source.identity())
	}
}

/// Retained source and ancestry handles for an authorized Windows read operation.
///
/// The snapshot sharing policy refuses new unnamed-stream writers and source deletion.
/// Held directory handles refuse deletion and renaming of the inspected ancestry. Keep
/// this guard alive through any operation that reopens the same source path. Callers must
/// compare its identity with their authorized identity and revalidate their root scope.
/// Drive-letter mappings are not pinned. Use [`Self::ancestor_identity`] to check the
/// retained authorized root, and the guarded-adjacent catalog API for reopened I/O.
/// This does not lock named streams or all security metadata, or establish durability.
#[must_use = "keep the source read guard alive for the authorized operation"]
pub struct WindowsSourceReadGuard {
	_file: File,
	_scope: DirectoryScope,
	identity: WindowsFileIdentity,
	path: PathBuf,
}

impl WindowsSourceReadGuard {
	/// Opens an ordinary source under the existing Windows snapshot policy.
	///
	/// # Errors
	///
	/// Rejects unsafe paths, unsupported file types, incompatible open handles and
	/// unavailable observations. No source payload bytes are read or written.
	pub fn open(path: &Path) -> Result<Self, StorageError> {
		let name = terminal_name(path)?;
		let path = absolute_path(path)?;
		let scope = DirectoryScope::open(&path)?;
		let file = scope.open_file(name)?;
		let identity = WindowsFileIdentity(Observation::read(&file)?.identity);
		Ok(Self {
			_file: file,
			_scope: scope,
			identity,
			path,
		})
	}

	/// Admits a source only if its held file observation and parent still match the
	/// previously trusted snapshot.
	///
	/// Compares the retained file ID, size, attributes, change stamps, directory ID, and
	/// exact final path component. This metadata check does not read or rehash source bytes.
	/// # Errors
	/// Rejects a changed observation or any path or open failure rejected by [`Self::open`].
	pub fn open_expected(path: &Path, expected: &Fingerprint) -> Result<Self, StorageError> {
		let guard = Self::open(path)?;
		if expected.windows.directory != guard._scope.identity
			|| expected.windows.name != terminal_name(path)?
			|| expected.windows.file != Observation::read(&guard._file)?
		{
			return Err(StorageError::Conflict);
		}
		Ok(guard)
	}

	/// Returns the identity observed through the retained source handle.
	#[must_use]
	pub fn identity(&self) -> WindowsFileIdentity {
		self.identity
	}

	/// Reads the identity of an absolute ancestor from the retained directory handles.
	///
	/// This performs no path reopen or drive-letter lookup. Callers compare the result
	/// with the identity captured when their root was authorized.
	///
	/// # Errors
	///
	/// Rejects relative paths, traversal, paths outside the retained ancestry, and
	/// unavailable identity observations.
	pub fn ancestor_identity(&self, path: &Path) -> Result<WindowsDirectoryIdentity, StorageError> {
		if !path.is_absolute() {
			return Err(StorageError::UnsafePath(
				"an absolute ancestor path is required",
			));
		}
		let path = absolute_path(path)?;
		let parent = self.path.parent().ok_or(StorageError::Conflict)?;
		if !parent.starts_with(&path) {
			return Err(StorageError::Conflict);
		}
		let depth = path
			.components()
			.filter(|part| matches!(part, Component::Normal(_)))
			.count();
		let parent_depth = parent
			.components()
			.filter(|part| matches!(part, Component::Normal(_)))
			.count();
		// Ancestors are retained from the volume root (depth zero) through the
		// grandparent; the final parent has its own handle.
		let directory = if depth == parent_depth {
			&self._scope.parent
		} else {
			self._scope
				._ancestors
				.get(depth)
				.ok_or(StorageError::Conflict)?
		};
		Ok(WindowsDirectoryIdentity(Identity::read(directory)?))
	}

	pub(crate) fn require_source_path(&self, path: &Path) -> Result<(), StorageError> {
		if absolute_path(path)? != self.path {
			return Err(StorageError::Conflict);
		}
		Ok(())
	}

	pub(crate) fn adjacent_entries(
		&self,
		source: &Path,
	) -> Result<impl Iterator<Item = Result<PathBuf, StorageError>> + '_, StorageError> {
		self.require_source_path(source)?;
		let parent = self.path.parent().ok_or(StorageError::Conflict)?;
		read_directory::entries(&self._scope, parent)
	}

	pub(crate) fn read_adjacent_snapshot(
		&self,
		source: &Path,
		sibling: &Path,
		max_bytes: usize,
	) -> Result<FileSnapshot, StorageError> {
		self.require_source_path(source)?;
		let name = terminal_name(sibling)?;
		let sibling = absolute_path(sibling)?;
		if sibling.parent() != self.path.parent() || sibling == self.path {
			return Err(StorageError::Conflict);
		}
		let file = self._scope.open_file(name)?;
		let before = Observation::read(&file)?;
		if before.identity == self.identity.0 {
			return Err(StorageError::Conflict);
		}
		let bytes = read_file_bytes(&file, &before, max_bytes)?;
		let named = self
			._scope
			.open_file(name)
			.map_err(|_| StorageError::Conflict)?;
		if Observation::read(&named)? != before {
			return Err(StorageError::Conflict);
		}
		Ok(file_snapshot(bytes, before, self._scope.identity, name))
	}

	pub(super) fn matches_source(&self, directory: Identity, file: Identity) -> bool {
		self._scope.identity == directory && self.identity.0 == file
	}

	pub(super) fn parent_identity(&self) -> Identity {
		self._scope.identity
	}
}

impl fmt::Debug for WindowsSourceReadGuard {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("WindowsSourceReadGuard")
			.field("identity", &self.identity)
			.finish_non_exhaustive()
	}
}

/// An observed Windows volume and file identifier for an ordinary local directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowsDirectoryIdentity(Identity);

impl WindowsDirectoryIdentity {
	pub(super) fn from_scope(scope: &DirectoryScope) -> Self {
		Self(scope.identity)
	}

	/// Reads a directory identity subject to the Windows snapshot directory policy.
	///
	/// # Errors
	///
	/// Rejects unsupported drives, aliases, non-directory paths and unavailable identifiers.
	pub fn read(path: &Path) -> Result<Self, StorageError> {
		let path = absolute_path(path)?;
		Ok(Self::from_scope(&DirectoryScope::open_parent(&path)?))
	}

	/// Returns the serial number of the volume containing the directory.
	#[must_use]
	pub fn volume_serial(self) -> u64 {
		self.0.volume
	}

	/// Returns the volume's 128-bit file identifier for the directory.
	#[must_use]
	pub fn file_id(self) -> [u8; 16] {
		self.0.file_id
	}
}
