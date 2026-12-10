---
title: Environment variables
description: Every variable read by eodia insights, and its default value.
---

The server (and the worker, if it runs separately) reads its configuration from the environment,
once, on startup (`apps/server/crates/base/src/config.rs`); started from the repository, it also
reads the `.env` then `.env.local` files at its root, the environment taking precedence. With
`docker-compose.prod.yml`, put them in a `.env` file next to it: the compose file passes them on
to the services. **An empty value counts as "not set".**

The default values are the development ones; `NODE_ENV=production`, which the image sets
automatically, changes a few of them.

## Required in production

| Variable | Role |
|---|---|
| `DOMAIN` | the public domain, served over HTTPS by Caddy (production compose) |
| `SECRET_KEY` | the instance key, 64 hexadecimal characters (`openssl rand -hex 32`): encrypts the source passwords and embedding secrets |
| `OPA_SECRET` | the secret placed in the path of the OPA endpoint called by Trino (`openssl rand -hex 24`) |
| `DB_PASSWORD` | the password of the catalog's PostgreSQL (production compose) |

:::caution[`SECRET_KEY`]
Without it, the server refuses to start in production. A value that is not made of 64 hexadecimal
characters is accepted and derived with SHA-256, but prefer the expected format. Changing it
makes already-stored secrets unreadable: generate it once, and back it up with the catalog.
:::

## Operation

| Variable | Default | Role |
|---|---|---|
| `NODE_ENV` | `development` | `production` makes `SECRET_KEY` required and turns off by default the demo, the in-process worker and Trino's `localhost` alias |
| `PUBLIC_URL` | `http://localhost:3100`; in production, `https://$DOMAIN` | the public address: sharing links, OIDC callback; `https://` makes the session cookie `Secure` |
| `SESSION_DAYS` | `14` | session lifetime, in days |
| `MAX_ROWS` | `2000` | maximum rows read per interface query |
| `QUERY_TIMEOUT_MS` | `120000` | maximum duration of a query |
| `CACHE_TTL` | `300` | result cache lifetime, in seconds, when nothing else sets it |
| `CACHE_STALE_TTL` | `604800` | seconds an expired result is still shown when a dashboard opens, while it is computed again (`0`: never) |
| `DEMO` | `1` in development, `0` in production | creates the demo instance on first start |
| `INPROCESS_WORKER` | `1` in development, `0` in production | runs the job queue inside the server; the image's `all` role sets it to `1`, and so does the production compose |
| `WORKER_CONCURRENCY` | `3` | jobs a worker runs at once (syncs, subscriptions, alerts…): a long sync no longer holds back the others |
| `SYNC_CONCURRENCY` | `4` | queries a sync runs at once on its source (fingerprints, values, structure) |
| `SYNC_QUERY_TIMEOUT_MS` | `120000` | how long one sync query may take: past it, that schema, table or column is skipped this time and kept as it was, and the report names it |

## Catalog

| Variable | Default | Role |
|---|---|---|
| `DATABASE_URL` | `postgres://eodia:eodia@localhost:55435/eodia` | the catalog's PostgreSQL database; the production compose builds it with `DB_PASSWORD` |
| `DATABASE_SCHEMA` | `eodia` | the catalog schema in that database |

## Trino

| Variable | Default | Role |
|---|---|---|
| `TRINO_URL` | `http://localhost:58080`; `http://trino:8080` in the compose file | the Trino address |
| `TRINO_SERVICE_USER` | `eodia-service` | the application's Trino user (catalogs, synchronization), which the OPA endpoint grants everything |
| `TRINO_PASSWORD` | — | the Trino password, if your cluster requires authentication |
| `TRINO_LOCALHOST_ALIAS` | `host.docker.internal` in development | the name through which Trino, in its container, reaches a database declared on `localhost` |
| `OPA_URL` | — | read by **Trino**: the OPA endpoint address, `http://server:4100/internal/opa/<secret>` (the name of the service running the server, port 4100); the compose file builds it |

## Sign-in

| Variable | Default | Role |
|---|---|---|
| `PASSWORD_LOGIN` | `1` | `0` turns off password sign-in: SSO only |
| `OIDC_ISSUER` | — | the OpenID Connect issuer; enables SSO |
| `OIDC_CLIENT_ID` | — | the OIDC client identifier |
| `OIDC_CLIENT_SECRET` | — | its secret, for a confidential client |
| `OIDC_LABEL` | `Se connecter avec SSO` | the label of the sign-in button, not translated: e.g. `Sign in with SSO` |
| `OIDC_SCOPES` | `openid email profile` | the requested scopes |
| `OIDC_ATTRIBUTE_CLAIMS` | — | the claims copied into attributes, comma-separated: `region,departement` |
| `OIDC_GROUPS_CLAIM` | — | the claim that carries the groups to mirror |
| `HOST_SSO_SECRET` | — | the secret shared with a host application: its users sign in through `/api/auth/host`, and it sets its source with `PUT /api/v1/host/source` |
| `HOST_SSO_ISSUER` | `host` | the issuer of the host's tokens, audience of those insights sends it |
| `HOST_ACCESS_URL` | — | where the server asks for a person's rights on the host's source: everyone reads there with their own rights at the host |
| `HOST_PUBLIC_URL` | — | the host's public address, the only one allowed to show the interface in a frame; also read by the web at build time |
| `INSIGHTS_BASE_PATH` | — | the path the interface is served under (`/insights`): read by the web **at build time**, or when the image's `web` role starts; `PUBLIC_URL` and `RENDER_PAGE_URL` then include it, the server always answers under `/api` |

