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
  ENGINE="${SCRIPT_DIR}/asym-cli-linux-arm64"
  SO="${SCRIPT_DIR}/libnative29-arm64.so"
else
  ENGINE="${SCRIPT_DIR}/asym-cli-linux-x64"
  SO="${SCRIPT_DIR}/libnative29-x64.so"
fi

if [[ ! -f "${ENGINE}" ]]; then ENGINE="${SCRIPT_DIR}/asym-cli"; fi
if [[ ! -f "${SO}" ]]; then SO="${SCRIPT_DIR}/libnative29.so"; fi

install -m 755 "${ENGINE}" "${BIN_DIR}/asym-cli"
install -m 755 "${SO}" "${BIN_DIR}/libnative29.so"
install -m 755 "${SCRIPT_DIR}/asym_gui.py" "${BIN_DIR}/asym"

if [[ -f "${SCRIPT_DIR}/asym-icon-256.png" ]]; then
  cp "${SCRIPT_DIR}/asym-icon-256.png" "${ICON_DIR}/asym.png"
fi

cat > "${APP_DIR}/asym.desktop" <<EOF
[Desktop Entry]
Name=Asym Arşivleyici
Comment=Yüksek hızlı kayıpsız arşiv yöneticisi (.ayz, .zip, .tar.gz)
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

echo "Asym kuruldu! Komut satırından 'asym' (arayüz) veya 'asym-cli' (motor) olarak çalıştırabilirsiniz."
