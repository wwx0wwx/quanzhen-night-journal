# 数据库升级与备份

## 架构概述

全真夜记使用 SQLite（WAL 模式），数据库文件位于 Docker volume `app_data` 中的 `/app/data/quanzhen.db`。

完整表结构定义见 `doc/database_schema.sql`。

## 自动迁移

系统启动时会自动检测并补全缺失的列和表。迁移逻辑位于 Rust 后端 `backend/src/db.rs` 的 `init_database()` 函数中：

```rust
fn ensure_column(conn: &Connection, table: &str, column: &str, ddl: &str) -> Result<()> {
    // 检查列是否存在，不存在则执行 ALTER TABLE
}
```

`v3.0.0` 新增的四张表（`world_outposts`、`world_events`、`memory_facts`、`post_marginalia`）全部采用纯新增 `CREATE TABLE IF NOT EXISTS` 策略，不修改或删除任何既有业务表列，确保可以无损回滚到 `v2.1.0`。

## 一键回滚至 v2.1.0（生产 VPS）

仓库提供 `scripts/rollback_v2_1.sh`：

```bash
# 仅校验镜像标签、数据库快照完整性与 Hugo 内容备份
bash scripts/rollback_v2_1.sh --dry-run

# 实际执行回滚（停服务 → 还原 DB 与 hugo_content → 切回 v2.1.0-rollback 镜像 → 触发重建 → 等待就绪）
bash scripts/rollback_v2_1.sh --execute
```

## 手动备份与恢复

### 通过管理后台备份

1. 进入 `/admin/ghost` 页面
2. 点击「创建数据库备份」
3. 在备份列表中点击「下载」

### 通过命令行进行 WAL 安全备份

```bash
sqlite3 /var/lib/docker/volumes/quanzhen-night-journal_app_data/_data/quanzhen.db \
  ".backup './quanzhen-backup-$(date +%Y%m%d).sqlite3'"
sqlite3 ./quanzhen-backup-$(date +%Y%m%d).sqlite3 "PRAGMA integrity_check;"
```

### 定时备份

系统内置了原生 Tokio 定时任务（`backend/src/scheduler.rs`），支持在设置页开启自动 WAL 安全备份，并在 `/admin/ghost` 页面查看备份历史。备份文件保存在 `/app/data/backups/` 目录中。

## JWT Secret 轮换

```bash
# 生成新密钥
openssl rand -base64 32

# 更新 .env 文件中的 JWT_SECRET
# 重启服务
docker compose restart core

# 注意：所有现有登录会话将失效，用户需重新登录
```

## 注意事项

- SQLite 不支持多进程并发写入，但 WAL 模式允许并发读写。
- 备份优先使用 `sqlite3 .backup` 或管理后台在线快照接口，避免直接 `cp` 正在写入的 WAL 数据库。
- 每次大版本升级前务必保留 Docker 镜像 `:rollback` 标签、SQLite 快照与 `hugo_content` 归档包。
