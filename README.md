# eodia insights

**eodia insights** est un outil de BI open source : on branche ses
bases de données, on les décrit, puis on construit des questions (sans SQL ou en SQL), des
modèles, des métriques et des tableaux de bord, que l'on partage avec des droits fins.

Ce qui le distingue :

- **Trino comme moteur unique.** Toute requête d'un utilisateur, éditeur visuel, SQL libre,
  carte de tableau de bord, copilot, API ou MCP, est exécutée par Trino. On peut donc joindre
  une table PostgreSQL et une collection MongoDB dans la même requête.
- **Les permissions sont appliquées par Trino lui-même.** Trino interroge l'endpoint OPA intégré
  au serveur (`/internal/opa/<secret>/…`) avant chaque instruction : accès aux tables, colonnes
  masquées ou cachées, règles de ligne par groupe ou par attribut. Aucun chemin, pas même le
  SQL libre, ne contourne ces règles.
- **7 moteurs** : PostgreSQL, MySQL, SQL Server, Oracle, Snowflake, MongoDB et Trino. Les pilotes
  natifs ne servent qu'à l'administration (test de connexion, introspection enrichie).
- **Copilot IA** (Anthropic, OpenAI, Mistral ou compatible OpenAI) : il décrit un schéma, écrit
  une requête, construit une question ou un tableau de bord, en streaming.
- **API REST documentée** (OpenAPI 3.1, schémas des contrats partagés) et **serveur MCP** :
  Claude ou tout client MCP interroge vos métriques sous les droits du jeton.
- Licence **AGPL-3.0-or-later**.

## Architecture

```
                         ┌──────────────── Caddy (HTTPS) ────────────────┐
  navigateur ───────────►│  /        → web  :3100   (Next.js)            │
  scripts, SDK ─────────►│  /api/*   → server :4100 (Rust, REST + auth)  │
  Claude, agents MCP ───►│  /mcp     → server :4100 (MCP Streamable HTTP)│
                         └───────────────────────────────────────────────┘
                                          │
          ┌───────────────────────────────┼─────────────────────────────┐
          ▼                               ▼                             ▼
  ┌───────────────┐   requêtes   ┌─────────────────┐  connecteurs  ┌──────────────┐
  │    server     │─────────────►│      Trino      │──────────────►│ vos bases :  │
  │ (apps/server) │◄─────────────│ (moteur unique) │               │ PG, MySQL,   │
  └───────┬───────┘  OPA : allow,└─────────────────┘               │ SQL Server,  │
          │          filtres de ligne,                             │ Oracle,      │
          │          masques de colonne                            │ Snowflake,   │
          ▼                                                        │ MongoDB…     │
  ┌───────────────┐                                                └──────────────┘
  │  PostgreSQL   │  catalogue : utilisateurs, groupes, permissions, sources (secrets
  │  (catalogue)  │  chiffrés AES-256-GCM), métadonnées, questions, tableaux de bord, jobs
  └───────────────┘
```

