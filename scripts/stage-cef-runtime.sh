#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 2 ]]; then
  echo "usage: $0 <cef-sdk-root> <artifact-runtime-directory>" >&2
  exit 64
fi

sdk_root="$1"
runtime_dir="$2"
for required in "$sdk_root/Release" "$sdk_root/Resources" \
  "$sdk_root/LICENSE.txt" "$sdk_root/CREDITS.html"; do
  if [[ ! -e "$required" ]]; then
    echo "CEF SDK is missing required distribution material: $required" >&2
    exit 1
  fi
done

mkdir -p "$runtime_dir"
cp -R "$sdk_root/Release/." "$runtime_dir/"
cp -R "$sdk_root/Resources/." "$runtime_dir/"
cp "$sdk_root/LICENSE.txt" "$runtime_dir/CEF_LICENSE.txt"
cp "$sdk_root/CREDITS.html" "$runtime_dir/CEF_CREDITS.html"

for required in "$runtime_dir/CEF_LICENSE.txt" "$runtime_dir/CEF_CREDITS.html"; do
  if [[ ! -s "$required" ]]; then
    echo "staged CEF redistribution material is missing: $required" >&2
    exit 1
  fi
done

printf 'staged CEF runtime and notices in %s\n' "$runtime_dir"
