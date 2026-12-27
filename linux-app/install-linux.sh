#!/usr/bin/env bash
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ARCH="$(uname -m)"
PREFIX="${HOME}/.local"
BIN_DIR="${PREFIX}/bin"
APP_DIR="${PREFIX}/share/applications"
MIME_DIR="${PREFIX}/share/mime/packages"
ICON_DIR="${PREFIX}/share/icons/hicolor/256x256/apps"

mkdir -p "${BIN_DIR}" "${APP_DIR}" "${MIME_DIR}" "${ICON_DIR}"

if [[ "${ARCH}" == "aarch64" || "${ARCH}" == "arm64" ]]; then
  TAG="arm64"
else
  TAG="x64"
fi

ENGINE=""
for c in "${SCRIPT_DIR}/asym-cli-linux-${TAG}" "${SCRIPT_DIR}/asym-cli-${TAG}" "${SCRIPT_DIR}/asym-cli"; do
  if [[ -f "$c" ]]; then ENGINE="$c"; break; fi
done

SO=""
for c in "${SCRIPT_DIR}/libnative29-linux-${TAG}.so" "${SCRIPT_DIR}/libnative29-${TAG}.so" "${SCRIPT_DIR}/libnative29.so"; do
  if [[ -f "$c" ]]; then SO="$c"; break; fi
done

if [[ -z "${ENGINE}" || -z "${SO}" ]]; then
  echo "ERROR: asym-cli or libnative29.so not found in ${SCRIPT_DIR}" >&2
  exit 1
fi

install -m 755 "${ENGINE}" "${BIN_DIR}/asym-cli"
install -m 755 "${SO}" "${BIN_DIR}/libnative29.so"
install -m 755 "${SCRIPT_DIR}/asym_gui.py" "${BIN_DIR}/asym"

if [[ -f "${SCRIPT_DIR}/asym-icon-256.png" ]]; then
  cp "${SCRIPT_DIR}/asym-icon-256.png" "${ICON_DIR}/asym.png"
fi

cat > "${APP_DIR}/asym.desktop" <<EOF
[Desktop Entry]
Name=Asym Archiver
Comment=Independent lossless compression engine (.ayz) & multi-format archiver
Exec=${BIN_DIR}/asym %f
Icon=asym
Terminal=false
Type=Application
Categories=Utility;Archiving;Compression;
MimeType=application/x-asym-archive;application/zip;application/x-tar;application/gzip;
EOF

cat > "${MIME_DIR}/asym-ayz.xml" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">
  <mime-type type="application/x-asym-archive">
    <comment>Asym Archive</comment>
    <glob pattern="*.ayz"/>
    <glob pattern="*.asyc"/>
  </mime-type>
</mime-info>
EOF

command -v update-mime-database >/dev/null 2>&1 && update-mime-database "${PREFIX}/share/mime" || true
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "${APP_DIR}" || true

echo "Asym Archiver installed! Run 'asym' (desktop app) or 'asym-cli' (CLI engine)."
