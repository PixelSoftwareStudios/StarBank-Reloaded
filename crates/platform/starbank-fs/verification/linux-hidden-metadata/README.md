# Hosted ext4 hidden-metadata negative control

WP-07 / REQ-SAVE-02. This synthetic diagnostic substantiates the reason Linux
replacement remains unavailable. It does not enable or exercise a production
replacement adapter. The existing visible-metadata probe did not seed a
privileged attribute; this fixture addresses only that missing negative control.

At `f86ef93`, native compilation and execution passed on hosted x64 and ARM64
ext4. Both actors omitted the known-present trusted attribute and received
`ENODATA` (61); independent observers verified live-path loss and displaced
preservation with `qualified_overwrite=false`. Exact cleanup passed. See the
[native evidence](../NATIVE_REPLACEMENT_QUALIFICATION.md#hosted-hidden-metadata-negative-control).

## Run contract

Run only in an explicitly selected disposable GitHub-hosted Linux job as its
ordinary runner user:

```sh
bash crates/platform/starbank-fs/verification/linux-hidden-metadata/run.sh
```

The wrapper accepts no arguments or alternative fixture paths. It needs system
GCC 13.3.0 as `cc`, Bash, GNU coreutils/find, Linux headers and existing noninteractive CI
`sudo`; it installs nothing. `RUNNER_TEMP` must be canonical and on actual ext4.
The helper checks held-directory `statfs`, `statx` mount ID and the exact
`/proc/self/mountinfo` type/device. Overlay, tmpfs, network and unknown profiles
fail, rather than count as success or a silent skip.

The wrapper exclusively creates `starbank-hidden-metadata.XXXXXXXX/fixture`
below `RUNNER_TEMP`, both mode 0700. Before starting the observer it records the
fixture device/inode. The observer requires fixed spelling, caller-owned parent
and fixture, matching device/inode, and an empty fixture. Path components are
opened without following symlinks. Caller IDs must match the CI sudo origin.
Environment gates prevent accidental ordinary local invocation; they are not a
security boundary or a general-purpose privileged service.

Only the isolated observer starts privileged. It requires root and already
available effective `CAP_SYS_ADMIN`, `CAP_CHOWN`, `CAP_DAC_OVERRIDE`, `CAP_SETUID`,
`CAP_SETGID` and `CAP_SETPCAP`. It never grants/enables capabilities. Setup uses
those existing rights only on two exclusive synthetic files. No mount, image,
audit/LSM policy, dependency, product process or user bank is involved. The
wrapper logs the kernel/compiler versions and hashes the compiled helper before
running it. Version logging was added after the first native run; no unlogged
kernel or compiler version is inferred for that result.
The compiler-version check pins the version observed on both qualified hosted
architectures; a changed compiler requires qualification rather than silent adoption.

## Assertions

1. Observer creates distinct same-device single-link regular files, assigns them
   to the caller, and seeds a binary trusted marker on the target plus a visible
   binary control. It independently reads both and proves the stage has neither.
2. One child drops groups and real/effective/saved IDs, clears effective,
   permitted, inheritable, ambient and bounding capabilities, sets `no_new_privs`
   and verifies its actual profile. It closes inherited observer file descriptions
   and opens both exact no-follow/nonblocking leaves under reduced credentials,
   comparing full identities to the retained witnesses.
3. Child proves the known trusted name is omitted from `flistxattr` while the
   visible control is present. Direct known-name read must fail, recording exact
   `EPERM`, `EACCES` or `ENODATA`. ENODATA is not proof of absence: the privileged
   observer already established actual presence.
4. Child copies its entire observed attribute set (exactly one visible control),
   flushes the stage, exchanges names with `RENAME_EXCHANGE`, flushes the directory
   and verifies both identities and exact payloads.
5. After normal child exit and positive reap, observer independently opens both
   final names and proves live trusted-marker absence while the displaced original
   retains its exact trusted value and old bytes. This is observed loss at the
   live path, not physical destruction of original metadata or qualified overwrite.

## Lifetime, cleanup and limits

Child execution has a 15-second controller deadline. Failure cleanup targets only
its owned PID, sends SIGKILL while waitable, and permits five seconds for reap.
`ECHILD` revokes signaling authority. Pass requires explicit reap; no worker is
detached. The reduced child installs a parent-death signal after credential
changes and checks its observer parent before effects. Synchronous kernel calls
outside that deadline still rely on the outer CI job timeout. No unconditional
teardown or durability claim is made.

Only after assertions and child reap does observer unlink the two known,
identity-checked files through its held directory, then verify an empty fixture.
The ordinary wrapper checks the original directory receipt, removes that empty
directory, and deletes only its regular helper/log after checking exact inventory.
Failures retain evidence; there is no recursive privileged cleanup or forced
unmount. Successful logs remain in CI stdout when the task-local log is removed.

This does not qualify trusted copying, ACLs, security-label namespaces, file
capabilities, ownership reassignment as editor behavior, other filesystems,
concurrent hostile namespace changes, process-crash recovery or power survival.
It assumes an exclusive fixture owned by the trusted CI job; the helper is not
installed setuid or exposed as an arbitrary privileged path API.

## Primary API basis

- [xattr namespaces](https://man7.org/linux/man-pages/man7/xattr.7.html)
- [getxattr errors](https://man7.org/linux/man-pages/man2/getxattr.2.html)
- [exchange semantics](https://man7.org/linux/man-pages/man2/rename.2.html)
- [capability sets](https://man7.org/linux/man-pages/man7/capabilities.7.html)
- [statx mount identity](https://man7.org/linux/man-pages/man2/statx.2.html)
- [parent-death signal](https://man7.org/linux/man-pages/man2/PR_SET_PDEATHSIG.2const.html)
