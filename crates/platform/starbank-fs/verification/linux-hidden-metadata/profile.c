#define _GNU_SOURCE
#include "probe.h"
#include <errno.h>
#include <fcntl.h>
#include <grp.h>
#include <inttypes.h>
#include <limits.h>
#include <linux/capability.h>
#include <linux/magic.h>
#include <linux/stat.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/statfs.h>
#include <sys/syscall.h>
#include <sys/sysmacros.h>
#include <unistd.h>

#define MOUNT_LINE_LIMIT 8192
#define MOUNT_TOTAL_LIMIT (1024 * 1024)

_Noreturn void fail(const char *phase) {
	int error = errno;
	fprintf(stderr, "FAIL phase=%s errno=%d (%s)\n", phase, error, strerror(error));
	exit(EXIT_FAILURE);
}
void require(bool condition, const char *phase) {
	if (!condition) fail(phase);
}
unsigned long parse_id(const char *text) {
	require(text != NULL && text[0] >= '1' && text[0] <= '9', "canonical nonzero identity argument");
	for (const char *p = text; *p; ++p)
		require(*p >= '0' && *p <= '9', "decimal identity argument");
	errno = 0;
	char *end = NULL;
	unsigned long value = strtoul(text, &end, 10);
	require(errno == 0 && end != NULL && *end == '\0' && value < UINT32_MAX,
		"bounded identity argument");
	return value;
}
static uint64_t capabilities(uint64_t *permitted, uint64_t *inheritable) {
	struct __user_cap_header_struct header = {_LINUX_CAPABILITY_VERSION_3, 0};
	struct __user_cap_data_struct data[2] = {{0}};
	require(syscall(SYS_capget, &header, data) == 0, "query current capabilities");
	*permitted = ((uint64_t)data[1].permitted << 32) | data[0].permitted;
	*inheritable = ((uint64_t)data[1].inheritable << 32) | data[0].inheritable;
	return ((uint64_t)data[1].effective << 32) | data[0].effective;
}
static int last_capability(void) {
	FILE *input = fopen("/proc/sys/kernel/cap_last_cap", "re");
	require(input != NULL, "open kernel capability limit");
	int value = -1;
	char trailing = 0;
	require(fscanf(input, "%d %c", &value, &trailing) == 1, "parse kernel capability limit");
	require(fclose(input) == 0, "close capability limit");
	require(value >= CAP_SYS_ADMIN && value <= CAPABILITY_LIMIT, "supported capability range");
	return value;
}
static uint64_t capability_mask(int command, int last) {
	uint64_t mask = 0;
	for (int bit = 0; bit <= last; ++bit) {
		int value = command == PR_CAPBSET_READ
			? prctl(command, bit, 0L, 0L, 0L)
			: prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_IS_SET, bit, 0L, 0L);
		require(value == 0 || value == 1, "query capability bounding/ambient bit");
		if (value) mask |= UINT64_C(1) << bit;
	}
	return mask;
}
static void log_profile(const char *role, uint64_t effective, uint64_t permitted,
	uint64_t inheritable, uint64_t bounding, uint64_t ambient) {
	uid_t real, current, saved;
	gid_t real_group, current_group, saved_group;
	require(getresuid(&real, &current, &saved) == 0 &&
		getresgid(&real_group, &current_group, &saved_group) == 0, "read credential profile");
	printf("PROFILE role=%s uid=%lu/%lu/%lu gid=%lu/%lu/%lu effective=%016" PRIx64
		" permitted=%016" PRIx64 " inheritable=%016" PRIx64 " bounding=%016" PRIx64
		" ambient=%016" PRIx64 " no_new_privs=%d\n", role,
		(unsigned long)real, (unsigned long)current, (unsigned long)saved,
		(unsigned long)real_group, (unsigned long)current_group, (unsigned long)saved_group,
		effective, permitted, inheritable, bounding, ambient, prctl(PR_GET_NO_NEW_PRIVS, 0L, 0L, 0L, 0L));
	require(fflush(stdout) == 0, "flush profile evidence");
}
void require_observer(void) {
	uint64_t permitted, inheritable;
	uint64_t effective = capabilities(&permitted, &inheritable);
	int last = last_capability();
	uint64_t snapshot[5] = {effective, permitted, inheritable,
		capability_mask(PR_CAPBSET_READ, last), capability_mask(PR_CAP_AMBIENT, last)};
	static bool seen;
	static uint64_t baseline[5];
	if (seen) require(memcmp(snapshot, baseline, sizeof(baseline)) == 0, "observer capability profile unchanged");
	else { memcpy(baseline, snapshot, sizeof(baseline)); seen = true; }
	log_profile("observer", effective, permitted, inheritable, snapshot[3], snapshot[4]);
	uint64_t required = (UINT64_C(1) << CAP_CHOWN) | (UINT64_C(1) << CAP_DAC_OVERRIDE)
		| (UINT64_C(1) << CAP_SYS_ADMIN) | (UINT64_C(1) << CAP_SETUID)
		| (UINT64_C(1) << CAP_SETGID) | (UINT64_C(1) << CAP_SETPCAP);
	require(getuid() == 0 && geteuid() == 0 && (effective & required) == required,
		"selected hosted observer profile unavailable (root and assigned setup capabilities required)");
}
void reduce_actor(uid_t owner, gid_t group, pid_t parent) {
	int last = last_capability();
	require(setgroups(0, NULL) == 0, "clear actor supplementary groups");
	require(prctl(PR_CAP_AMBIENT, PR_CAP_AMBIENT_CLEAR_ALL, 0L, 0L, 0L) == 0,
		"clear actor ambient capabilities");
	for (int bit = 0; bit <= last; ++bit)
		require(prctl(PR_CAPBSET_DROP, bit, 0L, 0L, 0L) == 0, "drop actor bounding capability");
	require(setresgid(group, group, group) == 0 && setresuid(owner, owner, owner) == 0,
		"drop actor user/group credentials");
	struct __user_cap_header_struct header = {_LINUX_CAPABILITY_VERSION_3, 0};
	struct __user_cap_data_struct zero[2] = {{0}};
	require(syscall(SYS_capset, &header, zero) == 0, "clear actor capability sets");
	require(prctl(PR_SET_NO_NEW_PRIVS, 1L, 0L, 0L, 0L) == 0, "set actor no_new_privs");
	// Credential changes clear PDEATHSIG; install it afterward, then close the race.
	require(prctl(PR_SET_PDEATHSIG, SIGKILL) == 0 && getppid() == parent,
		"bind actor lifetime to observer");
	uint64_t permitted, inheritable;
	uint64_t effective = capabilities(&permitted, &inheritable);
	uint64_t bounding = capability_mask(PR_CAPBSET_READ, last);
	uint64_t ambient = capability_mask(PR_CAP_AMBIENT, last);
	log_profile("actor", effective, permitted, inheritable, bounding, ambient);
	require(effective == 0 && permitted == 0 && inheritable == 0 && bounding == 0 && ambient == 0,
		"actor must have no capabilities");
	uid_t real, current, saved;
	gid_t real_group, current_group, saved_group;
	require(getresuid(&real, &current, &saved) == 0 && real == owner && current == owner && saved == owner,
		"actor user credential readback");
	require(getresgid(&real_group, &current_group, &saved_group) == 0 && real_group == group &&
		current_group == group && saved_group == group && getgroups(0, NULL) == 0,
		"actor group credential readback");
	require(prctl(PR_GET_NO_NEW_PRIVS, 0L, 0L, 0L, 0L) == 1, "actor no_new_privs readback");
}
int open_directory(const char *path) {
	require(path != NULL && path[0] == '/' && strlen(path) < PATH_MAX, "absolute bounded fixture path");
	int directory = open("/", O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
	require(directory >= 0, "open path anchor");
	char copy[PATH_MAX];
	memcpy(copy, path, strlen(path) + 1);
	char *position = NULL;
	for (char *part = strtok_r(copy + 1, "/", &position); part; part = strtok_r(NULL, "/", &position)) {
		require(strcmp(part, ".") != 0 && strcmp(part, "..") != 0, "no traversal components");
		int next = openat(directory, part, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
		require(next >= 0, "open held fixture component");
		require(close(directory) == 0, "close previous path component");
		directory = next;
	}
	return directory;
}
void qualify_directory(int fd, uid_t owner, gid_t group) {
	struct stat status;
	struct statfs filesystem;
	struct statx extended;
	memset(&extended, 0, sizeof(extended));
	require(fstat(fd, &status) == 0 && S_ISDIR(status.st_mode) &&
		(status.st_mode & 07777) == 0700 && status.st_uid == owner && status.st_gid == group,
		"fixture must be a private directory owned by caller");
	require(fstatfs(fd, &filesystem) == 0 && filesystem.f_type == EXT4_SUPER_MAGIC,
		"selected fixture filesystem is not the ext family");
	require(statx(fd, "", AT_EMPTY_PATH | AT_STATX_SYNC_AS_STAT, STATX_MNT_ID, &extended) == 0 &&
		(extended.stx_mask & STATX_MNT_ID) != 0, "query held fixture mount identity");
	FILE *mounts = fopen("/proc/self/mountinfo", "re");
	require(mounts != NULL, "open mount inventory");
	char line[MOUNT_LINE_LIMIT];
	size_t total = 0;
	unsigned matches = 0;
	while (fgets(line, sizeof(line), mounts)) {
		total += strlen(line);
		require(total <= MOUNT_TOTAL_LIMIT && strchr(line, '\n') != NULL, "bounded complete mount inventory");
		uint64_t id;
		unsigned device_major, device_minor;
		if (sscanf(line, "%" SCNu64 " %*u %u:%u", &id, &device_major, &device_minor) != 3 ||
			id != extended.stx_mnt_id) continue;
		char *separator = strstr(line, " - ");
		require(separator != NULL && strncmp(separator + 3, "ext4 ", 5) == 0 &&
			device_major == major(status.st_dev) && device_minor == minor(status.st_dev),
			"held mount must be exact local ext4");
		++matches;
	}
	require(!ferror(mounts) && fclose(mounts) == 0 && matches == 1,
		"unique complete ext4 mount proof");
	printf("FILESYSTEM type=ext4 mount_id=%" PRIu64 " device=%u:%u\n",
		(uint64_t)extended.stx_mnt_id, major(status.st_dev), minor(status.st_dev));
	require(fflush(stdout) == 0, "flush filesystem evidence");
}
