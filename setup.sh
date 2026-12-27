#!/bin/sh
# Sensr Linux & macOS Installer
# Usage: curl -fsSL https://raw.githubusercontent.com/Hryzleff/sensr/main/setup.sh | sh

set -eu

REPO="Hryzleff/sensr"
API_URL="https://api.github.com/repos/$REPO/releases/latest"
UA="Sensr-Setup/1.5"
INSTALL_DIR="$HOME/.local/bin"

require_cmd() {
    if ! command -v "$1" >/dev/null 2>&1; then
        echo "Error: required command '$1' was not found in PATH." >&2
        exit 1
    fi
}

require_cmd curl
require_cmd tar
require_cmd awk
require_cmd sed
require_cmd mktemp

OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS:$ARCH" in
    Linux:x86_64|Linux:amd64)
        ASSET="sensr-linux-x64.tar.gz"
        ;;
    Darwin:arm64|Darwin:aarch64)
        ASSET="sensr-macos-arm64.tar.gz"
        ;;
    *)
        echo "Error: no prebuilt Sensr binary for $OS ($ARCH)." >&2
        echo "Build from source instead: https://github.com/$REPO#build-from-source" >&2
        exit 1
        ;;
esac

TMP_DIR="$(mktemp -d 2>/dev/null || mktemp -d -t sensr-setup)"
STAGED_BIN=""
cleanup() {
    if [ -n "$STAGED_BIN" ] && [ -e "$STAGED_BIN" ]; then
        rm -f "$STAGED_BIN"
    fi
    rm -rf "$TMP_DIR"
}
trap cleanup EXIT INT TERM

CURL_TLS="--proto =https --tlsv1.2 --connect-timeout 15 --max-time 120"

echo ""
echo "Sensr Installer ($OS $ARCH)"
echo "---------------------------"

echo "[1/4] Fetching latest release metadata..."
# shellcheck disable=SC2086
curl -fsSL $CURL_TLS -H "User-Agent: $UA" -H "Accept: application/vnd.github+json" \
    -o "$TMP_DIR/release.json" "$API_URL"

TAG="$(tr ',' '\n' < "$TMP_DIR/release.json" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)"
case "$TAG" in
    v[0-9A-Za-z._-]*)
        if printf '%s' "$TAG" | grep -q '[^0-9A-Za-z._-]'; then
            echo "Error: unexpected characters in release tag '$TAG'." >&2
            exit 1
        fi
        ;;
    *)
        echo "Error: could not determine valid latest release tag from $API_URL." >&2
        exit 1
        ;;
esac

BASE_DL="https://github.com/$REPO/releases/download/$TAG"

echo "[2/4] Downloading $ASSET ($TAG) and SHA256SUMS.txt..."
# shellcheck disable=SC2086
curl -fsSL $CURL_TLS -H "User-Agent: $UA" -o "$TMP_DIR/$ASSET" "$BASE_DL/$ASSET"
# shellcheck disable=SC2086
curl -fsSL $CURL_TLS -H "User-Agent: $UA" -o "$TMP_DIR/SHA256SUMS.txt" "$BASE_DL/SHA256SUMS.txt"

echo "[3/4] Verifying SHA-256 checksum..."
EXPECTED="$(tr -d '\r' < "$TMP_DIR/SHA256SUMS.txt" | awk -v f="$ASSET" '{ name=$2; sub(/^\*/, "", name); if (name == f) { print tolower($1); exit } }')"
if [ -z "$EXPECTED" ] || [ "${#EXPECTED}" -ne 64 ]; then
    echo "Error: no valid SHA-256 entry for $ASSET found in SHA256SUMS.txt." >&2
    exit 1
fi

if command -v sha256sum >/dev/null 2>&1; then
    ACTUAL="$(sha256sum "$TMP_DIR/$ASSET" | awk '{print tolower($1)}')"
elif command -v shasum >/dev/null 2>&1; then
    ACTUAL="$(shasum -a 256 "$TMP_DIR/$ASSET" | awk '{print tolower($1)}')"
else
    echo "Error: neither sha256sum nor shasum found; refusing unverified install." >&2
    exit 1
fi

if [ "$ACTUAL" != "$EXPECTED" ]; then
    echo "Error: SHA-256 checksum mismatch for $ASSET!" >&2
    echo "  Expected: $EXPECTED" >&2
    echo "  Actual:   $ACTUAL" >&2
    exit 1
fi
echo "      Verified: $ACTUAL"

echo "[4/4] Installing to $INSTALL_DIR/sensr..."
mkdir -p "$TMP_DIR/extract" "$INSTALL_DIR"
tar --no-same-owner -xzf "$TMP_DIR/$ASSET" -C "$TMP_DIR/extract" sensr

if [ ! -f "$TMP_DIR/extract/sensr" ] || [ -L "$TMP_DIR/extract/sensr" ]; then
    echo "Error: archive $ASSET did not contain a regular 'sensr' binary at root." >&2
    exit 1
fi

STAGED_BIN="$(mktemp "$INSTALL_DIR/.sensr.XXXXXX")"
cp "$TMP_DIR/extract/sensr" "$STAGED_BIN"
chmod 755 "$STAGED_BIN"
mv -f "$STAGED_BIN" "$INSTALL_DIR/sensr"
STAGED_BIN=""

echo ""
echo "Sensr $TAG installed to $INSTALL_DIR/sensr"

case ":$PATH:" in
    *":$INSTALL_DIR:"*)
        echo "  Run now:       sensr"
        echo "  Auto-start:    sensr --install-autostart"
        ;;
    *)
        echo "  Note: $INSTALL_DIR is not in your PATH."
        echo "  Add to shell:  export PATH=\"\$HOME/.local/bin:\$PATH\""
        echo "  Run now:       $INSTALL_DIR/sensr"
        echo "  Auto-start:    $INSTALL_DIR/sensr --install-autostart"
        ;;
esac
echo "  Local UI:      http://127.0.0.1:3845"
echo ""
