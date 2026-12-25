#!/bin/sh

set -eu

mkdir -p /runtime

IMAGE_CADDYFILE=/etc/caddy/Caddyfile
RUNTIME_CADDYFILE=/runtime/Caddyfile

# Only seed the default Caddyfile when no runtime Caddyfile exists yet.
# Once core manages /runtime/Caddyfile (e.g. custom domain + TLS block),
# never overwrite it across container upgrades unless an operator explicitly
# deletes /runtime/Caddyfile or sets CADDYFILE_FORCE_RESET=1.
if [ "${CADDYFILE_FORCE_RESET:-0}" = "1" ] || [ ! -s "$RUNTIME_CADDYFILE" ]; then
  cp "$IMAGE_CADDYFILE" "$RUNTIME_CADDYFILE"
fi

exec caddy run --config "$RUNTIME_CADDYFILE" --adapter caddyfile