- Le **web** ne parle qu'HTTP au serveur ; il ne touche jamais aux données.
- Le **serveur** (`apps/server`, un binaire Rust : `eodia-server`) sert le REST `/api/v1`,
  l'authentification (mot de passe, OIDC), les pages publiques, le MCP sur `/mcp` et l'endpoint
  OPA appelé par Trino. Il migre le catalogue et recrée les catalogues Trino au démarrage
  (`catalog.store=memory` : l'application reste la source de vérité).
- La **file de jobs** du catalogue (synchronisations de schéma, scan de valeurs, préchauffage des
  tableaux de bord, abonnements) tourne dans le serveur (`INPROCESS_WORKER=1`, par défaut en
  développement) ou à part (`eodia-server worker`).

## Démarrage rapide (développement)

Prérequis : Rust (stable), Node.js ≥ 22, pnpm 9, Docker. Sous Windows, le serveur se construit
avec la chaîne GNU (voir [apps/server/README.md](apps/server/README.md)).

```bash
docker compose up -d            # catalogue Postgres :55435, Trino :58080, démo Postgres :55434, démo MongoDB :57017
pnpm install
pnpm dev:server                 # serveur :4100 (API, OPA, MCP, file de jobs) — cargo run --release
pnpm --filter @eodia/web dev    # interface :3100
```

Le serveur doit écouter **avant** de parler à Trino : Trino interroge son endpoint OPA pour
chaque requête, y compris celles du service.

Ouvrez <http://localhost:3100>. En développement, une instance de démonstration est créée au
premier démarrage (une boutique en ligne sur PostgreSQL et un support client sur MongoDB) :

| Compte                 | Mot de passe     | Ce qu'il voit                                      |
| ---------------------- | ---------------- | -------------------------------------------------- |
| `admin@eodia.local`    | `eodia-insights` | Administrateur : tout                              |
| `analyste@eodia.local` | `eodia-insights` | Les lignes de sa région seulement, e-mails masqués |

Le serveur MCP est servi par le serveur lui-même, sur `http://localhost:4100/mcp`. Créez un jeton depuis la page **API et MCP** de l'application (surface MCP), puis déclarez le
serveur dans votre client : Streamable HTTP `http://localhost:4100/mcp` avec l'en-tête
`Authorization: Bearer eoi_…`, ou en stdio :

```json
{
  "mcpServers": {
    "eodia-insights": {
      "command": "/chemin/vers/eodia-insights/apps/server/target/release/eodia-mcp",
      "args": ["--stdio"],
      "env": { "EODIA_URL": "http://localhost:4100", "EODIA_TOKEN": "eoi_…" }
    }
  }
}
```

Outils MCP : `list_datasources`, `search_schema`, `describe_table`, `list_metrics`,
`query_metric`, `list_questions`, `run_question`, `run_sql` (lecture seule) et `get_dashboard`.

### Vérifications

```bash
npx tsc --noEmit -p tsconfig.json          # dans apps/web
npx tsc -p tsconfig.json                   # dans packages/contracts et apps/mcp-view
pnpm test:server                           # cargo test --workspace (dans apps/server)
pnpm lint:server                           # cargo clippy --workspace
pnpm catalog check                         # aucune migration publiée n'a été modifiée
pnpm i18n                                  # catalogues de traduction du web et du serveur
```

## Variables d'environnement

Lues par le serveur (`apps/server/crates/base/src/config.rs`) ; les valeurs par défaut sont celles
du développement. Les fichiers `.env` puis `.env.local` de la racine du dépôt sont lus sans
écraser une variable déjà présente.

| Variable                                                | Défaut                                               | Rôle                                                                                                                                          |
| ------------------------------------------------------- | ---------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------- |
| `NODE_ENV`                                              | `development`                                        | `production` rend `SECRET_KEY` obligatoire et coupe la démo et la file de jobs intégrée par défaut                                            |
| `DATABASE_URL`                                          | `postgres://eodia:eodia@localhost:55435/eodia`       | Base PostgreSQL du catalogue                                                                                                                  |
| `DATABASE_SCHEMA`                                       | `eodia`                                              | Schéma du catalogue                                                                                                                           |
| `SECRET_KEY`                                            | clé de développement                                 | 64 caractères hexadécimaux : chiffre les secrets des sources (`openssl rand -hex 32`)                                                         |
| `TRINO_URL`                                             | `http://localhost:58080`                             | Adresse de Trino                                                                                                                              |
| `TRINO_SERVICE_USER`                                    | `eodia-service`                                      | Utilisateur Trino du service (catalogues, synchro)                                                                                            |
| `TRINO_PASSWORD`                                        | —                                                    | Mot de passe Trino, s'il en exige un                                                                                                          |
| `TRINO_LOCALHOST_ALIAS`                                 | `host.docker.internal` en dev                        | Nom par lequel Trino (en conteneur) joint `localhost`                                                                                         |
| `OPA_SECRET`                                            | `dev-opa-secret`                                     | Secret du chemin de l'endpoint OPA appelé par Trino                                                                                           |
| `PUBLIC_URL`                                            | `http://localhost:3100`                              | Adresse publique ; `https://` rend le cookie de session `Secure`                                                                              |
| `SESSION_DAYS`                                          | `14`                                                 | Durée d'une session                                                                                                                           |
| `MAX_ROWS`                                              | `2000`                                               | Lignes lues au plus par requête de l'interface                                                                                                |
| `QUERY_TIMEOUT_MS`                                      | `120000`                                             | Délai maximal d'une requête                                                                                                                   |
| `CACHE_TTL`                                             | `300`                                                | Durée du cache de résultats (secondes)                                                                                                        |
| `CACHE_STALE_TTL`                                       | `604800`                                             | Durée pendant laquelle un résultat expiré s’affiche encore, le temps d’être recalculé (secondes, `0` : jamais)                                |
| `WORKER_CONCURRENCY`                                    | `3`                                                  | Tâches menées en même temps par la file de jobs : une longue synchro ne bloque plus les autres                                                |
| `SYNC_CONCURRENCY`                                      | `4`                                                  | Requêtes lancées en même temps par une synchronisation sur sa source                                                                          |
| `SYNC_QUERY_TIMEOUT_MS`                                 | `120000`                                             | Délai d’une requête de synchronisation : au-delà, l’élément est sauté cette fois-ci et gardé tel quel                                         |
| `PASSWORD_LOGIN`                                        | `1`                                                  | `0` coupe la connexion par mot de passe (SSO seul)                                                                                            |
| `OIDC_ISSUER`                                           | —                                                    | Active le SSO OpenID Connect                                                                                                                  |
| `OIDC_CLIENT_ID` / `OIDC_CLIENT_SECRET`                 | —                                                    | Client OIDC                                                                                                                                   |
| `OIDC_LABEL`                                            | `Se connecter avec SSO`                              | Libellé du bouton                                                                                                                             |
| `OIDC_SCOPES`                                           | `openid email profile`                               | Portées demandées                                                                                                                             |
| `OIDC_ATTRIBUTE_CLAIMS`                                 | —                                                    | Claims copiés en attributs (`region,departement`), utilisables dans les règles de ligne                                                       |
| `OIDC_GROUPS_CLAIM`                                     | —                                                    | Claim portant les groupes à refléter                                                                                                          |
| `SMTP_URL` / `SMTP_FROM`                                | —                                                    | Envoi des invitations par e-mail                                                                                                              |
| `AI_PROVIDER`                                           | selon la clé présente                                | `anthropic`, `openai`, `mistral`, `openai-compatible` ou `none`                                                                               |
| `AI_API_KEY` (ou `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`) | —                                                    | Clé du fournisseur du copilot                                                                                                                 |
| `AI_MODEL`                                              | `claude-sonnet-5-5` (Anthropic)                      | Modèle du copilot                                                                                                                             |
| `AI_BASE_URL`                                           | —                                                    | Point d'accès d'un fournisseur compatible OpenAI                                                                                              |
| `AI_HOURLY_QUOTA`                                       | — (illimité)                                          | Messages du copilot par personne et par heure ; sans valeur, aucune limite                                                                    |
| `AI_PROVIDER_SSL_VERIFY`                                | `true`                                               | `false` : le certificat du fournisseur n'est pas vérifié (proxy qui re-signe, autorité interne) — ses appels seulement                        |
| `AI_OPENAI_RESPONSE_TYPE`                               | `chat`                                               | OpenAI, Mistral, compatible : `chat` (`/chat/completions`) ou `responses` (`/responses`)                                                      |
| `AI_VISION`                                             | `true`                                               | `false` : le copilot ne regarde pas l'écran (capture d'une carte ou d'un tableau de bord)                                                     |
| `DEMO`                                                  | `1` en dev, `0` en prod                              | Crée l'instance de démonstration                                                                                                              |
| `DEMO_PUBLIC`                                           | `0`                                                  | Démo ouverte à tous : entrée en un clic, connexions, droits et contenu de démo verrouillés ([docs/demo.md](docs/demo.md))                     |
| `DEMO_PG_HOST` / `DEMO_PG_PORT` / `DEMO_MONGO_URL`      | `localhost` / `55434` / `mongodb://localhost:57017/` | Où répondent les deux bases d'exemple de la démo                                                                                              |
| `INPROCESS_WORKER`                                      | `1` en dev, `0` en prod                              | Fait tourner la file de jobs dans le serveur (sinon : `eodia-server worker`)                                                                  |
| `API_PORT` / `API_HOST`                               | `4100` / `0.0.0.0`                                   | Écoute du serveur (API, OPA, MCP)                                                                                                             |
| `CATALOG_MIGRATIONS_DIR`                                | —                                                    | Dossier de migrations à lire au lieu de celles embarquées dans le binaire                                                                     |
| `API_URL`                                               | `http://localhost:4100`                              | Web (au build : relais `/api/*` et `/mcp`) : adresse du serveur                                                                               |
| `EODIA_URL` / `EODIA_TOKEN`                             | —                                                    | `eodia-mcp --stdio` : adresse de l'application et jeton                                                                                       |
| `HOST_SSO_SECRET`                                       | —                                                    | Secret partagé avec une application hôte : connexion unique par `/api/auth/host`, source posée par `PUT /api/v1/host/source` (voir plus bas) |
| `HOST_SSO_ISSUER`                                       | `host`                                               | Émetteur (`iss`) des jetons de l'hôte, audience de ceux qu'insights lui envoie                                                                 |
| `HOST_ACCESS_URL`                                       | —                                                    | Où le serveur demande les droits d'une personne sur la source de l'hôte (accès délégué)                                                            |
| `HOST_PUBLIC_URL`                                       | —                                                    | Adresse publique de l'hôte : seule autorisée à afficher insights dans un cadre (`frame-ancestors`) ; lue aussi par le web au build            |
| `INSIGHTS_BASE_PATH`                                    | —                                                    | Chemin de base (ex. `/insights`) : `basePath` du web **au build**, redirections du serveur ; `PUBLIC_URL` et `RENDER_PAGE_URL` l'incluent alors |

### Dans une application hôte : connexion unique, mode intégré, accès délégué

Une application qui affiche insights (basedb, par exemple) partage avec lui `HOST_SSO_SECRET`.

**Connexion unique.** Elle signe (HS256, `iss=HOST_SSO_ISSUER`, `aud=insights`, 15 min au plus)
un jeton qui nomme la personne : `sub` (son identifiant chez l'hôte), `email`, `name`.
`/api/auth/host?token=…&next=/chemin` ouvre une session ; le même jeton sert aussi de
`Authorization: Bearer` sur l'API et le MCP. La personne est retrouvée par son identité chez
l'hôte, sinon par son adresse, sinon créée.

**Mode intégré.** `/api/auth/host?…&embedded=1&theme=dark&lang=fr` ouvre l'interface sans sa
barre latérale ni son en-tête quand elle est affichée dans un cadre ; elle écrit à l'hôte
(`postMessage`) `{ source: 'insights', type: 'location', path }` à chaque navigation et
`{ source: 'insights', type: 'copilot', open, available }`, et suit
`{ source: 'host', type: 'navigate', path }`, `{ source: 'host', type: 'theme', theme }` et
`{ source: 'host', type: 'copilot', open }`. Pour ouvrir un schéma d'un catalogue :
`/data?catalog=<catalogue>&schema=<schéma>`, `/question/new?catalog=…&schema=…`,
`/sql?catalog=…&schema=…`.

**Source gérée et accès délégué.** L'hôte pose sa base (PostgreSQL) par
`PUT /api/v1/host/source`, d'un jeton de service (`iss=HOST_SSO_ISSUER`, `aud=insights`,
`scope=source`) :
`{ catalog, name, description?, host, port, database, ssl?, user, password, schemas: [{ schema, label? }] }`
— à son démarrage et à chaque changement ; la réponse donne `{ id, catalog, changed }`. Cette
source se règle chez l'hôte, pas ici (ni modification ni suppression), et se voit depuis
chaque espace. Son catalogue se connecte avec le rôle de service donné (structure seulement) ;
chaque requête d'une personne porte son propre rôle de lecture, que le serveur demande à l'hôte
(`POST {HOST_ACCESS_URL}`, jeton `iss=insights`, `aud=HOST_SSO_ISSUER`, `sub` = son identité
chez l'hôte), en `X-Trino-Extra-Credential`
(`user-credential-name=delegated_user`, `password-credential-name=delegated_password`) :
PostgreSQL applique lui-même colonnes et règles de lignes. La réponse
`{ user, password, ttl_seconds, schemas: [{ schema, label?, tables: { table: [colonnes] } }] }`
(404 : personne inconnue) fixe aussi les schémas, tables et colonnes visibles ; les règles de
groupes d'insights ne s'y ajoutent pas. Sans identité chez l'hôte, ou l'hôte injoignable : la
source est invisible, les autres non.

### Sous un chemin (`INSIGHTS_BASE_PATH`)

Le web se construit avec `INSIGHTS_BASE_PATH=/insights` (et `HOST_PUBLIC_URL` le cas échéant) :
ses pages répondent sous `/insights/…`, et il relaie lui-même `/insights/api/*` vers
`{API_URL}/api/*` et `/insights/mcp` vers le MCP. Le serveur répond toujours sous `/api` (sans le
préfixe) ; elle lit `INSIGHTS_BASE_PATH` à l'exécution pour ses redirections. En frontal, au choix :

```caddy
# Tout vers le web, qui relaie l'API (le plus simple) :
handle /insights* {
  reverse_proxy web:3100
}
# Ou le serveur en direct (flux SSE et gros envois sans passer par Next) — préfixe retiré :
handle /insights/api/* {
  uri strip_prefix /insights
  reverse_proxy server:4100
}
handle /insights* {
  reverse_proxy web:3100
}
```

Ne retirez pas le préfixe devant le web : Next l'attend (`basePath`). `PUBLIC_URL` vaut alors
`https://exemple.fr/insights`.

## Production

Une image unique (`Dockerfile`, construction en plusieurs étapes : le binaire Rust compilé en
croisé, puis `next build` en sortie autonome, `standalone`) contient le serveur et le web ;
l'argument du conteneur choisit le rôle : `server` (API, OPA, MCP sur `/mcp`, et la file de jobs
avec `INPROCESS_WORKER=1`), `worker` (la file seule), `web`, `mcp` (facultatif : le MCP seul,
port 4200, devant le serveur d'`API_URL`), ou `all` (serveur avec sa file + web dans un seul
conteneur, sous un petit superviseur). `api`, le rôle d'avant la 0.7, lance `server` : un compose
de la 0.6 tourne tel quel (mêmes ports, même `OPA_URL`).

`docker-compose.prod.yml` assemble l'ensemble : PostgreSQL du catalogue, Trino (configuration de
`docker/trino/etc`, OPA pointé sur `http://server:4100/internal/opa/<secret>`), server, web et
Caddy en frontal (HTTPS automatique, `docker/Caddyfile`).

