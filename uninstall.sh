#!/bin/sh
# Remove o JWLNX instalada por install.sh (os seus dados em ~/.local/share/biblioteca-linux ficam).
rm -f "$HOME/.local/bin/jwlnx" \
      "$HOME/.local/share/applications/jwlnx.desktop" \
      "$HOME/.local/share/icons/hicolor/scalable/apps/jwlnx.svg"
echo "Removido."
