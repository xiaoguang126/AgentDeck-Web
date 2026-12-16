#!/usr/bin/env bash
# Refresh the GitHub App installation token every 45 minutes.
# Requires ~/.local/bin/gh-app-token (prints a fresh installation token).
set -euo pipefail

TOKEN="$("$HOME/.local/bin/gh-app-token")"
[ -n "$TOKEN" ] || { echo "gh-app-token returned empty" >&2; exit 1; }

TOKEN_FILE="$HOME/.config/github-apps/installation-token"
mkdir -p "$(dirname "$TOKEN_FILE")"
umask 077
tmp="$(mktemp)"
printf '%s' "$TOKEN" > "$tmp"
mv "$tmp" "$TOKEN_FILE"
chmod 600 "$TOKEN_FILE"

# Update project .env files and touch WORKFLOW.md so the engine reloads the token.
for wf in "$HOME"/*/WORKFLOW.md; do
  [ -f "$wf" ] || continue
  dir="$(dirname "$wf")"
  env_file="$dir/.env"
  touch "$env_file"
  for key in AGENTDECK_GITHUB_TOKEN AGENTDECK_TRACKER_API_KEY; do
    if grep -q "^${key}=" "$env_file" 2>/dev/null; then
      sed -i "s|^${key}=.*|${key}=${TOKEN}|" "$env_file"
    else
      echo "${key}=${TOKEN}" >> "$env_file"
    fi
  done
  chmod 600 "$env_file"
  touch "$wf"
done