```bash
cat > .env <<'EOF'
DOMAIN=bi.exemple.fr
SECRET_KEY=<openssl rand -hex 32>
OPA_SECRET=<openssl rand -hex 24>
DB_PASSWORD=<mot de passe fort>
EOF
docker compose -f docker-compose.prod.yml up -d --build
```

Puis ouvrez `https://bi.exemple.fr` : le premier écran crée le compte administrateur. Toutes les
variables facultatives sont listées en tête de `docker-compose.prod.yml`. L'endpoint OPA n'est
pas exposé par Caddy : seul Trino l'appelle, sur le réseau Docker. Gardez `SECRET_KEY` en
lieu sûr : sans elle, les mots de passe des sources ne sont plus lisibles.

### Démo publique

`docker-compose.demo.yml` monte une démo ouverte à tous — Maison Arvor, une boutique en ligne
fictive, trois ans d'historique sur PostgreSQL et MongoDB, six tableaux de bord —, remise à zéro
chaque nuit par `scripts/demo-reset.sh`. Voir [docs/demo.md](docs/demo.md).

## Organisation du dépôt

```
apps/
  server/     le serveur Rust (workspace cargo) : REST /api/v1, authentification, pages
              publiques, endpoint OPA, MCP, file de jobs — voir apps/server/README.md
    crates/     base, contracts, query, content, sources, admin, delivery, ai, mcp, server
    migrations/ migrations SQL numérotées et scellées du catalogue (embarquées dans le binaire)
  web/        Next.js (App Router), React 19, Tailwind v4, shadcn/ui
  mcp-view/   la vue MCP (graphique ECharts) : construit les ressources que le serveur embarque
packages/
  contracts/  types et schémas zod partagés avec le web
docker/       configuration Trino, données de démo, Caddyfile, point d'entrée de l'image
scripts/      catalog.mjs (migrations du catalogue)
tooling/      i18n : extraction et contrôle des catalogues de traduction
docs/         PLAN.md : décisions et phasage
```

