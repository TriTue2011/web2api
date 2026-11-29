#!/usr/bin/env bash
# Chạy SAU gate để dựng artifact ABI3 không liên kết libpython cụ thể.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/env.sh"
PYO3_BUILD_EXTENSION_MODULE=1 CARGO_BUILD_JOBS=4 rust-anything build "$(dirname "${BASH_SOURCE[0]}")/module-ai-rs"
