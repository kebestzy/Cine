#!/usr/bin/env bash
# Compile the shared UI into BUILD_DIR without writing generated .ui into src/.
# Caller exports CINE_RESOURCE_FILE to this cine.gresource (cygpath -aw on Windows).
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
BUILD_DIR=${1:?usage: compile-resources.sh BUILD_DIR}
mkdir -p "$BUILD_DIR/ui"
BUILD_DIR=$(cd "$BUILD_DIR" && pwd)
blueprint-compiler batch-compile "$BUILD_DIR/ui" "$ROOT/src" "$ROOT"/src/*.blp
python "$ROOT/build-aux/rust/adapt-options.py" "$BUILD_DIR/ui/options.ui"
# The second source dir also resolves ../data/icons entries in the manifest.
glib-compile-resources \
    --sourcedir="$BUILD_DIR/ui" --sourcedir="$ROOT/src" \
    --target="$BUILD_DIR/cine.gresource" "$ROOT/src/cine.gresource.xml"
test -s "$BUILD_DIR/cine.gresource"