See [Single sign-on](/insights/en/hebergement/sso/).

## E-mail

| Variable | Default | Role |
|---|---|---|
| `SMTP_URL` | — | the outgoing server, as an SMTP connection URL: `smtps://user:password@smtp.example.com:465` |
| `SMTP_FROM` | `eodia insights <noreply@localhost>` | the sender |

Without SMTP, no e-mail is sent: an invitation's link, like a password reset link ("Reset password"
button on a person's page, for instance administrators only; valid 24 hours, single use), is
displayed so it can be passed on by hand,
and [subscriptions and alerts](/insights/en/fonctionnalites/abonnements/) only go to Teams and Slack.
With SMTP, "Forgot password?" on the sign-in page e-mails that link to the person themselves; without
SMTP, it tells them to ask an administrator.

## Rendering subscriptions

| Variable | Default | Role |
|---|---|---|
| `RENDER_URL` | — | a [Gotenberg](https://gotenberg.dev) service: `http://render:3000` with the production compose's `render` profile |
| `RENDER_PAGE_URL` | `PUBLIC_URL` | the interface's address as that service sees it: `http://web:3100` in the compose |

Without a rendering service, a PDF or image subscription sends the dashboard's written summary
instead (key figures, first rows). The service only opens the print page, with a token that
reads one dashboard, as one person, for five minutes.

## Copilot

| Variable | Default | Role |
|---|---|---|
| `AI_PROVIDER` | `anthropic` if `ANTHROPIC_API_KEY` is set, otherwise `openai` if `OPENAI_API_KEY` is, otherwise `none` | `anthropic`, `openai`, `mistral`, `openai-compatible` or `none` |
| `AI_API_KEY` | `ANTHROPIC_API_KEY`, otherwise `OPENAI_API_KEY` | the provider key |
| `AI_MODEL` | `claude-sonnet-5-5` (Anthropic), `mistral-large-latest` (Mistral), `gpt-4.1` (the others) | the model |
| `AI_BASE_URL` | the provider's address | required for `openai-compatible` |
| `AI_HOURLY_QUOTA` | — (unlimited) | copilot messages per person per hour; without this variable, no limit. A whole number above 0, or the server refuses to start |
| `AI_PROVIDER_SSL_VERIFY` | `true` | `false`: the provider’s certificate is not checked — its calls only |
| `AI_OPENAI_RESPONSE_TYPE` | `chat` | API of OpenAI-like providers: `chat` (`/chat/completions`) or `responses` (`/responses`) |
| `AI_VISION` | `true` | `false`: the copilot does not look at the screen (picture of a card or dashboard) |

See [Copilot](/insights/en/fonctionnalites/copilot/).

## Maps

| Variable | Default | Role |
|---|---|---|
| `MAP_TILES_URL` | — (OpenStreetMap, plain or detailed, chosen per map) | the basemap of every map, as `https://…/{z}/{x}/{y}.png` tiles (your own tile server, a provider under contract); `off`: no basemap, outlines only |
| `MAP_TILES_ATTRIBUTION` | `© OpenStreetMap` | the credit shown under the map with `MAP_TILES_URL` (HTML allowed) |
| `MAP_CARTO_KEY` | — | a [CARTO](https://carto.com/basemaps) key: the "Plain" basemap then comes from CARTO, with or without city and country names |

Without `MAP_TILES_URL`, the browser loads tiles from `tile.openstreetmap.org` (restyled for the
"Plain", "Tinted" and "Pastel" basemaps), from `tile.opentopomap.org` for "Terrain", or from CARTO
with `MAP_CARTO_KEY`. OpenStreetMap's tiles are for light use
([usage policy](https://operations.osmfoundation.org/policies/tiles/)), CARTO's are free up to a
monthly cap (lower for commercial use): in production, prefer your own tile server or a provider
under contract. Outlines (countries, regions, departments) and the list of towns ship with the
web app; they never leave your network.

## Processes and ports

| Variable | Default | Read by | Role |
|---|---|---|---|
| `API_PORT`, `API_HOST` | `4100`, `0.0.0.0` | the server | where it listens: API, OPA endpoint and MCP (`/mcp`); `RUST_PORT` and `RUST_HOST`, from 0.7.0, are still accepted |
| `WEB_PORT` | `3100` | the image (`web` role) | where the interface listens |
| `API_URL` | `http://localhost:4100`; `http://127.0.0.1:4100` in the image | the interface (**at build time**), `eodia-mcp` | the server address, to which the interface relays `/api/*` |
| `MCP_URL` | `API_URL` | the interface (at build time) | where the interface relays `/mcp`: the server, unless the layout is unusual |
| `CATALOG_MIGRATIONS_DIR` | — (migrations embedded in the binary) | the server | a migrations folder to apply instead of the binary's own |
| `MCP_PORT`, `MCP_HOST` | `4200`, `0.0.0.0` | `eodia-mcp` (`mcp` role) | where the standalone MCP server listens, over HTTP; not needed for the server's `/mcp` |
| `EODIA_URL`, `EODIA_TOKEN` | `http://localhost:4100`, — | `eodia-mcp --stdio` | the application address and the token |

## Production compose

| Variable | Default | Role |
|---|---|---|
| `ACME_EMAIL` | — | the contact address for Let’s Encrypt |
| `IMAGE` | `eodia-insights:latest` | the image used for `server` and `web` (`eodia/insights:0.8.8` for the published image) |
