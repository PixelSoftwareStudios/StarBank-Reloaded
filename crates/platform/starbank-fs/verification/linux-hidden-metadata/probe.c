#define _GNU_SOURCE
#include "probe.h"
#include <errno.h>
#include <inttypes.h>
#include <limits.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define WORK_PREFIX "starbank-hidden-metadata."
#define RANDOM_SUFFIX_LENGTH 8
#define POLL_NANOSECONDS 10000000L
static pid_t observer_pid, actor_pid;
static bool actor_reaped, retirement_attempted;

static uintmax_t counter(const char *text) {
	require(text != NULL && text[0] >= '1' && text[0] <= '9', "canonical device/inode counter");
	for (const char *p = text; *p; ++p) require(*p >= '0' && *p <= '9', "decimal device/inode counter");
	errno = 0;
	char *end = NULL;
	uintmax_t value = strtoumax(text, &end, 10);
	require(errno == 0 && end != NULL && *end == '\0', "bounded device/inode counter");
	return value;
}
static bool environment_is(const char *name, const char *expected) {
	const char *value = getenv(name);
	return value != NULL && strcmp(value, expected) == 0;
}
static void admit_path(const char *path, uid_t owner, gid_t group) {
	const char *temporary = getenv("RUNNER_TEMP");
	require(temporary != NULL && temporary[0] == '/', "hosted runner temporary root required");
	char canonical[PATH_MAX];
	require(realpath(temporary, canonical) != NULL && strcmp(canonical, temporary) == 0, "canonical runner root");
	size_t prefix = strlen(temporary);
	require(strncmp(path, temporary, prefix) == 0 && path[prefix] == '/', "fixture belongs to runner root");
	const char *work = path + prefix + 1;
	size_t size = sizeof(WORK_PREFIX) - 1 + RANDOM_SUFFIX_LENGTH;
	require(strlen(work) == size + sizeof("/fixture") - 1 && strncmp(work, WORK_PREFIX, sizeof(WORK_PREFIX) - 1) == 0 && strcmp(work + size, "/fixture") == 0, "fixed exclusive task fixture spelling");
	for (size_t i = sizeof(WORK_PREFIX) - 1; i < size; ++i)
		require((work[i] >= 'A' && work[i] <= 'Z') || (work[i] >= 'a' && work[i] <= 'z') || (work[i] >= '0' && work[i] <= '9'), "task random suffix alphabet");
	char parent[PATH_MAX];
	require(strlen(path) < sizeof(parent), "bounded fixture pathname");
	memcpy(parent, path, strlen(path) + 1);
	parent[strlen(path) - (sizeof("/fixture") - 1)] = '\0';
	int held = open_directory(parent);
	struct identity id = file_identity(held);
	require(S_ISDIR(id.mode) && (id.mode & 07777) == 0700 && id.owner == owner && id.group == group, "exclusive task parent ownership/mode");
	require(close(held) == 0, "close task parent admission handle");
}
static struct timespec now(void) {
	struct timespec value;
	require(clock_gettime(CLOCK_MONOTONIC, &value) == 0, "read child monotonic deadline");
	return value;
}
static bool wait_bounded(pid_t child, int seconds, int *status) {
	struct timespec start = now();
	for (;;) {
		pid_t result = waitpid(child, status, WNOHANG);
		if (result == child) return true;
		if (result < 0 && errno != EINTR) {
            if (errno == ECHILD) actor_pid = 0; // No signal after wait ownership is lost.
            return false;
        }
		struct timespec current = now();
		if (current.tv_sec - start.tv_sec > seconds || (current.tv_sec - start.tv_sec == seconds && current.tv_nsec >= start.tv_nsec)) return false;
		struct timespec pause = {0, POLL_NANOSECONDS};
		if (nanosleep(&pause, NULL) != 0 && errno != EINTR) return false;
	}
}
static void retire_actor(void) {
	if (getpid() != observer_pid || actor_pid <= 0 || actor_reaped || retirement_attempted) return;
	retirement_attempted = true;
	int error = 0, status = 0;
	if (kill(actor_pid, SIGKILL) != 0 && errno != ESRCH) error = errno;
	if (wait_bounded(actor_pid, REAP_SECONDS, &status)) {
		actor_reaped = true;
		fprintf(stderr, "ACTOR_CLEANUP owned_child_reaped=true kill_errno=%d\n", error);
	} else fprintf(stderr, "ACTOR_CLEANUP FAILURE owned_child_reap_unproved=true errno=%d\n", errno);
}
int main(int argc, char **argv) {
	require(argc == 6, "usage: probe fixture caller_uid caller_gid expected_device expected_inode");
	require(environment_is("GITHUB_ACTIONS", "true") && environment_is("STARBANK_HIDDEN_METADATA_CI", "1"), "hosted-only explicit qualification gate");
	uid_t owner = (uid_t)parse_id(argv[2]);
	gid_t group = (gid_t)parse_id(argv[3]);
	require(parse_id(getenv("SUDO_UID")) == (unsigned long)owner && parse_id(getenv("SUDO_GID")) == (unsigned long)group, "caller IDs match CI sudo origin");
	require_observer();
	admit_path(argv[1], owner, group);
	struct fixture fixture = {.directory = open_directory(argv[1]), .target = -1, .stage = -1};
	struct identity initial = file_identity(fixture.directory);
	require((uintmax_t)initial.device == counter(argv[4]) && (uintmax_t)initial.inode == counter(argv[5]), "fixture matches exclusive wrapper device/inode receipt");
	initialize_fixture(&fixture, argv[1], owner, group);
	observer_pid = getpid();
	require(atexit(retire_actor) == 0, "register observer-only actor cleanup");
	struct sigaction action;
	memset(&action, 0, sizeof(action));
	action.sa_handler = SIG_DFL;
	require(sigemptyset(&action.sa_mask) == 0 && sigaction(SIGCHLD, &action, NULL) == 0, "waitable child disposition");
	require(fflush(NULL) == 0, "flush evidence before fork");
	actor_pid = fork();
	require(actor_pid >= 0, "fork owned actor");
	if (actor_pid == 0) {
		reduce_actor(owner, group, observer_pid);
		actor_exchange(&fixture);
		_Exit(EXIT_SUCCESS);
	}
	int status = 0;
	if (!wait_bounded(actor_pid, CHILD_SECONDS, &status)) {
		retire_actor();
		errno = ETIMEDOUT;
		fail("actor deadline or wait failure; evidence retained");
	}
	actor_reaped = true;
	require(WIFEXITED(status) && WEXITSTATUS(status) == 0, "actor normal exit after all assertions");
	puts("ACTOR normal_exit=true reaped=true");
	require_observer();
	int rebound = open_directory(argv[1]);
	require_identity(rebound, initial);
	require(close(rebound) == 0, "close independent fixture root binding");
	verify_exchange(&fixture);
	cleanup_fixture(&fixture);
	require(fflush(stdout) == 0, "flush final evidence");
	return EXIT_SUCCESS;
}
