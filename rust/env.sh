#!/usr/bin/env bash
# Source từ gốc kho hoặc bất kỳ thư mục nào: source rust/env.sh
_rust_repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export CARGO_HOME="$_rust_repo/rust/.cargo"
export CARGO_TARGET_DIR="$_rust_repo/rust/target"
export CARGO_BUILD_JOBS=4
export XDG_CACHE_HOME="$_rust_repo/rust/.cache"
export TMPDIR="$_rust_repo/rust/.tmp"
mkdir -p "$TMPDIR"
export PYTHONDONTWRITEBYTECODE=1
if [ -x "$_rust_repo/.venv/bin/python" ]; then
    export PYO3_PYTHON="$_rust_repo/.venv/bin/python"
    export PATH="$_rust_repo/.venv/bin:$PATH"
elif [ -n "${VIRTUAL_ENV:-}" ] && [ -x "$VIRTUAL_ENV/bin/python" ]; then
    export PYO3_PYTHON="$VIRTUAL_ENV/bin/python"
    export PATH="$VIRTUAL_ENV/bin:$PATH"
elif [ -z "${PYO3_PYTHON:-}" ] || [ ! -x "${PYO3_PYTHON:-}" ]; then
    export PYO3_PYTHON="$(command -v python3 || command -v python || true)"
fi
if [ -z "${PYTHON:-}" ] || [ ! -x "${PYTHON:-}" ]; then
    export PYTHON="$PYO3_PYTHON"
fi
export PYTHONPATH="$_rust_repo${PYTHONPATH:+:$PYTHONPATH}"
# Máy có toolchain đầy đủ có thể dùng PATH hiện tại; bản cục bộ là tuỳ chọn.
if [ -x "$_rust_repo/rust/.tools/toolchain/bin/rustc" ]; then
    export PATH="$_rust_repo/rust/.tools/toolchain/bin:$PATH"
    export RUSTC="$_rust_repo/rust/.tools/toolchain/bin/rustc"
    export RUSTDOC="$_rust_repo/rust/.tools/toolchain/bin/rustdoc"
fi
# Python uv có thể lưu LIBDIR lúc dựng khác nơi cài thực tế.
if [ -n "${PYO3_PYTHON:-}" ] && [ -x "$PYO3_PYTHON" ]; then
    _rust_py_lib="$("$PYO3_PYTHON" -c 'import pathlib, sys; print(pathlib.Path(sys.executable).resolve().parent.parent / "lib")')"
    if [ -d "$_rust_py_lib" ]; then
        export LIBRARY_PATH="$_rust_py_lib${LIBRARY_PATH:+:$LIBRARY_PATH}"
        export LD_LIBRARY_PATH="$_rust_py_lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    fi
fi
unset _rust_repo _rust_py_lib
