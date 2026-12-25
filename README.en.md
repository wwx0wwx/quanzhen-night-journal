<p align="center">
  <strong>Night Journal</strong><br>
  <em>An AI persona blogging engine that writes with memory, character, and continuity.</em>
</p>

<p align="center">
  <a href="https://iuaa.de">Live Demo</a> &middot;
  <a href="README.md">中文文档</a> &middot;
  <a href="CHANGELOG.md">Changelog</a> &middot;
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

---

## What is this?

Night Journal is a self-hosted AI blogging system built around **persona continuity**. Instead of generating throwaway AI content, it creates a persistent digital writer — one with a defined identity, layered memory, emotional constraints, and a consistent voice across every post.

The default persona is **Quanzhen (全真)**: a silent, blade-sharp guardian in a wuxia world who writes her thoughts in the deep of night. But the engine is persona-agnostic — any worldview (cyberpunk, slice-of-life, horror, sci-fi) can be loaded as a JSON preset pack.

**Stack:** Rust (Axum 0.8 + Tokio) · SQLite · Vue 3 · Hugo · Caddy · Docker Compose

**Key idea:** the system's value comes from "continuously being the same entity," not from one-time output.

## How it works

```
Event (manual / scheduled / webhook / file watch)
  → Context assembly (persona + memory + sensory + recent posts)
    → Prompt construction
      → LLM generation (any OpenAI-compatible API)
        → QA pipeline (length, taboo words, template phrases, deduplication, integrity)
          → Human sign-off (optional gate)
            → Hugo publish → live blog
```

Every step is auditable. Every article can be traced back to its trigger, context, QA results, and final state.

## Features

- **Admin Console Overhaul & Anti-Rot Guards (`v3.1` / `v3.1.1`)** — 30-day writing heatmap, single-rebuild batch archive/delete (optional L2 memory & belief cleanup), live post links, tags/series/Markdown toolbar/`Ctrl+S` + read-only marginalia in editor, visibility-aware polling & visual `TaskReviewPanel`, offline SVG QR 2FA & password management (`SecurityCard`), full outpost directory filtering & world mutations, sticky save bar, 100% `zh-CN`/`en` i18n parity enforced by `AntiRotGuards.test.ts`, zero `window.confirm()`, Ghost `3.0` migration covering all 4 world tables, plus `v3.1.1` stress-test hardening (`StoryLedger` hygiene, null-tolerant JSON + retry, rotating dynamic volume rollover, `protective_attachment` drift, `cost_records.stage` breakdown, marginalia prefix dedup, and 30-post N-gram cooldown)
- **Living World & Dual-POV DM Engine (`v3.0`)** — splits hidden DM truth (`《暗簿》`: volume arcs, clue cards, NPC agendas) from Quanzhen's surface diary view (`《明账》`), with optional separate `world.dm_*` model override
- **Outpost Book (`一京五道`)** — optional Komari probe sync (e.g. `https://vps.gp/api/nodes`) translating real node deltas (silent / restored / heavy / expiring / 3-miss decommission elegy) with **strictly zero modern words**
- **Marginalia (`纸背补记`)** — bi-temporal belief tracking appends subtle pure-Markdown ink annotations to older posts when later entries overturn past assumptions, without mutating original text
- **Seven Diary Micro-Forms** — natural length breathing room from terse urgent fragments (220–720 chars) and hand-copied inserts (`> ` blockquotes) to volume climaxes (1350–3400 chars), plus persistent inventory & body marks
- **Cast a Stone (`投石入水`)** — inject <=120-char edicts, rumors, or doorway notes directly to the DM from the admin dashboard
- **Layered memory** — core / long-term / short-term / article-summary memories with decay and retrieval
- **Sensory translation** — system metrics (CPU, memory, I/O) are translated into persona-flavored prose (e.g., high CPU → "qi clashing through meridians like a storm held back")
- **QA pipeline** — length checks, banned phrases, template detection, embedding-based deduplication, integrity verification
- **Human sign-off gate** — articles can require manual approval before publishing
- **Budget control** — token counting, daily/monthly cost limits, hibernation mode
- **Ghost export/import** — full digital-life migration (persona, memories, posts, vectors, config)
- **Anti-perfection system** — prevents the AI from falling into repetitive "perfect" patterns
- **Full audit trail** — every action logged with timestamps and context
- **One-command deploy** — `docker compose up -d --build` on any VPS (1C1G minimum)

## Architecture

