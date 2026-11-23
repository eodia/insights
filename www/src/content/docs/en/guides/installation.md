---
title: Installation
description: Start the development stack, or deploy eodia insights in production with Docker Compose.
---

eodia insights needs two services alongside it: a **PostgreSQL** database for its catalog
(people, permissions, sources, questions, dashboards…) and **Trino**, the engine that runs every
query. The repository provides two Compose files: `docker-compose.yml` for development,
`docker-compose.prod.yml` for production.

## For development

Prerequisites: Rust (stable), Node.js 22 or later, pnpm 9 and Docker. On Windows, the server is
built with Rust's GNU toolchain (see
[`apps/server/README.md`](https://github.com/eodia/insights/blob/main/apps/server/README.md)).

```bash
git clone https://github.com/eodia/insights.git && cd insights
docker compose up -d            # catalog, Trino and two demo databases
pnpm install
pnpm dev:server                 # the server, on port 4100 (API, OPA, MCP and job queue)
pnpm --filter @eodia/web dev    # the interface, on port 3100
```

`pnpm dev:server` amounts to running `cargo run --release -p eodia-server` in `apps/server`: the
first build takes a few minutes, the next ones a few seconds.

Open [http://localhost:3100](http://localhost:3100). On first start, a **demo instance** is
created: an online shop on PostgreSQL, a customer service on MongoDB, questions, a dashboard and
two accounts. See [Getting started](/insights/en/guides/premiers-pas/).

| Service | Address | Role |
|---|---|---|
| Interface | http://localhost:3100 | Next.js; relays `/api/*` and `/mcp` to the server |
| Server | http://localhost:4100 | REST `/api/v1`, authentication, OPA endpoint, MCP on `/mcp` |
| Trino | http://localhost:58080 | the query engine |
| Catalog | localhost:55435 | the application's PostgreSQL |
| Demo PostgreSQL | localhost:55434 | the `boutique` database |
| Demo MongoDB | localhost:57017 | the `support` database |

The Docker services are published on `127.0.0.1` only. The MCP server has no process of its own:
it is the server, at `http://localhost:4100/mcp`.

:::note[The server first]
Trino queries the server before each statement, including the application's own (catalog
creation, synchronization). The server therefore starts listening **before** it talks to Trino.
If Trino is not ready yet, the server says so in its log and recreates the catalogs as soon as
Trino responds. In development, Trino reaches the server at the `OPA_URL` address of the `.env`
file (`http://host.docker.internal:4100/internal/opa/dev-opa-secret` by default).
:::

## In production

A **single image**, built by the repository's `Dockerfile` (or published on Docker Hub,
`eodia/insights`), contains the server — the API, the OPA endpoint, MCP and the job queue, in a
single Rust binary — and the interface. `docker-compose.prod.yml` puts it together with
PostgreSQL, Trino and [Caddy](https://caddyserver.com/), which obtains the HTTPS certificate.

:::tip[Coming from an earlier version?]
Since 0.7, the server replaces the API, the worker and the MCP server, on the same port 4100:
see [Upgrading to 0.7](/insights/en/hebergement/passer-a-la-0-7/).
:::

Prerequisites: a server with Docker and Compose v2, a domain name pointing to it, and ports 80
and 443 open. Trino alone needs a few gigabytes of memory (a 2 GB heap in the provided
configuration).

### 1. The `.env` file

Next to `docker-compose.prod.yml`, create a `.env` file with the four required values:

```bash
DOMAIN=bi.example.com
SECRET_KEY=<openssl rand -hex 32>
OPA_SECRET=<openssl rand -hex 24>
DB_PASSWORD=<a strong password>
```

| Variable | Role |
|---|---|
| `DOMAIN` | the public domain; Caddy obtains its Let’s Encrypt certificate |
| `SECRET_KEY` | 64 hexadecimal characters: encrypts the source passwords |
| `OPA_SECRET` | the secret placed in the path of the OPA endpoint, which only Trino calls |
| `DB_PASSWORD` | the password of the catalog's PostgreSQL |

Optional variables — SSO, e-mail, copilot, cache… — are listed at the top of
`docker-compose.prod.yml` and in [Environment variables](/insights/en/hebergement/variables/).

:::caution[The instance key]
Keep `SECRET_KEY` somewhere safe, together with the catalog backups: without it, the
source passwords and the embedding secrets can no longer be read.
:::

### 2. Start

```bash
docker compose -f docker-compose.prod.yml up -d --build
```

On first start, the server applies the catalog migrations. Then open `https://bi.example.com`:
**the first screen creates the administrator account**.

:::caution[The first visit creates the administrator]
As long as no account exists, the first person to open the interface becomes administrator.
Create this account as soon as the instance is reachable.
:::

### What Caddy publishes

| Path | Service |
|---|---|
| `/api/*` | the server, port 4100 (REST, authentication, copilot over SSE) |
| `/mcp` | the server, port 4100 (MCP) |
| everything else | the interface |
| `/internal/*` | **nothing**: Caddy responds 404 |

The OPA endpoint (`/internal/opa/<secret>/…`) is never exposed: Trino calls it directly on the
Docker network.

## What next?

- [Getting started](/insights/en/guides/premiers-pas/): the demo, a source, a question, a
  dashboard.
- [Docker](/insights/en/hebergement/docker/): the image, its roles and the production services.
- [Single sign-on](/insights/en/hebergement/sso/): connect your OpenID Connect provider.
