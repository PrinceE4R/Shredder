#!/usr/bin/env sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
APP_ID="io.github.shredder_software.Shredder"

if [ "$(id -u)" -eq 0 ]; then
  PREFIX="/usr/local"
else
  PREFIX="${HOME}/.local"
fi

while [ "$#" -gt 0 ]; do
  case "$1" in
    --prefix=*)
      PREFIX="${1#*=}"
      shift
      ;;
    --prefix)
      PREFIX="$2"
      shift 2
      ;;
    -h|--help)
      echo "Usage: $0 [--prefix DIR]"
      echo "Installs SHREDDER binary, assets, desktop entry, icon, and .shred MIME type."
      echo "Defaults to ~/.local for regular users or /usr/local when run as root."
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

BIN_SRC=""
if [ -f "${SCRIPT_DIR}/shredder" ]; then
  BIN_SRC="${SCRIPT_DIR}/shredder"
elif [ -f "${SCRIPT_DIR}/../../target/release/shredder" ]; then
  BIN_SRC="${SCRIPT_DIR}/../../target/release/shredder"
else
  echo "Could not find compiled 'shredder' binary next to install.sh or in target/release/." >&2
  exit 1
fi

ASSETS_SRC=""
if [ -d "${SCRIPT_DIR}/assets" ]; then
  ASSETS_SRC="${SCRIPT_DIR}/assets"
elif [ -d "${SCRIPT_DIR}/../../assets" ]; then
  ASSETS_SRC="${SCRIPT_DIR}/../../assets"
fi

META_DIR="${SCRIPT_DIR}"
if [ ! -f "${META_DIR}/${APP_ID}.desktop" ] && [ -d "${SCRIPT_DIR}/linux" ]; then
  META_DIR="${SCRIPT_DIR}/linux"
fi

install -Dm755 "${BIN_SRC}" "${PREFIX}/bin/shredder"
if [ -n "${ASSETS_SRC}" ]; then
  rm -rf "${PREFIX}/share/shredder/assets"
  mkdir -p "${PREFIX}/share/shredder"
  cp -r "${ASSETS_SRC}" "${PREFIX}/share/shredder/assets"
fi

if [ -f "${META_DIR}/${APP_ID}.desktop" ]; then
  install -Dm644 "${META_DIR}/${APP_ID}.desktop" "${PREFIX}/share/applications/${APP_ID}.desktop"
fi
if [ -f "${META_DIR}/${APP_ID}.metainfo.xml" ]; then
  install -Dm644 "${META_DIR}/${APP_ID}.metainfo.xml" "${PREFIX}/share/metainfo/${APP_ID}.metainfo.xml"
fi
if [ -f "${META_DIR}/${APP_ID}.xml" ]; then
  install -Dm644 "${META_DIR}/${APP_ID}.xml" "${PREFIX}/share/mime/packages/${APP_ID}.xml"
fi
if [ -f "${META_DIR}/${APP_ID}.png" ]; then
  install -Dm644 "${META_DIR}/${APP_ID}.png" "${PREFIX}/share/icons/hicolor/256x256/apps/${APP_ID}.png"
fi
if [ -f "${SCRIPT_DIR}/LICENSE" ]; then
  install -Dm644 "${SCRIPT_DIR}/LICENSE" "${PREFIX}/share/licenses/shredder/LICENSE"
elif [ -f "${SCRIPT_DIR}/../../LICENSE" ]; then
  install -Dm644 "${SCRIPT_DIR}/../../LICENSE" "${PREFIX}/share/licenses/shredder/LICENSE"
fi

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "${PREFIX}/share/applications" >/dev/null 2>&1 || true
fi
if command -v update-mime-database >/dev/null 2>&1; then
  update-mime-database "${PREFIX}/share/mime" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "${PREFIX}/share/icons/hicolor" >/dev/null 2>&1 || true
fi

echo "Installed SHREDDER to ${PREFIX}/bin/shredder"