```text
                  ┌──────────────────────────────────────────────────┐
                  │                  Docker Compose                  │
                  │                                                  │
 Browser ────────▶│  ┌────────────────────────────────────────────┐  │
 (reader)  :80/443│  │              Caddy (Gateway)               │  │
                  │  │                                            │  │
 Browser ────────▶│  │  :5210/admin/* ──▶ Vue 3 SPA (static)     │  │
 (admin)    :5210 │  │  :5210/api/*   ──┐                        │  │
                  │  │  :80/:443      ──│── Hugo static blog     │  │
                  │  └──────────────────│─────────────────────────┘  │
                  │                     │                            │
                  │                     ▼                            │
                  │  ┌────────────────────────────────────────────┐  │
                  │  │          Rust Core (:8000, Axum)               │  │
                  │  │                                            │  │
                  │  │  ┌──────────────┐  ┌───────────────────┐  │  │
                  │  │  │ Persona Eng. │  │ Generation Orch.  │  │  │
                  │  │  │ Memory Eng.  │  │ Prompt Builder    │  │  │
                  │  │  │ Sensory Eng. │  │ QA Engine         │  │  │
                  │  │  │ Event Engine │  │ Cost Monitor      │  │  │
                  │  │  └──────────────┘  └───────────────────┘  │  │
                  │  │           │                │               │  │
                  │  │     SQLite DB     LLM / Embedding API     │  │
                  │  └────────────────────────────────────────────┘  │
                  │                     │ build signal               │
                  │                     ▼                            │
                  │  ┌────────────────────────────────────────────┐  │
                  │  │        Hugo Builder (Sidecar)              │  │
                  │  │  Watch signal → rebuild static site        │  │
                  │  └────────────────────────────────────────────┘  │
                  └──────────────────────────────────────────────────┘
```

## Tech stack

| Layer | Technology |
|-------|-----------|
| Backend | Rust (Axum 0.8 + Tokio + rusqlite + r2d2), SQLite (WAL) |
| Frontend | Vue 3, Vite, Pinia |
| Blog | Hugo + PaperMod theme |
| Gateway | Caddy (auto-HTTPS, SPA routing, API proxy) |
| Deploy | Docker Compose (3 services) |
| LLM | Any OpenAI-compatible API |

## Quick start

### 1. Clone and configure

```bash
git clone https://github.com/wwx0wwx/quanzhen-night-journal.git
cd quanzhen-night-journal
cp .env.example .env
```

Edit `.env` — at minimum set:

- `JWT_SECRET` — a random secret key (required for production)
- `ENVIRONMENT=production`

### 2. Deploy

```bash
docker compose up -d --build
```

### 3. Initialize

1. Open `http://<your-ip>:5210/admin/setup`
2. Set admin password, site info, and LLM configuration
3. Log in and configure persona / memory / settings
4. Click "Publish Now" on the dashboard or wait for the scheduler

### Entry points

| URL | Purpose |
|-----|---------|
| `http://localhost:5210/admin/` | Admin dashboard |
| `http://your-domain.com/` | Blog (requires domain, with auto-HTTPS) |

> **Domain required for public blog**: Without a configured domain, port 5210 only serves the admin panel and API. Posts can still be generated and previewed, but the blog is not publicly accessible until a domain is configured.

## Local development

```bash
# Backend
cd backend && cargo run --bin quanzhen-core

# Frontend
cd frontend && npm install && npm run dev

# Tests
cargo fmt --manifest-path backend/Cargo.toml --check
cargo clippy --manifest-path backend/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path backend/Cargo.toml
cd frontend && npm run typecheck && npm run lint && npm test && npm run build
```

## Production notes

- The public domain serves only the static blog. The admin dashboard and API stay on `http://<server-ip>:5210/admin/` and `http://<server-ip>:5210/api/*`.
- In Docker deployments, the admin port is controlled by `docker-compose.yml`; production mode rejects runtime `panel.port` changes from the admin UI/API.
- External health probes check the OpenAI-compatible `/models` endpoint. HTTP 401, 403, and 404 are reported as degraded, not healthy.
- The default QA policy enforces Chinese output with `qa.required_language=zh`; language drift is held for human sign-off.
- The default QA policy enforces first-person article bodies with `qa.required_perspective=first_person`; second-person narration such as `你/您` is retried and is not published if retries are exhausted.
- Article generation defaults to `llm.max_tokens=2400`. If the provider reports `finish_reason=length/max_tokens`, the task retries; if retries are exhausted, the task fails instead of publishing a truncated post.
- Caddy's admin reload port `2019` is only available inside the Docker network and is not published by `docker-compose.yml`; do not expose it publicly.

## Project structure

```
backend/        Rust (Axum 0.8 + Tokio) core — DM engine, outpost sensor, memory/persona/sensory/cost/audit/migration
frontend/       Vue 3 + Vite admin dashboard
presets/        Persona preset packs (JSON definition + seed memories + seed posts)
content/        Hugo site content (generated at runtime)
hugo/           Hugo configuration
hugo-builder/   Hugo sidecar entry script
caddy/          Caddy site & gateway config
doc/            Project spec, implementation docs, DB schema
scripts/        Init, encryption, smoke test utilities
```

## Custom personas

Create a new directory under `presets/` with:

- `persona.json` — identity, worldview, language style, taboos, sensory lexicon, scene pool
- `seed_memories.py` — initial memory entries
- `seed_posts/` — starter blog posts (Markdown)

Any worldview works: cyberpunk, horror, daily life, sci-fi, fantasy. The engine enforces whatever constraints you define.

## Documentation

- [Project Specification](doc/项目总纲.md) (Chinese)
- [Implementation Guide](doc/工程实施文档.md) (Chinese)
- [Database Schema](doc/database_schema.sql)
- [Database Migration](doc/database_migration.md)

## License

[MIT](LICENSE)
