#!/usr/bin/env bash
set -euo pipefail
if [[ $# -ne 0 || ${GITHUB_ACTIONS:-} != true || $(uname -s) != Linux ]]; then
  echo 'Refusing: this is an explicitly selected hosted Linux CI qualification.' >&2
  exit 2
fi
caller_uid=$(id -u)
caller_gid=$(id -g)
if [[ $caller_uid == 0 || $caller_gid == 0 || -z ${RUNNER_TEMP:-} || ! -d $RUNNER_TEMP || -L $RUNNER_TEMP ]]; then
  echo 'Refusing: an ordinary hosted caller and existing runner temporary root are required.' >&2
  exit 2
fi
runner_temp=$(realpath -- "$RUNNER_TEMP")
if [[ $runner_temp != "$RUNNER_TEMP" ]]; then
  echo 'Refusing: RUNNER_TEMP must be canonical.' >&2
  exit 2
fi
source_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
umask 077
work=$(mktemp -d -- "$runner_temp/starbank-hidden-metadata.XXXXXXXX")
fixture=$work/fixture
finished=false
report_exit() {
  status=$?
  if [[ $finished != true ]]; then
    echo "Retaining task-owned hidden-metadata evidence: $work (exit $status)" >&2
  fi
}
trap report_exit EXIT
mkdir -m 700 -- "$fixture"
fixture_device=$(stat -c '%d' -- "$fixture")
fixture_inode=$(stat -c '%i' -- "$fixture")
uname -srvm
cc --version
readonly qualified_compiler_version=13.3.0
if [[ $(cc -dumpfullversion -dumpversion) != "$qualified_compiler_version" ]]; then
  echo "Refusing: the fixture requires the qualified GCC $qualified_compiler_version." >&2
  exit 2
fi
cc -std=c11 -Wall -Wextra -Werror -Wformat=2 -O2 \
  "$source_dir/probe.c" "$source_dir/profile.c" "$source_dir/fixture.c" -o "$work/probe"
chmod 500 -- "$work/probe"
sha256sum -- "$work/probe"
# Only hosted setup observer is privileged. No mount, policy or product process.
sudo -n env GITHUB_ACTIONS=true STARBANK_HIDDEN_METADATA_CI=1 RUNNER_TEMP="$runner_temp" \
  "$work/probe" "$fixture" "$caller_uid" "$caller_gid" "$fixture_device" "$fixture_inode" \
  2>&1 | tee "$work/observations.log"
if [[ -L $fixture || ! -d $fixture || $(stat -c '%d' -- "$fixture") != "$fixture_device" || $(stat -c '%i' -- "$fixture") != "$fixture_inode" ]]; then
  echo 'Refusing cleanup: the exclusive fixture binding changed.' >&2
  exit 1
fi
rmdir -- "$fixture"
# Exact wrapper-owned outputs only; unexpected inventory prevents deletion.
if [[ -L $work/probe || -L $work/observations.log || ! -f $work/probe || ! -f $work/observations.log ]]; then
  echo 'Refusing cleanup: task output profile changed.' >&2
  exit 1
fi
if [[ $(find "$work" -mindepth 1 -maxdepth 1 -printf '.\n' | wc -l) -ne 2 ]]; then
  echo 'Refusing cleanup: unexpected task output remains.' >&2
  exit 1
fi
rm -- "$work/probe" "$work/observations.log"
rmdir -- "$work"
finished=true
printf '%s\n' 'Hosted hidden-metadata negative control passed; exact owned fixture and wrapper outputs removed.'
