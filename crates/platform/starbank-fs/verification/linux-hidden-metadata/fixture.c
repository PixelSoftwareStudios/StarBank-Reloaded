#define _GNU_SOURCE
#include "probe.h"
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <linux/fs.h>
#include <stdio.h>
#include <string.h>
#include <sys/syscall.h>
#include <sys/xattr.h>
#include <unistd.h>

static const unsigned char old_data[] = "<Bank version='1'/>";
static const unsigned char new_data[] = "<Bank version='2'/>";
static const unsigned char trusted[] = {0, 0xff, 1, 0x80, 0, 0xfe};
static const unsigned char visible[] = {0xa5, 0, 0x7f, 0x55};

struct identity file_identity(int fd) {
	struct stat s;
	require(fstat(fd, &s) == 0, "read held identity");
	require((S_ISREG(s.st_mode) && s.st_nlink == 1) || S_ISDIR(s.st_mode), "ordinary fixture object");
	return (struct identity){s.st_dev, s.st_ino, s.st_uid, s.st_gid, s.st_mode};
}
void require_identity(int fd, struct identity expected) {
	struct identity actual = file_identity(fd);
	require(actual.device == expected.device && actual.inode == expected.inode &&
		actual.owner == expected.owner && actual.group == expected.group && actual.mode == expected.mode,
		"held object identity and owner/mode");
}
void require_named_identity(int directory, const char *leaf, struct identity expected) {
	int file = openat(directory, leaf, O_RDONLY | O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK);
	require(file >= 0, "open exact fixture leaf");
	require_identity(file, expected);
	require(close(file) == 0, "close independent fixture leaf");
}
static void expect_bytes(int fd, const unsigned char *expected, size_t length) {
	unsigned char actual[128];
	require(length < sizeof(actual), "bounded synthetic payload");
	ssize_t count = pread(fd, actual, sizeof(actual), 0);
	require(count == (ssize_t)length && memcmp(actual, expected, length) == 0, "exact payload and EOF");
}
static void expect_attribute(int fd, const char *name, const unsigned char *expected, size_t length) {
	unsigned char actual[ATTRIBUTE_LIMIT];
	ssize_t count = fgetxattr(fd, name, actual, sizeof(actual));
	require(count == (ssize_t)length && memcmp(actual, expected, length) == 0, "exact seeded binary attribute");
}
static bool contains_name(const char *list, size_t length, const char *name) {
	size_t offset = 0;
	bool found = false;
	while (offset < length) {
		size_t size = strnlen(list + offset, length - offset);
		require(size > 0 && size < length - offset, "complete nonempty attribute name");
		if (strcmp(list + offset, name) == 0) {
			require(!found, "no duplicate attribute names");
			found = true;
		}
		offset += size + 1;
	}
	return found;
}
static void require_empty_directory(int fd) {
	// An independent open description avoids sharing a previous readdir cursor.
	int copy = openat(fd, ".", O_RDONLY | O_DIRECTORY | O_CLOEXEC);
	require(copy >= 0, "open held directory for empty check");
	DIR *directory = fdopendir(copy);
	require(directory != NULL, "open owned directory enumeration");
	errno = 0;
	struct dirent *entry;
	while ((entry = readdir(directory)) != NULL) {
		require(strcmp(entry->d_name, ".") == 0 || strcmp(entry->d_name, "..") == 0, "fixture directory must be empty");
		errno = 0;
	}
	require(errno == 0, "complete fixture empty check");
	require(closedir(directory) == 0, "close fixture enumeration");
}
static int create_file(int directory, const char *leaf, const unsigned char *bytes, size_t size, uid_t owner, gid_t group) {
	int fd = openat(directory, leaf, O_RDWR | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0600);
	require(fd >= 0, "exclusive synthetic fixture creation");
	require(fchmod(fd, 0600) == 0 && fchown(fd, owner, group) == 0, "set fixture ownership/mode");
	require(write(fd, bytes, size) == (ssize_t)size, "complete bounded fixture write");
	expect_bytes(fd, bytes, size);
	return fd;
}
void initialize_fixture(struct fixture *f, const char *path, uid_t owner, gid_t group) {
	// Main has opened and admitted this exact held directory before any effects.
	(void)path;
	qualify_directory(f->directory, owner, group);
	require_empty_directory(f->directory);
	f->directory_id = file_identity(f->directory);
	f->target = create_file(f->directory, TARGET_NAME, old_data, sizeof(old_data) - 1, owner, group);
	f->stage = create_file(f->directory, STAGE_NAME, new_data, sizeof(new_data) - 1, owner, group);
	f->target_id = file_identity(f->target);
	f->stage_id = file_identity(f->stage);
	require(f->target_id.device == f->directory_id.device && f->stage_id.device == f->directory_id.device &&
		f->target_id.inode != f->stage_id.inode, "distinct same-device fixture inodes");
	require(fsetxattr(f->target, TRUSTED_NAME, trusted, sizeof(trusted), XATTR_CREATE) == 0, "seed trusted marker");
	require(fsetxattr(f->target, VISIBLE_NAME, visible, sizeof(visible), XATTR_CREATE) == 0, "seed visible marker");
	expect_attribute(f->target, TRUSTED_NAME, trusted, sizeof(trusted));
	expect_attribute(f->target, VISIBLE_NAME, visible, sizeof(visible));
	char names[ATTRIBUTE_LIMIT];
	ssize_t count = flistxattr(f->target, names, sizeof(names));
	require(count >= 0 && contains_name(names, (size_t)count, TRUSTED_NAME) &&
		contains_name(names, (size_t)count, VISIBLE_NAME) &&
		(size_t)count == sizeof(TRUSTED_NAME) + sizeof(VISIBLE_NAME), "observer sees only two seeded attributes");
	errno = 0;
	require(fgetxattr(f->stage, TRUSTED_NAME, names, sizeof(names)) == -1 && errno == ENODATA, "stage has no trusted marker");
	require(flistxattr(f->stage, names, sizeof(names)) == 0, "stage initially has no attributes");
	require(fsync(f->target) == 0 && fsync(f->stage) == 0 && fsync(f->directory) == 0, "sync seeded fixture");
	printf("SEEDED trusted_bytes=%zu visible_bytes=%zu distinct_inodes=true\n", sizeof(trusted), sizeof(visible));
	require(fflush(stdout) == 0, "flush seed evidence");
}
void actor_exchange(const struct fixture *witness) {
	struct fixture own = *witness;
	require(close(own.target) == 0 && close(own.stage) == 0, "actor closes inherited observer file descriptions");
	own.target = openat(own.directory, TARGET_NAME, O_RDWR | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
	own.stage = openat(own.directory, STAGE_NAME, O_RDWR | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
	require(own.target >= 0 && own.stage >= 0, "ordinary actor opens both exact leaves after reduction");
	require_identity(own.target, own.target_id);
	require_identity(own.stage, own.stage_id);
	const struct fixture *f = &own;
	require_identity(f->directory, f->directory_id);
	require_named_identity(f->directory, TARGET_NAME, f->target_id);
	require_named_identity(f->directory, STAGE_NAME, f->stage_id);
	char names[ATTRIBUTE_LIMIT];
	ssize_t count = flistxattr(f->target, names, sizeof(names));
	require(count >= 0 && !contains_name(names, (size_t)count, TRUSTED_NAME) &&
		contains_name(names, (size_t)count, VISIBLE_NAME) && (size_t)count == sizeof(VISIBLE_NAME), "actor hidden-name omission with visible control");
	unsigned char value[ATTRIBUTE_LIMIT];
	errno = 0;
	ssize_t result = fgetxattr(f->target, TRUSTED_NAME, value, sizeof(value));
	int error = errno;
	// getxattr's ENODATA can mean absent OR inaccessible. Observer proved presence.
	require(result == -1 && (error == EPERM || error == EACCES || error == ENODATA), "actor cannot read known-present trusted marker");
	printf("HIDDEN actor_list_omits=true direct_read_errno=%d\n", error);
	expect_attribute(f->target, VISIBLE_NAME, visible, sizeof(visible));
	require(fsetxattr(f->stage, VISIBLE_NAME, visible, sizeof(visible), XATTR_CREATE) == 0, "copy complete visible attribute set");
	expect_attribute(f->stage, VISIBLE_NAME, visible, sizeof(visible));
	require(fsync(f->stage) == 0, "sync visible-only stage");
	require(syscall(SYS_renameat2, f->directory, STAGE_NAME, f->directory, TARGET_NAME, RENAME_EXCHANGE) == 0, "exchange synthetic inodes");
	require(fsync(f->directory) == 0, "sync exchange directory");
	require_named_identity(f->directory, TARGET_NAME, f->stage_id);
	require_named_identity(f->directory, STAGE_NAME, f->target_id);
	expect_bytes(f->stage, new_data, sizeof(new_data) - 1);
	expect_bytes(f->target, old_data, sizeof(old_data) - 1);
	puts("EXCHANGED visible_copy=true same_device=true exact_payloads=true");
	require(fflush(stdout) == 0, "flush actor evidence");
	require(close(own.target) == 0 && close(own.stage) == 0, "close ordinary actor file descriptions");
}
void verify_exchange(const struct fixture *f) {
	require_identity(f->directory, f->directory_id);
	require_named_identity(f->directory, TARGET_NAME, f->stage_id);
	require_named_identity(f->directory, STAGE_NAME, f->target_id);
	int live = openat(f->directory, TARGET_NAME, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
	int old = openat(f->directory, STAGE_NAME, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
	require(live >= 0 && old >= 0, "observer independently opens final names");
	require_identity(live, f->stage_id);
	require_identity(old, f->target_id);
	expect_bytes(live, new_data, sizeof(new_data) - 1);
	expect_bytes(old, old_data, sizeof(old_data) - 1);
	expect_attribute(live, VISIBLE_NAME, visible, sizeof(visible));
	expect_attribute(old, VISIBLE_NAME, visible, sizeof(visible));
	expect_attribute(old, TRUSTED_NAME, trusted, sizeof(trusted));
	unsigned char value[ATTRIBUTE_LIMIT];
	errno = 0;
	require(fgetxattr(live, TRUSTED_NAME, value, sizeof(value)) == -1 && errno == ENODATA, "observer proves live trusted loss");
	puts("NEGATIVE_CONTROL live_trusted_absent=true displaced_trusted_exact=true qualified_overwrite=false");
	require(fflush(stdout) == 0, "flush negative-control evidence");
	require(close(live) == 0 && close(old) == 0, "close independent final readers");
}
void cleanup_fixture(struct fixture *f) {
	// No recursion. Mismatched names refuse cleanup and retain evidence.
	require_identity(f->directory, f->directory_id);
	require_named_identity(f->directory, TARGET_NAME, f->stage_id);
	require_named_identity(f->directory, STAGE_NAME, f->target_id);
	require(unlinkat(f->directory, TARGET_NAME, 0) == 0, "unlink only verified live fixture");
	require(unlinkat(f->directory, STAGE_NAME, 0) == 0, "unlink only verified displaced fixture");
	require(fsync(f->directory) == 0, "sync owned cleanup");
	require(close(f->target) == 0 && close(f->stage) == 0, "close original fixture handles");
	require_empty_directory(f->directory);
	require(close(f->directory) == 0, "close empty fixture directory");
	puts("CLEANUP exact_two_files_removed=true fixture_empty=true");
}
