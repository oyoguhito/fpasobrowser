#!/usr/bin/env bash
set -euo pipefail

# Build and run the native CEF off-screen host against a local HTML fixture.
# This is intentionally Linux-only for now; platform artifact jobs will add
# equivalent Windows/macOS coverage once the Rust sidecar protocol is wired.

if [[ "$(uname -s)" != "Linux" ]]; then
  echo "test-cef-host.sh currently supports Linux only" >&2
  exit 64
fi

root_dir="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root_dir"

bash scripts/prepare-cef-sdk.sh
cef_root="$(cat target/cef/SDK_ROOT)"
build_dir="${FPASOBROWSER_CEF_BUILD_DIR:-target/cef-host}"
runtime_dir="$build_dir/bin"
smoke_frame="$(mktemp "${TMPDIR:-/tmp}/fpasobrowser-cef-smoke.XXXXXX.bmp")"
smoke_cache="$(mktemp -d "${TMPDIR:-/tmp}/fpasobrowser-cef-cache.XXXXXX")"
cleanup() {
  rm -f -- "$smoke_frame"
  rm -rf -- "$smoke_cache"
}
trap cleanup EXIT

cmake -S engine/cef -B "$build_dir" \
  -DCEF_ROOT="$cef_root" \
  -DCMAKE_BUILD_TYPE=Release
cmake --build "$build_dir" --target fpasobrowser-cef-host --parallel 3
bash scripts/stage-cef-runtime.sh "$cef_root" "$runtime_dir"

# A local fixture makes the smoke test independent of network availability and
# verifies the complete CEF lifecycle: browser creation, document load, OSR
# paint callback and artifact write.
(
  cd "$runtime_dir"
  timeout 45 ./fpasobrowser-cef-host \
    --url "file://${root_dir}/examples/servo-test.html" \
    --width 640 \
    --height 360 \
    --cache-path "$smoke_cache" \
    --dump-bmp "$smoke_frame"
)

if [[ ! -s "$smoke_frame" ]]; then
  echo "CEF host did not produce an off-screen frame" >&2
  exit 1
fi
if [[ "$(head -c 2 "$smoke_frame")" != "BM" ]]; then
  echo "CEF host frame is not a BMP file: $smoke_frame" >&2
  exit 1
fi
# A document can load and trigger OnPaint while an incorrectly configured OSR
# compositor still returns an all-black/transparent backing buffer. The local
# fixture has an opaque white page, so it must contain substantially more than
# the few non-zero bytes a black frame with antialiased text would contain.
visible_bytes="$(tail -c +55 "$smoke_frame" | LC_ALL=C tr -d '\000' | wc -c)"
if (( visible_bytes < 100000 )); then
  echo "CEF host returned a blank or transparent paint buffer ($visible_bytes non-zero bytes)" >&2
  exit 1
fi
printf 'CEF off-screen smoke test passed: %s\n' "$smoke_frame"