Le web consomme `@eodia/contracts` en sources TypeScript (`exports: ./src/index.ts`) ; le serveur
se construit avec cargo (`pnpm build:server`).

### Migrations du catalogue

```bash
pnpm catalog new ajout_des_rappels   # crée apps/server/migrations/NNNN_ajout_des_rappels.sql
pnpm catalog status                  # scellée ou non
eodia-server catalog                 # appliquée ou non (lit DATABASE_URL) ; échoue si une scellée a changé
pnpm catalog seal 0.2.0              # à la publication : fige les migrations non scellées
pnpm catalog check [--release]       # échoue si une migration scellée a changé
```

Une migration publiée ne se modifie jamais : les installations ont noté sa somme de contrôle
et refusent de démarrer si elle change. La correction va dans la migration suivante. Les
migrations sont embarquées dans le binaire à la compilation (`crates/base/build.rs`) :
reconstruisez le serveur après en avoir ajouté une.

## Espaces

Une instance se découpe en **espaces** — les équipes, les filiales d'une même entreprise. Chaque
espace a ses sources, ses dossiers et leur contenu, ses groupes et leurs droits, ses extraits SQL,
ses liens et ses jetons ; les personnes sont celles de l'instance et appartiennent à un ou
plusieurs espaces, comme membres ou administrateurs. En haut de la barre latérale, le sélecteur
passe de l'un à l'autre ; un lien vers un élément d'un autre de vos espaces y bascule de lui-même.

