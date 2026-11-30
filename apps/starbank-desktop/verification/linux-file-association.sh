#!/usr/bin/env bash
set -euo pipefail

fail() {
  printf '%s\n' "$1" >&2
  exit 1
}

if [[ $# -ne 1 ]]; then
  printf 'Usage: %s <verified-deb-path>\n' "${0##*/}" >&2
  exit 2
fi
package=$1
[[ -f $package && ! -L $package && -s $package ]] || fail 'Expected a nonempty regular DEB.'

scratch=$(mktemp -d /tmp/starbank-association.XXXXXXXX)
trap 'rm -r -- "$scratch"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
export LC_ALL=C
export XDG_DATA_HOME="$scratch/user-data" XDG_DATA_DIRS="$scratch/package-data"
export XDG_CONFIG_HOME="$scratch/user-config" XDG_CONFIG_DIRS="$scratch/system-config"
export XDG_CACHE_HOME="$scratch/cache" XDG_STATE_HOME="$scratch/state"
export XDG_RUNTIME_DIR="$scratch/runtime"
export GIO_USE_VFS=local
unset XDG_CURRENT_DESKTOP DISPLAY WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS
mkdir -p -- "$XDG_DATA_HOME/applications" "$XDG_CONFIG_HOME" "$XDG_CONFIG_DIRS" \
  "$XDG_DATA_DIRS" "$XDG_CACHE_HOME" "$XDG_STATE_HOME"
mkdir -m 700 -- "$XDG_RUNTIME_DIR"

bank_mime=application/x-sc2bank
desktop_id=starbank-reloaded.desktop
prior_id=existing-bank-editor.desktop
default_file="$XDG_CONFIG_HOME/mimeapps.list"
cat > "$XDG_DATA_HOME/applications/$prior_id" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Existing bank editor fixture
Exec=/bin/true %F
MimeType=application/x-sc2bank;
DESKTOP
printf '[Default Applications]\n%s=%s;\n' "$bank_mime" "$prior_id" > "$default_file"
cp -- "$default_file" "$scratch/prior-default"
update-desktop-database "$XDG_DATA_HOME/applications"

assert_prior_default() {
  local associations=$1
  grep -Eq '^Default application .*: existing-bank-editor\.desktop$' <<< "$associations" ||
    fail "The explicit fixture default was not selected: $associations"
  cmp -s -- "$default_file" "$scratch/prior-default" || fail 'The fixture default was modified.'
}
initial_associations=$(gio mime "$bank_mime")
assert_prior_default "$initial_associations"

dpkg-deb --extract "$package" "$scratch/payload"
share="$scratch/payload/usr/share"
launcher="$share/applications/$desktop_id"
bank_definition="$share/mime/packages/starbank-sc2bank.xml"
for path in "$launcher" "$bank_definition"; do
  [[ -f $path && ! -L $path ]] || fail "Expected a regular package file: $path"
done
desktop-file-validate "$launcher"
exec_line=$(grep -Fx 'Exec=starbank-desktop %F' "$launcher") ||
  fail 'Unexpected desktop launcher command.'
grep -Fxq "MimeType=$bank_mime;" "$launcher" || fail 'Unexpected desktop MIME type.'
mkdir -p -- "$XDG_DATA_DIRS/applications" "$XDG_DATA_DIRS/mime/packages"
cp -- "$launcher" "$XDG_DATA_DIRS/applications/$desktop_id"
cp -- "$bank_definition" "$XDG_DATA_DIRS/mime/packages/"
update-mime-database "$XDG_DATA_DIRS/mime"
update-desktop-database "$XDG_DATA_DIRS/applications"

# GIO resolves desktop candidates against PATH. Query the package's entry with
# its executable visible, and never use that executable for an actual launch.
gio_bin=$(command -v gio)
associations=$(PATH="$scratch/payload/usr/bin:$PATH" "$gio_bin" mime "$bank_mime")
assert_prior_default "$associations"
grep -Eq '^[[:space:]]+starbank-reloaded\.desktop$' <<< "$associations" ||
  fail "The package launcher is missing from the association list: $associations"

first="$scratch/First bank.SC2Bank"
second="$scratch/Second's 100% bank.sc2bank"
mixed="$scratch/Mixed.Sc2BaNk"
xml="$scratch/Ordinary.xml"
backup="$scratch/Copy.SC2Bank.bak"
for file in "$first" "$second" "$mixed" "$xml" "$backup"; do
  printf '%s\n' '<?xml version="1.0"?><Bank version="1"/>' > "$file"
  info=$(gio info --attributes=standard::content-type "$file")
  case $file in
    "$first" | "$second" | "$mixed")
      grep -Fqx "  standard::content-type: $bank_mime" <<< "$info" ||
        fail "GIO did not identify ${file##*/} as a bank."
      ;;
    *)
      if grep -Fqx "  standard::content-type: $bank_mime" <<< "$info"; then
        fail "GIO incorrectly identified ${file##*/} as a bank."
      fi
      ;;
  esac
done

probe="$scratch/record-args"
export STARBANK_ASSOCIATION_RECEIPT="$scratch/arguments"
cat > "$probe" <<'SH'
#!/bin/sh
set -eu
printf '%s\0' "$@" > "$STARBANK_ASSOCIATION_RECEIPT.pending"
mv -- "$STARBANK_ASSOCIATION_RECEIPT.pending" "$STARBANK_ASSOCIATION_RECEIPT"
SH
chmod 700 -- "$probe"
probe_launcher="$scratch/argv-fixture.desktop"
printf '[Desktop Entry]\nType=Application\nName=Bank arguments fixture\nExec=%s%s\n' \
  "$probe" "${exec_line#Exec=starbank-desktop}" > "$probe_launcher"
gio launch "$probe_launcher" "$first" "$second"
for ((attempt = 0; attempt < 50; attempt++)); do
  if [[ -f $STARBANK_ASSOCIATION_RECEIPT ]]; then break; fi
  sleep 0.1
done
printf '%s\0' "$first" "$second" > "$scratch/expected-arguments"
cmp -s -- "$STARBANK_ASSOCIATION_RECEIPT" "$scratch/expected-arguments" ||
  fail 'The desktop Exec field did not deliver the exact two file arguments.'
cmp -s -- "$default_file" "$scratch/prior-default" || fail 'The fixture default was modified.'
printf '%s\n' 'Verified private-XDG bank association, unchanged explicit default and exact desktop file arguments.'
