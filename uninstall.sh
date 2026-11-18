#!/bin/sh
# Remove a Biblioteca instalada por install.sh (os seus dados em ~/.local/share/biblioteca-linux ficam).
rm -f "$HOME/.local/bin/biblioteca-linux" \
      "$HOME/.local/share/applications/biblioteca-linux.desktop" \
      "$HOME/.local/share/icons/hicolor/scalable/apps/biblioteca-linux.svg"
echo "Removido."
