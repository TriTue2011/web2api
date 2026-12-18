#!/usr/bin/env bash
# Sau gate (embedding tests), dựng bản phân phối không phụ thuộc libpython cụ thể.
set -euo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/env.sh"
for crate in kieu-chat-rs loi-openai-rs chuan-hoa-chat-rs chon-model-rs chuyen-tiep-thuan-rs thiet-bi-thuan-rs; do
    PYO3_BUILD_EXTENSION_MODULE=1 rust-anything build "$(dirname "${BASH_SOURCE[0]}")/$crate"
    so="$(find "$(dirname "${BASH_SOURCE[0]}")/$crate/python" -name '_native*.so' -print -quit)"
    if [ -n "$so" ] && readelf -d "$so" | grep -q 'NEEDED.*libpython'; then
        echo "Extension còn phụ thuộc libpython: $crate" >&2
        exit 1
    fi
done
