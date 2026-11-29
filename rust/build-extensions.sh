#!/usr/bin/env bash
# Sau gate (embedding tests), dựng bản phân phối không phụ thuộc libpython cụ thể.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/env.sh"
for crate in kieu-chat-rs loi-openai-rs; do
    PYO3_BUILD_EXTENSION_MODULE=1 rust-anything build "$(dirname "${BASH_SOURCE[0]}")/$crate"
done
