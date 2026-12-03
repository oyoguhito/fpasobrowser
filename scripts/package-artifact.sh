#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 1 ]]; then
  echo "usage: $0 <platform-label>" >&2
  exit 64
fi

root_dir="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root_dir"

platform="$1"
version="$(awk -F '"' '$1 ~ /^version[[:space:]]*=/ { print $2; exit }' Cargo.toml)"
if [[ -z "$version" ]]; then
  echo "could not determine package version from Cargo.toml" >&2
  exit 1
fi

case "$platform" in
  windows-*) binary="target/release/fpasobrowser.exe"; host="target/cef-host/bin/fpasobrowser-cef-host.exe" ;;
  *) binary="target/release/fpasobrowser"; host="target/cef-host/bin/fpasobrowser-cef-host" ;;
esac
runtime_dir="$(dirname "$host")"
for required in "$binary" "$host" "$runtime_dir/CEF_LICENSE.txt" \
  "$runtime_dir/CEF_CREDITS.html"; do
  if [[ ! -f "$required" ]]; then
    echo "required release file is missing: $required" >&2
    exit 1
  fi
done
if [[ -f "$runtime_dir/icudtl.dat" ]]; then
  runtime_data_entry="cef/icudtl.dat"
elif [[ -f "$runtime_dir/Chromium Embedded Framework.framework/Resources/icudtl.dat" ]]; then
  runtime_data_entry="cef/Chromium Embedded Framework.framework/Resources/icudtl.dat"
else
  echo "required release file is missing: CEF icudtl.dat" >&2
  exit 1
fi

bash scripts/collect-third-party-licenses.sh

archive_name="fpasobrowser-v${version}-${platform}"
artifact_dir="$root_dir/artifacts"
staging_root="$root_dir/target/package/$archive_name"
rm -rf -- "$staging_root"
mkdir -p "$staging_root/cef"

cp "$binary" "$staging_root/"
cp -R "$runtime_dir/." "$staging_root/cef/"
cp LICENSE THIRD_PARTY_NOTICES.md Cargo.lock "$staging_root/"
cp -R target/release/THIRD_PARTY_LICENSES "$staging_root/THIRD_PARTY_LICENSES"
if [[ "$platform" == windows-* ]]; then
  cp fpasobrowser.cmd "$staging_root/"
fi

mkdir -p "$artifact_dir"
archive="$artifact_dir/${archive_name}.tar.gz"
rm -f -- "$archive"
tar -C "$(dirname "$staging_root")" -czf "$archive" "$archive_name"

# Do not pipe `tar -t` into grep -q. With pipefail enabled grep exits as soon
# as it sees the first entry, then tar receives SIGPIPE while listing the
# multi-gigabyte CEF runtime and makes a valid archive look incomplete. Read
# the short member list once, then test every required entry against it.
archive_listing="$(mktemp)"
trap 'rm -f -- "$archive_listing"' EXIT
tar -tzf "$archive" > "$archive_listing"
for entry in \
  "$archive_name/cef/$(basename "$host")" \
  "$archive_name/$runtime_data_entry" \
  "$archive_name/cef/CEF_LICENSE.txt" \
  "$archive_name/cef/CEF_CREDITS.html"; do
  grep -Fqx "$entry" "$archive_listing" || {
    echo "package verification failed: missing $entry" >&2
    exit 1
  }
done

printf 'created verified CEF release archive: %s\n' "$archive"
