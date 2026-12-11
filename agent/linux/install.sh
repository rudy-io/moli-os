#!/bin/sh
# Installs (or updates) the Moli agent on a small Linux machine, as a system
# service. Run from the repository's root, with sudo rights:
#
#   sh agent/linux/install.sh http://<moli-server>:8790 <machine-id>
#
# The first time it makes the agent's token on the machine itself, never shown,
# and prints only its SHA-256: put it in Moli's configuration
# (`agent_sha256` of the machine). Again later: the script is updated, the
# token kept.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
url="${1:?the address of Moli, http://<server>:8790}"
id="${2:?the machine id, as in moli.toml}"

sudo install -m 755 "$here/moli-agent.sh" /usr/local/bin/moli-agent
printf 'MOLI_URL=%s\nMACHINE_ID=%s\n' "$url" "$id" | sudo tee /etc/moli-agent.conf >/dev/null
if ! sudo test -s /etc/moli-agent.token; then
  # 32 random bytes, hex: made here, kept here (root only).
  sudo sh -c 'umask 077; od -An -tx1 -N32 /dev/urandom | tr -d " \n" > /etc/moli-agent.token'
  echo "New token. Its SHA-256, for agent_sha256 in moli.toml:"
fi
sudo sh -c 'tr -d "\n" < /etc/moli-agent.token | sha256sum | cut -d" " -f1'
sudo install -m 644 "$here/moli-agent.service" /etc/systemd/system/moli-agent.service
sudo systemctl daemon-reload
sudo systemctl enable --now moli-agent.service
sudo systemctl restart moli-agent.service
echo "Running: journalctl -u moli-agent to follow it."
