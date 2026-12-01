# Native replacement qualification for WP-07 and VO-05

Baseline `dfe70d8`. Linux replacement is an explicit WP-07 follow-up. The tested evidence below supports a narrow Linux syscall proof, but leaves Linux and Windows replacement unavailable in the product.

## Linux ext4 evidence

The pinned Rust image `rust:1.100.0-slim-bookworm` at `sha256:bb875b0f8ce726053e259034848c471840e96bfe591fd52556178ae9a05e6126` ran a native C probe using Linux 6.12.76-linuxkit arm64. The disposable Docker volume was mounted as ext4 according to Linux mountinfo. The container had zero effective and permitted capabilities, no network and no host filesystem bind mounts. The source probe used only synthetic bank strings and ACL entries.

- `renameat2(RENAME_EXCHANGE)` installed the staged inode and preserved the displaced inode and old bytes as a sibling. Both file sync and directory sync returned success. Read-back confirmed both contents, mode, uid, gid, one named-user POSIX ACL and a user xattr. Ownership was equal in the fixture, so owner reassignment was outside this test.
- Setting a new `trusted.*` test xattr failed with `EPERM`. The probe did not seed a privileged attribute. The ext4 list implementation itself gates visibility on `CAP_SYS_ADMIN`, and Linux documents the same ability boundary. A normal reader cannot tell whether an existing file has an invisible trusted attribute. [Linux ext4 xattr handler](https://codebrowser.dev/linux/linux/fs/ext4/xattr_trusted.c.html#ext4_xattr_trusted_list) [Linux xattr namespaces](https://man7.org/linux/man-pages/man7/xattr.7.html)
- A retained original inode can keep metadata for recovery, while the live path now carries the staged inode. Comparing readable ACLs and attributes proves visible parity only. This cannot establish the no-silent-metadata-change invariant for an arbitrary existing ext4 bank. A safe candidate needs filesystem-proven absence of hidden metadata or a kernel operation that preserves it with qualified crash behavior. The editor should keep default refusal until such a path qualifies. [Linux rename exchange semantics](https://man7.org/linux/man-pages/man2/rename.2.html#DESCRIPTION)

Reproduction using the accompanying synthetic probe:

```sh
docker run --rm -i --pull=never --network none --read-only \
  --cap-drop ALL --security-opt no-new-privileges \
  --tmpfs /tmp:rw,noexec,nosuid,nodev \
  --mount type=volume,destination=/probe,volume-nocopy \
  rust:1.100.0-slim-bookworm \
  sh -c 'set -eu
    cc -std=c17 -Wall -Wextra -Werror -x c - -o /probe/probe
    /probe/probe' < ext4-visible-probe.c
```

This establishes native Linux behavior on the disposable local ext4 volume with the stated fixtures. No product Linux overwrite path, power interruption, privileged-attribute copying, fscrypt, fs-verity, project IDs, network filesystem or overlay mount was exercised.

### Hosted hidden-metadata negative control

WP-07 / REQ-SAVE-02. The next [owned hosted fixture](linux-hidden-metadata/README.md) seeds one actual binary `trusted.*` attribute under an observer that already has `CAP_SYS_ADMIN`, then runs the exchange actor as the ordinary file owner with empty capability sets, no supplementary groups and `no_new_privs`. The actor closes inherited file descriptions and independently opens the exact ordinary files with no-follow/nonblocking flags, comparing their complete identities to the held witnesses. It must observe the visible control attribute, omit the known trusted name from listing, record the actual direct-read failure, copy visible metadata and exchange the synthetic inodes.

The observer must independently prove that the live name now carries the stage's identity/new bytes without the trusted attribute, while the displaced original retains its identity, bytes and exact trusted value. Successful visible-only verification is therefore a negative preservation result, not qualification for product overwrite. The fixture requires actual ext4 via held-file filesystem/device and mount-ID checks; absent capability or filesystem profiles fail the selected case rather than count as a pass.

The wrapper admits an exclusive mode-0700 hosted runner-temporary fixture with exact device/inode receipts. The observer binds its expected ordinary UID/GID to the CI sudo origin, uses fixed exclusive leaf names and held descriptors, bounds child termination/reap and deletes only its two identity-checked files after successful observation. The wrapper removes only known outputs and empty directories. Failure retains its task-owned evidence; there is no recursive privileged cleanup, mount, image, user-bank or product operation. The trusted workflow/private directory is the admission boundary; environment flags alone do not attest a host or exclude malicious concurrent same-UID activity.

Independent source review, ShellCheck, Bash syntax and whitespace checks passed; a non-hosted invocation refused with exit 2 before effects. Linux C compilation and native execution remain pending the two hosted Linux matrix legs. No local privileged operation was executed. Hidden-metadata copying, other filesystem/security policies, concurrent hostile actors, crash/power survival and production Linux replacement remain unqualified.

At `f86ef93`, strict C compilation and native execution passed on both hosted Ubuntu 24.04 architectures. Both actual mounts were ext4. The observer seeded a six-byte binary trusted attribute and four-byte visible control on distinct inodes. Each ordinary actor ran as UID/GID 1001 with all five capability sets zero and `no_new_privs=1`, omitted the known-present trusted name and received direct-read `ENODATA` (61). After visible-only copy/exchange and normal child reap, both independent observers proved `live_trusted_absent=true displaced_trusted_exact=true qualified_overwrite=false`. Exact two-file and wrapper cleanup completed. This demonstrates live-path metadata loss, not destruction of the displaced original's attribute. All fifteen CI jobs passed. [x64 witness](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46691403808/job/142799505899#step:10:1) · [ARM64 witness](https://github.com/PixelSoftwareStudios/StarBank-Reloaded/actions/runs/46691403808/job/142799506031#step:10:1)

The logged probe SHA-256 values were `de44e9d1a9363b757dddadca26e77e651a6be8e0cc98f9594f72464ad22a740c` (x64) and `b9222d6d383614e538f0fb3158c1a05d03f3e82c67e1b2c1a7c6d789ae0693cb` (ARM64). Kernel/compiler version capture is a separate wrapper observability follow-up; no unlogged version is inferred. Linux overwrite stays disabled.

## Windows NTFS authoring and verifier gaps

The existing product reads local Windows snapshots and cross-compiles the Win32 metadata bindings. There is no native Windows runtime evidence for this baseline. The Mac host lacks the MSVC linker, and the available virtual-machine CLI could not reach its local daemon. Start with an ordinary local NTFS fixture directory on a native Windows runner and an unprivileged product token. Keep create-only and replace-qualified capabilities separate.

| Boundary | Prerequisite before enabling a writer |
|---|---|
| Scope | Hold the validated parent handles through publication and verify the actual target volume and filesystem. Restrict qualification to local NTFS. Reject symlink/junction/reparse, offline, read-only, non-regular and multiply linked targets and unqualified file attributes before creating a stage. Exercise a concurrent parent or name change. |
| Create only | Stage exclusively under a private security descriptor in the existing destination directory. Flush the staged file, publish without the replace or cross-volume copy modes, then verify the destination has its expected file ID and digest. A file that appears just before publication must survive byte-for-byte. |
| Replacing an expected file | Capture volume and 128-bit file ID, bytes, and supported metadata through no-follow handles. Keep a same-volume recovery name that cannot collide with a user file. Test `ReplaceFileW` with zero flags, stage and target sharing masks, and an original-name swap immediately before publication. Verify the destination is the stage inode and the displaced name is the observed original. The snapshot reader currently denies write and delete sharing. A replacement probe needs a deliberately narrower sharing contract alongside explicit late-conflict detection. |
| Metadata verifier | Measure and compare owner, group, DACL, descriptor flags and supported file attributes. Use a fixture with explicit and inherited ACEs. Independently identify SACL behavior, security resource attributes, encryption/compression and named data streams. A candidate may reject unqualified files before publication when it can identify them. Failure to read a SACL does not establish that it is absent, and the product should not enable additional token privileges. |
| Durability | Distinguish file flush, parent namespace publication, read-back and power survival. `ReplaceFileW` does not support its write-through flag. Qualify available unprivileged flush behavior and name persistence separately. Process termination before replacement, after replacement and after verification provides recovery evidence while the OS remains running. Power survival needs separate evidence. |
| Outcomes | Preserve Windows last-error immediately. Treat a failed post-publication check or ambiguous namespace error as uncertain, preserve both candidate artifacts and require explicit recovery. Microsoft documents 1175 with the original names intact, 1176 with names depending on the requested backup, and 1177 with a moved original and possible metadata merge. Re-observe names, identities and bytes before an unchanged disposition. |

Microsoft documents that `ReplaceFileW` preserves selected fields, including DACLs and named streams subject to merge rules, and publishes the stage's file ID. That preservation list does not establish owner, group and full audit ACL parity. `GetSecurityInfo` needs `READ_CONTROL` for the owner, group and DACL and `ACCESS_SYSTEM_SECURITY` with the proper privilege for a SACL. A handle-relative stream information query or an independently bound enumerator must account for metadata not present in the unnamed bank stream. [Microsoft ReplaceFileW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-replacefilew) [Microsoft GetSecurityInfo](https://learn.microsoft.com/en-us/windows/win32/api/aclapi/nf-aclapi-getsecurityinfo) [Microsoft stream enumeration](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-findfirststreamw) [Microsoft FlushFileBuffers](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-flushfilebuffers)

Initial native acceptance should cover a normal destination, a competing create, sharing masks that permit and refuse replacement, a late external change, each observable partial-failure state, named data streams, explicit and inherited DACLs, an inaccessible descriptor, link and reparse refusal, and process death. The verifier must use independently captured identity and metadata for the synthetic inputs and record the Windows build, volume type, token capabilities, exit codes and case results.
