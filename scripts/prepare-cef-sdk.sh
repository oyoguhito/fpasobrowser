#!/usr/bin/env bash
set -euo pipefail

# Download exactly one CEF binary-distribution version for local host builds.
# This intentionally uses the publisher's checksum sidecar rather than
# accepting an unchecked archive from PATH or a package manager. The version
# string is immutable in the official CEF build archive URL.

root_dir="$(cd "$(dirname "$0")/.." && pwd)"
cef_version="154.0.33+ga03e714+chromium-154.0.8037.94"
cache_dir="${FPASOBROWSER_CEF_CACHE_DIR:-$root_dir/target/cef}"

if [[ -n "${FPASOBROWSER_CEF_PLATFORM:-}" ]]; then
  platform="$FPASOBROWSER_CEF_PLATFORM"
else
  case "$(uname -s):$(uname -m)" in
    Linux:x86_64) platform="linux64" ;;
    Linux:aarch64|Linux:arm64) platform="linuxarm64" ;;
    Darwin:arm64) platform="macosarm64" ;;
    Darwin:x86_64) platform="macosx64" ;;
    MINGW*:x86_64|MSYS*:x86_64|CYGWIN*:x86_64) platform="windows64" ;;
    *)
      echo "unsupported CEF host platform: $(uname -s) $(uname -m)" >&2
      echo "set FPASOBROWSER_CEF_PLATFORM to an official CEF archive suffix" >&2
      exit 64
      ;;
  esac
fi

archive_name="cef_binary_${cef_version}_${platform}.tar.bz2"
archive_url="https://cef-builds.spotifycdn.com/${archive_name}"
archive_path="$cache_dir/$archive_name"
sdk_root="$cache_dir/${archive_name%.tar.bz2}"
provenance_path="$cache_dir/CEF_PROVENANCE.txt"

mkdir -p "$cache_dir"

if [[ -d "$sdk_root" && -f "$provenance_path" ]] && \
  grep -Fqx "archive=${archive_name}" "$provenance_path"; then
  printf 'CEF SDK already prepared: %s\n' "$sdk_root"
  printf '%s\n' "$sdk_root" > "$cache_dir/SDK_ROOT"
  exit 0
fi

temporary_checksum="$(mktemp "$cache_dir/.${archive_name}.sha1.XXXXXX")"
temporary_root="$(mktemp -d "$cache_dir/.cef-sdk.XXXXXX")"
temporary_archive=""
remove_temporary_archive=0
cleanup() {
  [[ "$remove_temporary_archive" != "1" || -z "$temporary_archive" ]] || rm -f -- "$temporary_archive"
  rm -f -- "$temporary_checksum"
  rm -rf -- "$temporary_root"
}
trap cleanup EXIT

printf 'downloading CEF SDK checksum %s (%s)\n' "$cef_version" "$platform" >&2
# The CEF archive is several hundred MiB. GitHub-hosted runners occasionally
# receive an HTTP/2 GOAWAY from the CDN partway through it, which curl 8
# reports as exit 16 rather than one of its default retryable errors. Pin the
# transfer to HTTP/1.1 and resume the temporary download on every retry. The
# CDN may terminate a healthy transfer after only tens of MiB, so the archive
# needs enough retries to complete a large SDK as a sequence of verified-at-
# the-end ranges. The checksum below remains the authority before an SDK can
# be installed.
curl --fail --location --http1.1 \
  --retry 5 --retry-all-errors --retry-delay 2 \
  "${archive_url}.sha1" --output "$temporary_checksum"

expected_sha1="$(awk 'NF { print $1; exit }' "$temporary_checksum")"
if [[ ! "$expected_sha1" =~ ^[0-9a-fA-F]{40}$ ]]; then
  echo "CEF SDK checksum is invalid for $archive_url" >&2
  exit 1
fi

# An interrupted first build can leave a fully downloaded random temporary
# archive behind after extraction was cancelled. Reuse it only after it passes
# the newly downloaded official checksum; this avoids another multi-hundred-MB
# download while preserving the same trust boundary as a fresh build.
for candidate in "$cache_dir"/."$archive_name".*; do
  [[ "$candidate" == *.sha1.* || ! -f "$candidate" ]] && continue
  candidate_sha1="$(sha1sum "$candidate" | awk '{print $1}')"
  if [[ "$candidate_sha1" == "$expected_sha1" ]]; then
    temporary_archive="$candidate"
    printf 'reusing verified interrupted CEF archive: %s\n' "$candidate" >&2
    break
  fi
done

if [[ -z "$temporary_archive" ]]; then
  temporary_archive="$(mktemp "$cache_dir/.${archive_name}.XXXXXX")"
  remove_temporary_archive=1
  printf 'downloading CEF SDK %s (%s)\n' "$cef_version" "$platform" >&2
  curl --fail --location --http1.1 \
    --continue-at - --retry 40 --retry-all-errors --retry-delay 1 \
    "$archive_url" --output "$temporary_archive"
fi

printf 'verifying CEF SDK SHA-1...\n' >&2
actual_sha1="$(sha1sum "$temporary_archive" | awk '{print $1}')"
if [[ "$actual_sha1" != "$expected_sha1" ]]; then
  echo "CEF SDK SHA-1 verification failed for $archive_url" >&2
  exit 1
fi

printf 'extracting verified CEF SDK (this can take several minutes without progress output)...\n' >&2
tar -xjf "$temporary_archive" -C "$temporary_root"
extracted_root="$temporary_root/${archive_name%.tar.bz2}"
printf 'validating extracted CEF SDK...\n' >&2
for required in include libcef_dll Release LICENSE.txt CREDITS.html; do
  if [[ ! -e "$extracted_root/$required" ]]; then
    echo "CEF SDK is missing required path: $required" >&2
    exit 1
  fi
done
if [[ ! -d "$extracted_root/Resources" && \
      ! -d "$extracted_root/Release/Chromium Embedded Framework.framework/Resources" ]]; then
  echo "CEF SDK is missing Resources/ (including the macOS framework layout)" >&2
  exit 1
fi

# Do not replace an existing SDK until the new one is fully checked. A
# versioned SDK directory that exists without the matching provenance marker
# is treated as an interrupted/manual installation; leave it untouched so a
# developer can inspect or remove that exact path deliberately.
if [[ -e "$sdk_root" ]]; then
  # `rust-cache` can restore target/ before this script has a chance to run.
  # If a cancelled CI job left only the extracted SDK directory, preserving it
  # would make every later disposable runner fail safely at this point. Keep
  # the protective behavior for developer machines, but discard that known
  # incomplete cache entry in CI and redownload it with checksum verification.
  if [[ "${CI:-}" == "true" ]]; then
    echo "discarding unverified cached CEF SDK from CI: $sdk_root" >&2
    rm -rf -- "$sdk_root"
  else
    echo "refusing to replace unverified existing CEF SDK: $sdk_root" >&2
    exit 1
  fi
fi
if [[ -e "$sdk_root" ]]; then
  echo "refusing to replace unverified existing CEF SDK: $sdk_root" >&2
  exit 1
fi
mv "$extracted_root" "$sdk_root"
mv "$temporary_archive" "$archive_path"
cat > "$provenance_path" <<EOF
archive=${archive_name}
url=${archive_url}
sha1=${actual_sha1}
EOF
printf '%s\n' "$sdk_root" > "$cache_dir/SDK_ROOT"
printf 'prepared verified CEF SDK: %s\n' "$sdk_root"
