#!/usr/bin/env bash
set -euo pipefail

# Downloads and extracts prebuilt PDFium (BSD-3-Clause, permissive deps) from
# bblanchon/pdfium-binaries chromium/8193 into vendor/pdfium/.
#
# Usage:
#   ./scripts/fetch-pdfium.sh                  # Auto-detect host OS/arch
#   ./scripts/fetch-pdfium.sh mac-arm64        # Explicit target
#   ./scripts/fetch-pdfium.sh mac-x64
#   ./scripts/fetch-pdfium.sh linux-x64
#   ./scripts/fetch-pdfium.sh linux-arm64
#   ./scripts/fetch-pdfium.sh win-x64

PDFIUM_TAG="chromium/8193"
PDFIUM_TAG_ENCODED="chromium%2F8193"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
DEST_DIR="${YEJIAN_PDFIUM_DEST:-${REPO_ROOT}/vendor/pdfium}"

detect_target() {
  local os arch
  os="$(uname -s)"
  arch="$(uname -m)"
  case "${os}:${arch}" in
    Darwin:arm64)  echo "mac-arm64" ;;
    Darwin:x86_64) echo "mac-x64" ;;
    Linux:x86_64)  echo "linux-x64" ;;
    Linux:aarch64|Linux:arm64) echo "linux-arm64" ;;
    MINGW*:x86_64|MSYS*:x86_64|CYGWIN*:x86_64) echo "win-x64" ;;
    *)
      echo "Unsupported platform: ${os}/${arch}" >&2
      echo "Pass an explicit target: mac-arm64 | mac-x64 | linux-x64 | linux-arm64 | win-x64" >&2
      exit 1
      ;;
  esac
}

TARGET="${1:-$(detect_target)}"

case "${TARGET}" in
  mac-arm64)   ASSET="pdfium-mac-arm64.tgz";   LIB_REL="lib/libpdfium.dylib"; LIB_NAME="libpdfium.dylib" ;;
  mac-x64)     ASSET="pdfium-mac-x64.tgz";     LIB_REL="lib/libpdfium.dylib"; LIB_NAME="libpdfium.dylib" ;;
  mac-univ)    ASSET="pdfium-mac-univ.tgz";    LIB_REL="lib/libpdfium.dylib"; LIB_NAME="libpdfium.dylib" ;;
  linux-x64)   ASSET="pdfium-linux-x64.tgz";   LIB_REL="lib/libpdfium.so";    LIB_NAME="libpdfium.so" ;;
  linux-arm64) ASSET="pdfium-linux-arm64.tgz"; LIB_REL="lib/libpdfium.so";    LIB_NAME="libpdfium.so" ;;
  win-x64)     ASSET="pdfium-win-x64.tgz";     LIB_REL="bin/pdfium.dll";      LIB_NAME="pdfium.dll" ;;
  win-arm64)   ASSET="pdfium-win-arm64.tgz";   LIB_REL="bin/pdfium.dll";      LIB_NAME="pdfium.dll" ;;
  *)
    echo "Unknown target '${TARGET}'. Supported: mac-arm64, mac-x64, mac-univ, linux-x64, linux-arm64, win-x64, win-arm64" >&2
    exit 1
    ;;
esac

URL="https://github.com/bblanchon/pdfium-binaries/releases/download/${PDFIUM_TAG_ENCODED}/${ASSET}"

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "${TMP_DIR}"' EXIT

ARCHIVE="${TMP_DIR}/${ASSET}"
echo "[yejian] Downloading PDFium ${PDFIUM_TAG} (${TARGET}) from ${URL}"
curl -fL --retry 3 --retry-delay 2 -o "${ARCHIVE}" "${URL}"

if [[ ! -s "${ARCHIVE}" ]]; then
  echo "[yejian] Downloaded archive is empty: ${ARCHIVE}" >&2
  exit 1
fi
if [[ -n "${YEJIAN_PDFIUM_ARCHIVE_SHA256:-}" ]]; then
  if command -v shasum >/dev/null 2>&1; then
    printf '%s  %s\n' "${YEJIAN_PDFIUM_ARCHIVE_SHA256}" "${ARCHIVE}" | shasum -a 256 -c -
  else
    printf '%s  %s\n' "${YEJIAN_PDFIUM_ARCHIVE_SHA256}" "${ARCHIVE}" | sha256sum -c -
  fi
fi

echo "[yejian] Extracting ${ASSET}..."
mkdir -p "${TMP_DIR}/extract"
tar -xzf "${ARCHIVE}" -C "${TMP_DIR}/extract"

if [[ ! -f "${TMP_DIR}/extract/${LIB_REL}" ]]; then
  echo "[yejian] Expected library '${LIB_REL}' not found inside archive" >&2
  exit 1
fi

mkdir -p "${DEST_DIR}"
cp -f "${TMP_DIR}/extract/${LIB_REL}" "${DEST_DIR}/${LIB_NAME}"
[[ -f "${TMP_DIR}/extract/LICENSE" ]] && cp -f "${TMP_DIR}/extract/LICENSE" "${DEST_DIR}/LICENSE"
[[ -f "${TMP_DIR}/extract/VERSION" ]] && cp -f "${TMP_DIR}/extract/VERSION" "${DEST_DIR}/VERSION"
if [[ -d "${TMP_DIR}/extract/licenses" ]]; then
  rm -rf "${DEST_DIR}/licenses"
  cp -R "${TMP_DIR}/extract/licenses" "${DEST_DIR}/licenses"
fi

# Verify binary size & checksum
if command -v shasum >/dev/null 2>&1; then
  SHA="$(shasum -a 256 "${DEST_DIR}/${LIB_NAME}" | awk '{print $1}')"
elif command -v sha256sum >/dev/null 2>&1; then
  SHA="$(sha256sum "${DEST_DIR}/${LIB_NAME}" | awk '{print $1}')"
else
  SHA="(sha256 tool unavailable)"
fi

SIZE_BYTES="$(wc -c < "${DEST_DIR}/${LIB_NAME}" | tr -d ' ')"
if [[ "${SIZE_BYTES}" -lt 1000000 ]]; then
  echo "[yejian] Sanity check failed: ${DEST_DIR}/${LIB_NAME} is unexpectedly small (${SIZE_BYTES} bytes)" >&2
  exit 1
fi

echo "[yejian] Installed ${DEST_DIR}/${LIB_NAME} (${SIZE_BYTES} bytes)"
echo "[yejian] SHA-256: ${SHA}"
if [[ -f "${DEST_DIR}/VERSION" ]]; then
  echo "[yejian] VERSION:"
  cat "${DEST_DIR}/VERSION"
fi
