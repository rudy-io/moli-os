#!/bin/sh
# Moli au mur : fait d'un Raspberry Pi (Raspberry Pi OS Lite 64 bits) un écran qui montre
# Moli seul, en plein écran, au tactile, et qui baisse sa luminosité la nuit.
#
#   sh install.sh http://moli.local:8790
#
# À lancer une fois, par l'utilisateur qui ouvrira la session (pas root), sudo disponible.
# Le relancer met à jour l'installation : l'adresse donnée remplace l'ancienne, les autres
# réglages de /etc/moli-mur.conf sont gardés.
set -eu

url="${1:-}"
case "$url" in
  http://*|https://*) ;;
  *) echo "usage : sh install.sh <adresse de Moli>, par exemple http://moli.local:8790" >&2; exit 2 ;;
esac
if [ "$(id -u)" -eq 0 ]; then
  echo "À lancer par l'utilisateur de l'écran, pas par root." >&2
  exit 2
fi
me="$(id -un)"
here="$(cd "$(dirname "$0")" && pwd)"

echo "== Paquets"
sudo apt-get update
sudo apt-get install -y labwc wlr-randr ddcutil curl python3 python3-cryptography fonts-noto-color-emoji
if apt-cache show chromium >/dev/null 2>&1; then browser=chromium; else browser=chromium-browser; fi
sudo apt-get install -y "$browser"

echo "== Réglages (/etc/moli-mur.conf)"
if [ -f /etc/moli-mur.conf ]; then
  sudo sed -i "s|^MOLI_URL=.*|MOLI_URL=$url|; s|^BROWSER=.*|BROWSER=$browser|" /etc/moli-mur.conf
else
  sed "s|^MOLI_URL=.*|MOLI_URL=$url|; s|^BROWSER=.*|BROWSER=$browser|" "$here/moli-mur.conf.example" |
    sudo tee /etc/moli-mur.conf >/dev/null
fi

echo "== Navigateur : ni traduction, ni mots de passe, ni compte (règles imposées)"
sudo mkdir -p /etc/chromium/policies/managed
# The page (Moli, on the network) may read this machine's photos (127.0.0.1).
origin=$(printf '%s' "$url" | grep -oE '^https?://[^/?#]+' || true)
printf '%s\n' '{' \
  "  \"LocalNetworkAccessAllowedForUrls\": [\"$origin\"]," \
  '  "TranslateEnabled": false,' \
  '  "PasswordManagerEnabled": false,' \
  '  "AutofillAddressEnabled": false,' \
  '  "BrowserSignin": 0,' \
  '  "DefaultBrowserSettingEnabled": false,' \
  '  "MetricsReportingEnabled": false' \
  '}' | sudo tee /etc/chromium/policies/managed/moli-mur.json >/dev/null

echo "== Programmes"
sudo install -m 0755 "$here/moli-mur-session" /usr/local/bin/moli-mur-session
sudo install -m 0755 "$here/moli-mur-light" /usr/local/bin/moli-mur-light

echo "== Luminosité par l'écran (DDC/CI), chaque minute"
sudo install -m 0644 "$here/moli-mur-light.service" /etc/systemd/system/moli-mur-light.service
sudo install -m 0644 "$here/moli-mur-light.timer" /etc/systemd/system/moli-mur-light.timer
if command -v raspi-config >/dev/null 2>&1; then sudo raspi-config nonint do_i2c 0; fi
sudo systemctl daemon-reload
sudo systemctl enable --now moli-mur-light.timer

echo "== Veille quand personne n'est dans la pièce (si PRESENCE_SENSOR est réglé)"
sudo install -m 0755 "$here/moli-mur-veille" /usr/local/bin/moli-mur-veille
sudo install -m 0644 "$here/moli-mur-veille.service" /etc/systemd/system/moli-mur-veille.service
sudo systemctl daemon-reload
sudo systemctl enable --now moli-mur-veille.service

echo "== Photos de famille du tableau de bord (si PHOTOS_URL est réglé)"
sudo install -m 0755 "$here/moli-mur-photos" /usr/local/bin/moli-mur-photos
sudo install -m 0644 "$here/moli-mur-photos.service" /etc/systemd/system/moli-mur-photos.service
sudo systemctl daemon-reload
sudo systemctl enable --now moli-mur-photos.service
echo "   Clé publique de cet écran, à ajouter aux clés du service photos :"
sudo /usr/local/bin/moli-mur-photos --cle

echo "== Wi-Fi sans économie d'énergie (sinon l'écran rame au réveil)"
if [ -d /etc/NetworkManager/conf.d ]; then
  printf '[connection]\nwifi.powersave = 2\n' | sudo tee /etc/NetworkManager/conf.d/moli-mur-wifi.conf >/dev/null
fi

echo "== Session : connexion automatique sur la console, puis labwc et le navigateur"
if command -v raspi-config >/dev/null 2>&1; then sudo raspi-config nonint do_boot_behaviour B2; fi
mkdir -p "$HOME/.config/labwc"
printf '/usr/local/bin/moli-mur-session &\n' >"$HOME/.config/labwc/autostart"
profile="$HOME/.bash_profile"
if ! grep -q 'moli-mur' "$profile" 2>/dev/null; then
  cat >>"$profile" <<'EOF'

# moli-mur : l'écran démarre sur la première console seulement (une session SSH reste normale).
if [ -z "${WAYLAND_DISPLAY:-}" ] && [ "$(tty)" = /dev/tty1 ]; then
  exec labwc
fi
EOF
fi

echo
echo "Installé pour $me. Redémarrer : sudo reboot"
echo "Réglages : sudo nano /etc/moli-mur.conf (pris en compte au prochain démarrage)."
