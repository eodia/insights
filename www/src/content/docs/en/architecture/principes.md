---
title: Principles
description: The architecture of eodia insights, the path of a query between Trino and the OPA endpoint, the security model and the catalog.
---

eodia insights rests on a few decisions, set out in
[`docs/PLAN.md`](https://github.com/eodia/insights/blob/main/docs/PLAN.md). Here is their spirit.

## Overview

```text
                         ┌──────────────── Caddy (HTTPS) ────────────────┐
  browser ──────────────►│  /        → web    :3100  (Next.js)           │
  scripts, SDK ─────────►│  /api/*   → server :4100  (REST + auth)       │
  Claude, MCP agents ───►│  /mcp     → server :4100  (MCP Streamable)    │
                         └───────────────────────────────────────────────┘
                                          │
          ┌───────────────────────────────┼─────────────────────────────┐
          ▼                               ▼                             ▼
  ┌───────────────┐   queries    ┌─────────────────┐  connectors   ┌──────────────┐
  │ server :4100  │─────────────►│      Trino      │──────────────►│ your DBs:    │
  │ Rust (+ jobs) │◄─────────────│ (single engine) │               │ PG, MySQL,   │
  └───────┬───────┘  OPA: allow, └─────────────────┘               │ SQL Server,  │
          │          row filters,                                  │ Oracle,      │
          │          column masks                                  │ Snowflake,   │
          ▼                                                        │ MongoDB…     │
  ┌───────────────┐                                                └──────────────┘
  │  PostgreSQL   │  catalog: people, groups, permissions, sources (encrypted
  │   (catalog)   │  secrets), metadata, questions, dashboards, jobs, cache
  └───────────────┘
```

| Component | Role |
|---|---|
| **web** | the Next.js interface; speaks only HTTP to the server, never touches the data |
| **server** | a Rust binary, `eodia-server`, on port 4100: the `/api/v1` REST API, authentication, public pages, the OPA endpoint called by Trino and MCP on `/mcp`, which holds no secret and calls the API with each call's token |
| **worker** | the job queue: synchronizations, value scans, pre-warming, subscriptions; inside the server in development and in the production compose (`INPROCESS_WORKER=1`), or separately (`worker` role) |
| **Trino** | the single, stateless execution engine |
| **PostgreSQL** | the application catalog |

The server is a Rust workspace (`apps/server`), split into crates: `base` (configuration,
identity, permissions, OPA endpoint, Trino, catalog, jobs), `query` (the compiler, execution on
Trino, the cache), `sources` (connections, Trino catalogs, synchronization), `content`
(questions, dashboards, folders…), `admin` (authentication, people, groups, permissions),
`delivery` (subscriptions, alerts, sharing, signed embeddings), `ai` (copilot), `mcp` and
`contracts`; the `server` crate assembles them into `eodia-server`. The interface (`apps/web`,
Next.js) is an adapter that never depends on the server other than through HTTP; the types and
schemas they share live in `packages/contracts`.

## Trino, a single engine

Every query a person runs — visual editor, SQL, card, copilot, API, MCP — is executed by Trino.
The native drivers are used only for administration: testing a connection, reading keys,
comments and volumes that Trino does not provide. Oracle has none: its dictionary is read by
Trino's own connector, with no Oracle client to install.

Each source is a **dynamic catalog** (`CREATE CATALOG … USING …`). Trino runs with
`catalog.store=memory`: **the application is the source of truth**. It keeps the configuration
and secrets of the sources, and recreates the catalogs when Trino restarts.

## The path of a query

1. A person runs a question. The server compiles it to **Trino SQL**: the visual editor through
   the compiler of the `query` crate, SQL as is after variable substitution — each value
   becoming an escaped literal.
2. The server sends the statement to Trino with `X-Trino-User` = **the person's identifier**
   (or, for a signed embedding, that of a virtual visitor).
3. Before executing, Trino queries the server's OPA endpoint, `/internal/opa/<secret>/…`:

   | Endpoint | Trino's question | Answer |
   |---|---|---|
   | `allow` | may I access this catalog, this schema, these columns? execute this function? | yes or no |
   | `batch` | which of these catalogs, schemas, tables, columns are visible? | the allowed indices |
   | `row-filters` | which filter should be added to each read of this table? | a SQL expression |
   | `column-masks` | which columns should be masked, and with what? | one expression per column |

4. Trino executes the rewritten query — forbidden tables invisible, hidden columns absent, row
   filters added, masks applied — and returns the result.
5. The server caches it under a key that includes the fingerprint of the person's permissions,
   and records it in the history.

There is no OPA server to deploy: the eodia insights server **mimics** its responses, from an
in-memory snapshot of the permissions. All decisions come from a single pure, tested module,
`apps/server/crates/base/src/decide.rs`, which the OPA endpoint, the compiler, the copilot and the
interface (through the API) all query in the same way.

## Security

- **Identity end to end.** Every data query goes to Trino under the identity of the person, or
  of the token owner. No path, not even free-form SQL, bypasses the rules: the engine enforces
  them.
- **Trino read-only for people.** The OPA endpoint grants people only read operations; only the
  application's service identity creates catalogs.
- **Fail closed rather than open.** A missing attribute, a rule that no longer compiles, an
  unknown identity: each time, the answer is "no rows", never "all of them".
- **Native SQL under conditions.** `catalog.system.query(…)` is granted only to people with no
  restriction at all on the source, since Trino cannot apply anything inside it.
- **A partitioned cache.** A result's key includes a fingerprint of the groups and attributes:
  two people with different permissions never share an entry.
- **Encrypted secrets.** Source credentials and embedding secrets are encrypted with AES-256-GCM
  using `SECRET_KEY`; Trino keeps nothing on disk.
- **A private OPA endpoint.** Its path carries a secret (`OPA_SECRET`), and Caddy does not
  expose it: only Trino calls it, over the Docker network.
- **Sessions and tokens.** `httpOnly` `SameSite=Lax` cookie; any write through a cookie requires
  the `X-Eodia-Csrf: 1` header. `eoi_…` tokens are stored hashed, limited to their surfaces,
  revocable and optionally given an expiry date.
- **An audit log** of sensitive actions.

:::note[Startup order]
Trino asks the server for authorization for **every** statement, the application's own included.
The server therefore applies the catalog migrations, starts listening, and only then talks to
Trino to recreate the catalogs. This is also why Trino's `OPA_URL` must point at the server
(`http://server:4100/internal/opa/<secret>` in the compose file): if Trino cannot reach it,
every query fails with "Failed to query OPA backend".
:::

## The catalog and its migrations

The catalog is a PostgreSQL database, in the `DATABASE_SCHEMA` schema (`eodia` by
default). It changes through **numbered migrations**, in
`apps/server/migrations/`: `0001_catalogue.sql`, then the following ones. They are embedded in
the binary at compile time.

- On startup, the server — or the worker, whichever comes first — applies pending migrations,
  each in its own transaction, under a lock that keeps other processes out.
- Each applied migration is recorded with its **checksum**. If an already-applied file has
  changed, the instance refuses to start (`CATALOG_CHECKSUM_MISMATCH`).
- When a version is released, the migrations are **sealed** in `sealed.json`: a released
  migration is never modified again, the fix goes into the next one.

```bash
pnpm catalog new ajout_des_rappels   # creates NNNN_ajout_des_rappels.sql
pnpm catalog status                  # sealed or not
pnpm catalog seal 0.2.0              # on release: freezes unsealed migrations
pnpm catalog check [--release]       # fails if a sealed migration has changed
eodia-server catalog                 # applied or not, on the DATABASE_URL database
```

A migration is written to be **replayable** (`IF NOT EXISTS`): an upgraded installation must be
equivalent to a fresh one.
