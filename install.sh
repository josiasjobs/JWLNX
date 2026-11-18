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
install -m 755 target/release/biblioteca-linux "$BIN/biblioteca-linux"
install -m 644 assets/biblioteca-linux.svg "$ICONS/biblioteca-linux.svg"
sed "s|^Exec=.*|Exec=$BIN/biblioteca-linux|" assets/biblioteca-linux.desktop > "$APPS/biblioteca-linux.desktop"
chmod 644 "$APPS/biblioteca-linux.desktop"
update-desktop-database "$APPS" 2>/dev/null || true
gtk-update-icon-cache -q "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
echo "Instalado: $BIN/biblioteca-linux (procure \"Biblioteca\" no menu de aplicativos)"
