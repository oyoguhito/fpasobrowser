#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 2 ]]; then
  echo "usage: $0 <cef-sdk-root> <artifact-runtime-directory>" >&2
  exit 64
fi

sdk_root="$1"
runtime_dir="$2"
for required in "$sdk_root/Release" "$sdk_root/LICENSE.txt" "$sdk_root/CREDITS.html"; do
  if [[ ! -e "$required" ]]; then
    echo "CEF SDK is missing required distribution material: $required" >&2
    exit 1
  fi
done

# Linux and Windows distributions place resources at the SDK root. CEF's
# macOS distribution instead places them inside the copied framework. Keep
# that framework intact; CEF resolves its framework resources from there.
root_resources="$sdk_root/Resources"
framework_resources="$sdk_root/Release/Chromium Embedded Framework.framework/Resources"
if [[ ! -d "$root_resources" && ! -d "$framework_resources" ]]; then
  echo "CEF SDK is missing resources in both root and macOS framework layouts" >&2
  exit 1
fi

mkdir -p "$runtime_dir"
cp -R "$sdk_root/Release/." "$runtime_dir/"
if [[ -d "$root_resources" ]]; then
  cp -R "$root_resources/." "$runtime_dir/"
fi
cp "$sdk_root/LICENSE.txt" "$runtime_dir/CEF_LICENSE.txt"
cp "$sdk_root/CREDITS.html" "$runtime_dir/CEF_CREDITS.html"

for required in "$runtime_dir/CEF_LICENSE.txt" "$runtime_dir/CEF_CREDITS.html"; do
  if [[ ! -s "$required" ]]; then
    echo "staged CEF redistribution material is missing: $required" >&2
    exit 1
  fi
done
if [[ ! -f "$runtime_dir/icudtl.dat" && \
      ! -f "$runtime_dir/Chromium Embedded Framework.framework/Resources/icudtl.dat" ]]; then
  echo "staged CEF runtime is missing icudtl.dat" >&2
  exit 1
fi

printf 'staged CEF runtime and notices in %s\n' "$runtime_dir"
