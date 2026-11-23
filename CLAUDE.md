# eodia insights

BI open source (AGPL-3.0-or-later) : toute requête passe par **Trino** ; les permissions sont appliquées par Trino lui-même, qui interroge l'endpoint OPA du serveur (`/internal/opa/<secret>/…`, `apps/server/crates/base/src/opa.rs`). Serveur en Rust (`apps/server`, workspace cargo, voir son `README.md`) ; plan : `docs/PLAN.md`.

## Lancer en développement

- `docker compose up -d` (catalogue Postgres :55435, Trino :58080, démo Postgres :55434, démo MongoDB :57017).
- `cargo run --release -p eodia-server` dans `apps/server` (ou `pnpm dev:server` : serveur :4100, API + OPA + MCP sur `/mcp` + file de jobs dans le processus) puis `pnpm --filter @eodia/web dev` (web :3100, relais `/api/*` et `/mcp` vers `API_URL`, `http://localhost:4100` par défaut). Sous Windows : chaîne GNU, `%LOCALAPPDATA%\mingw64\bin` en tête du PATH.
- Démo : `admin@eodia.local` / `eodia-insights` ; `analyste@eodia.local` voit des lignes filtrées et des e-mails masqués.
- Le serveur doit écouter **avant** de parler à Trino (`main.rs` : migrations du catalogue, écoute, puis seulement catalogues Trino, démo et file de jobs) : Trino interroge l'OPA pour chaque requête, y compris celles du service. `OPA_URL` de Trino (docker compose) vise `:4100`.

## Règles

- **La sécurité ne se contourne pas** : jamais de requête de données hors `eodia_query::engine` (`run_query`, `run_question`, `run_card`) sous l'identité de la personne (`Actor`, ou `actor.data_user` pour une intégration signée). Les droits sur les données se décident dans `apps/server/crates/base/src/decide.rs` (pur, testé) ; ne les dupliquez pas ailleurs.
- **Catalogue par migrations numérotées** (`apps/server/migrations/`, embarquées dans le binaire) : ne modifiez jamais une migration publiée (`sealed.json`) — `pnpm catalog new <nom>` en crée une nouvelle, rejouable (`IF NOT EXISTS`) ; `pnpm catalog check` vérifie le scellé.
- **Tout texte d'interface en français dans `$t('…')`** (`apps/web/src/lib/i18n.ts`), valeurs en `{nom}`, pluriels avec `$tp`. Dates et nombres par `Intl` (`lib/format.ts`). Les messages du serveur restent en français dans le code ; leurs traductions sont dans `apps/server/crates/base/i18n/<code>.json` (`pnpm i18n`).
- `@eodia/contracts` est consommé en sources TypeScript (`exports: ./src/index.ts`) et transpilé par le web ; ses schémas ont leur équivalent dans `apps/server/crates/contracts`.
- Le web ne dépend jamais du serveur : il parle HTTP (`/api/*` relayé vers le serveur, CSRF par l'en-tête `x-eodia-csrf: 1`).
- Les fichiers `page.tsx` n'exportent que leur composant par défaut.
- Vérifier : `npx tsc --noEmit -p tsconfig.json` dans `apps/web`, `npx tsc -p tsconfig.json` dans `packages/contracts` et `apps/mcp-view`, `cargo test --workspace` et `cargo clippy --workspace` dans `apps/server`.