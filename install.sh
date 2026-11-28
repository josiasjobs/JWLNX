#!/bin/sh
# Instala a Biblioteca só para o usuário atual (sem sudo).
set -e
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --release
BIN="$HOME/.local/bin"
APPS="$HOME/.local/share/applications"
ICONS="$HOME/.local/share/icons/hicolor/scalable/apps"
mkdir -p "$BIN" "$APPS" "$ICONS"
install -m 755 target/release/jwlnx "$BIN/jwlnx"
install -m 644 assets/jwlnx.svg "$ICONS/jwlnx.svg"
sed "s|^Exec=.*|Exec=$BIN/jwlnx|" assets/jwlnx.desktop > "$APPS/jwlnx.desktop"
chmod 644 "$APPS/jwlnx.desktop"
update-desktop-database "$APPS" 2>/dev/null || true
gtk-update-icon-cache -q "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
echo "Instalado: $BIN/jwlnx (procure \"JWLNX\" no menu de aplicativos)"
