#!/usr/bin/env bash
# Copyright © The Daybrite Project
# SPDX-License-Identifier: MPL-2.0
# Required working-tree gate before reporting work ready to commit or push.
# Run applicable backend Clippy checks separately (or use the full lint.sh matrix).
set -euo pipefail
cd "$(dirname "$0")/../.."

python3 -B scripts/ci/check-cargo-configs.py
python3 -B scripts/ci/test-cargo-configs.py
python3 -B scripts/ci/check-crate-names.py
python3 -B scripts/ci/test-crate-names.py
bash scripts/ci/check-matrices.sh
python3 -B scripts/ci/conformance-coverage.py --require kinds,pieces
python3 -B scripts/ci/check-platform-runtimes.py
python3 -B scripts/ci/test-readiness.py
cargo fmt --all -- --check
bash scripts/ci/host-clippy.sh
bash scripts/ci/check-website-source.sh
