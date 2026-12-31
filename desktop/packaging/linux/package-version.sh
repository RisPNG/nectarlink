# SPDX-License-Identifier: GPL-3.0-or-later
# Additional permission: LICENSES/APP-STORE-EXCEPTION.md
# shellcheck shell=bash
# The asset names keep the release version. Package managers and the app use the distribution build as well.
VERSION="${VERSION:-$(awk -F'"' '/^version[[:space:]]*=[[:space:]]*"/ { print $2; exit }' "${REPO_ROOT}/Cargo.toml")}"
if [[ -z "${VERSION}" ]]; then
    echo "error: could not determine version from ${REPO_ROOT}/Cargo.toml" >&2
    exit 1
fi
BUILD="$(sed -n 's/^build=//p' "${REPO_ROOT}/distribution.properties")"
DISPLAY_VERSION="$VERSION"
if [[ "$BUILD" -gt 0 ]]; then
    DISPLAY_VERSION+="+build.$BUILD"
fi
# apt and dnf order a nightly before its release.
# shellcheck disable=SC2034  # Sourced by the package builders.
readonly PKG_VERSION="${DISPLAY_VERSION/-/\~}"

# Building from the default location lets Cargo pick up changes to the distribution settings.
build_desktop() {
    if [[ -z "${BIN_PATH:-}" ]]; then
        BIN_PATH="${REPO_ROOT}/target/release/nectarlink-desktop"
        if [[ "$BUILD" -gt 0 || ! -f "$BIN_PATH" ]]; then
            (cd "${REPO_ROOT}" && cargo build --locked --release -p nectarlink-desktop -p nectarlink-mcp "$@")
        fi
    fi
    if [[ "$BUILD" -gt 0 && "$("$BIN_PATH" --version)" != "nectarlink-desktop $DISPLAY_VERSION" ]]; then
        echo "error: $BIN_PATH does not report $DISPLAY_VERSION" >&2
        exit 1
    fi
}
