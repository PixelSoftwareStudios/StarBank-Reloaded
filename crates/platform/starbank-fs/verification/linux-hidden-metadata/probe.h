#ifndef STARBANK_HIDDEN_METADATA_PROBE_H
#define STARBANK_HIDDEN_METADATA_PROBE_H
#define _GNU_SOURCE
#include <stdbool.h>
#include <stdint.h>
#include <sys/stat.h>
#include <sys/types.h>

#define ATTRIBUTE_LIMIT 4096
#define CAPABILITY_LIMIT 63
#define CHILD_SECONDS 15
#define REAP_SECONDS 5
#define TARGET_NAME "Fixture.SC2Bank"
#define STAGE_NAME ".stage"
#define TRUSTED_NAME "trusted.starbank.fixture"
#define VISIBLE_NAME "user.starbank.fixture"

struct identity {
	dev_t device;
	ino_t inode;
	uid_t owner;
	gid_t group;
	mode_t mode;
};
struct fixture {
	int directory;
	int target;
	int stage;
	struct identity directory_id;
	struct identity target_id;
	struct identity stage_id;
};

_Noreturn void fail(const char *phase);
void require(bool condition, const char *phase);
unsigned long parse_id(const char *text);
void require_observer(void);
void reduce_actor(uid_t owner, gid_t group, pid_t parent);
void qualify_directory(int fd, uid_t owner, gid_t group);
int open_directory(const char *path);
struct identity file_identity(int fd);
void require_identity(int fd, struct identity expected);
void require_named_identity(int directory, const char *leaf, struct identity expected);
void initialize_fixture(struct fixture *fixture, const char *path, uid_t owner, gid_t group);
void actor_exchange(const struct fixture *fixture);
void verify_exchange(const struct fixture *fixture);
void cleanup_fixture(struct fixture *fixture);
#endif
