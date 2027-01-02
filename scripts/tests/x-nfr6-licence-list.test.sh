#!/usr/bin/env bash
# The licence screen of the settings has every work that a package has of others, whose it is, and its whole
# licence, and names no work that is in none (licence_list_test.py, and the tests beside the list's own code).
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
if command -v uv >/dev/null 2>&1; then
    run() { uv run --no-project "$@"; }
else
    run() { python3 "$@"; }
fi
run apps/settings/common/licences/tests/listing_test.py
run scripts/tests/licence_list_test.py