- **Une source se partage**, en lecture, avec d'autres espaces : chacun la lit sous les droits de
  ses propres groupes ; sa connexion, sa synchronisation et ses descriptions restent gérées dans
  son espace.
- **Le cloisonnement est dans Trino** : chaque requête s'exécute « dans » un espace (l'identité
  transmise à Trino est `personne@espace`) et le point de décision n'y laisse lire que les sources
  de l'espace et celles qu'on lui partage — pour ses administrateurs aussi, et en SQL libre.
- **Les administrateurs de l'instance** (groupe « Administrateurs ») créent les espaces et les
  voient tous ; ceux d'un espace en gèrent les membres, les groupes et les droits.
- L'existant d'une instance antérieure rejoint l'espace « Principal » (migration 0004).

## Modèle de sécurité

- **Identité de bout en bout.** Chaque requête de données part vers Trino sous l'identité de la
  personne (ou du propriétaire du jeton), dans son espace. Trino demande à l'endpoint OPA du
  serveur ce qu'elle peut lire ; les décisions viennent d'une fonction pure et testée
  (`apps/server/crates/base/src/decide.rs`).
- **Données** : accès par groupe à une source, un schéma ou une table ; niveau de requête par
  source (aucune, éditeur visuel, SQL) ; SQL natif réservé à qui n'a aucune restriction sur la
  source.
