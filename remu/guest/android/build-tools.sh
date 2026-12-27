#!/usr/bin/env bash
#
# Build the static Android bring-up helper binaries for REMU. Runs inside the
# Debian bookworm container from guest/Dockerfile with the rust-emulator
# directory bind-mounted at /work:
#
#   docker run --rm -v "D:\codes\rust-studio\rust-emulator:/work" -w /work \
#       remu-guest-builder bash guest/android/build-tools.sh
#
# Outputs (git-ignored):
#   guest/android/artifacts/first_stage_trace
set -euo pipefail

ANDROID_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ARTIFACTS_DIR="${ANDROID_DIR}/artifacts"

mkdir -p "${ARTIFACTS_DIR}"

echo "==> building first_stage_trace"
gcc -static -O2 -Wall -Wextra -Werror \
    -o "${ARTIFACTS_DIR}/first_stage_trace" \
    "${ANDROID_DIR}/tools/first_stage_trace.c"

file "${ARTIFACTS_DIR}/first_stage_trace"
