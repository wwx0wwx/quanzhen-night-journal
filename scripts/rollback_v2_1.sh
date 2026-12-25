#!/usr/bin/env bash
set -euo pipefail

PROJECT_DIR="/projectdev/quanzhen-night-journal"
DB_BACKUP="/root/quanzhen-pre-v3.0-backup-20261225.sqlite3"
HUGO_BACKUP="/root/quanzhen-pre-v3.0-hugo-content-20261225.tar.gz"
APP_DATA_DIR="/var/lib/docker/volumes/quanzhen-night-journal_app_data/_data"
HUGO_CONTENT_DIR="/var/lib/docker/volumes/quanzhen-night-journal_hugo_content/_data"
CORE_ROLLBACK_IMAGE="quanzhen-night-journal-core:v2.1.0-rollback"
CADDY_ROLLBACK_IMAGE="quanzhen-night-journal-caddy:v2.1.0-rollback"
HEALTH_URL="http://127.0.0.1:5210/api/health/ready"

MODE="dry-run"
if [[ "${1:-}" == "--execute" ]]; then
  MODE="execute"
elif [[ "${1:-}" == "--dry-run" || -z "${1:-}" ]]; then
  MODE="dry-run"
else
  echo "Usage: $0 [--dry-run|--execute]" >&2
  exit 2
fi

verify_prerequisites() {
  echo "[check] Verifying rollback prerequisites..."
  [[ -f "$DB_BACKUP" ]] || { echo "ERROR: Missing DB backup: $DB_BACKUP" >&2; exit 1; }
  [[ -f "$HUGO_BACKUP" ]] || { echo "ERROR: Missing Hugo backup: $HUGO_BACKUP" >&2; exit 1; }
  docker image inspect "$CORE_ROLLBACK_IMAGE" >/dev/null 2>&1 || {
    echo "ERROR: Missing rollback image: $CORE_ROLLBACK_IMAGE" >&2; exit 1;
  }
  docker image inspect "$CADDY_ROLLBACK_IMAGE" >/dev/null 2>&1 || {
    echo "ERROR: Missing rollback image: $CADDY_ROLLBACK_IMAGE" >&2; exit 1;
  }
  local integrity
  integrity="$(sqlite3 "$DB_BACKUP" "PRAGMA integrity_check;")"
  if [[ "$integrity" != "ok" ]]; then
    echo "ERROR: DB backup integrity check failed: $integrity" >&2
    exit 1
  fi
  local hugo_count
  hugo_count="$(tar -tzf "$HUGO_BACKUP" | wc -l)"
  echo "[check] OK: DB integrity=ok, Hugo backup entries=$hugo_count"
  echo "[check] OK: Images present: $CORE_ROLLBACK_IMAGE, $CADDY_ROLLBACK_IMAGE"
}

verify_prerequisites

if [[ "$MODE" == "dry-run" ]]; then
  echo ""
  echo "[dry-run] Would execute the following steps to roll back to v2.1.0:"
  echo "  1. cd $PROJECT_DIR && docker compose stop core caddy"
  echo "  2. rm -f $APP_DATA_DIR/quanzhen.db-wal $APP_DATA_DIR/quanzhen.db-shm"
  echo "  3. cp $DB_BACKUP $APP_DATA_DIR/quanzhen.db && chown 1000:1000 $APP_DATA_DIR/quanzhen.db"
  echo "  4. rm -rf $HUGO_CONTENT_DIR/* && tar -xzf $HUGO_BACKUP -C $HUGO_CONTENT_DIR"
  echo "  5. docker tag $CORE_ROLLBACK_IMAGE quanzhen-night-journal-core:latest"
  echo "  6. docker tag $CADDY_ROLLBACK_IMAGE quanzhen-night-journal-caddy:latest"
  echo "  7. Write unique signal to $APP_DATA_DIR/.build_signal"
  echo "  8. docker compose up -d --no-build core caddy"
  echo "  9. Poll $HEALTH_URL until HTTP 200"
  echo ""
  echo "[dry-run] Complete. Pass --execute to perform rollback."
  exit 0
fi

echo "[execute] Stopping core and caddy..."
cd "$PROJECT_DIR"
docker compose stop core caddy

echo "[execute] Restoring SQLite database..."
rm -f "$APP_DATA_DIR/quanzhen.db-wal" "$APP_DATA_DIR/quanzhen.db-shm"
cp "$DB_BACKUP" "$APP_DATA_DIR/quanzhen.db"
chown 1000:1000 "$APP_DATA_DIR/quanzhen.db"

echo "[execute] Restoring Hugo content volume..."
rm -rf "${HUGO_CONTENT_DIR:?}/"*
tar -xzf "$HUGO_BACKUP" -C "$HUGO_CONTENT_DIR"

echo "[execute] Restoring v2.1.0 Docker image tags..."
docker tag "$CORE_ROLLBACK_IMAGE" quanzhen-night-journal-core:latest
docker tag "$CADDY_ROLLBACK_IMAGE" quanzhen-night-journal-caddy:latest

echo "[execute] Triggering Hugo rebuild..."
date +%s%N > "$APP_DATA_DIR/.build_signal"

echo "[execute] Starting containers..."
docker compose up -d --no-build core caddy

echo "[execute] Waiting for health endpoint..."
for i in $(seq 1 30); do
  if curl -fsS "$HEALTH_URL" >/dev/null 2>&1; then
    echo "[execute] Rollback to v2.1.0 succeeded! Ready endpoint healthy."
    exit 0
  fi
  sleep 2
done
echo "ERROR: Health check timed out after rollback." >&2
exit 1
