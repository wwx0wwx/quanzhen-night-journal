#!/bin/sh
set -eu

# Ensure mounted writable directories belong to the non-root runtime user.
for dir in /app/data /app/hugo/content /app/hugo/public /app/inbox; do
  if [ -d "$dir" ]; then
    chown -R quanzhen:quanzhen "$dir" 2>/dev/null || true
  fi
done

exec gosu quanzhen /usr/local/bin/quanzhen-core