- **Colonnes** : cachées (absentes) ou masquées (valeur remplacée par Trino).
- **Lignes** : règles par groupe, éventuellement fondées sur les attributs de la personne
  (`region = {{user.region}}`), traduites en filtres de ligne Trino ; un attribut absent ferme
  l'accès plutôt que de l'ouvrir.
- **Contenu** : droits par dossier (lecture, modification, gestion), partages d'éléments, liens
  publics et intégration signée qui s'exécutent sous une identité dédiée.
- **Sessions et jetons** : cookie `httpOnly` `SameSite=Lax`, toute écriture exige l'en-tête
  `X-Eodia-Csrf: 1`. Les jetons d'intégration `eoi_…` portent les droits de leur propriétaire,
  sont limités à leurs surfaces (`rest`, `mcp`), révocables et éventuellement datés.
- **Secrets** : les identifiants des sources sont chiffrés en AES-256-GCM avec `SECRET_KEY` ;
  Trino ne garde rien sur disque (`catalog.store=memory`).
- **Audit** : échecs de connexion, changements de droits, sources, jetons, partages, liens et
  secrets d'intégration sont journalisés.

## Licence

eodia insights est distribué sous licence [GNU AGPL v3 ou ultérieure](LICENSE). Si vous le
modifiez et l'offrez comme service en réseau, vous devez en publier les sources modifiées.
