#!/bin/sh
# The one check: format, lint and types, tests, installer. CI runs this too.
set -eu
cd "$(dirname "$0")/.."
cargo fmt --all --check
cargo clippy --quiet --locked --all-targets -- -D warnings
cargo test --quiet --locked --no-fail-fast
sh -n install.sh
sh scripts/test-install.sh
if command -v shellcheck >/dev/null; then shellcheck install.sh scripts/*.sh; fi
echo "All checks passed."
