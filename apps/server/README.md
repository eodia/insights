# eodia-server : le serveur d'eodia insights

Le back-end d'eodia insights, en Rust (axum + tokio) : un binaire, `eodia-server`, qui sert
l'API REST (`/api/*`), l'authentification, les pages publiques, le point de décision OPA que
Trino interroge (`/internal/opa/<secret>/…`), le serveur MCP (`/mcp`) et la file de jobs. Le web
Next.js (`apps/web`) lui parle en HTTP ; `packages/contracts` (TypeScript) reste partagé avec le
web, et son équivalent serde est le crate `contracts`.

```
web :3100 ──/api/*, /mcp──► eodia-server :4100 ──► Postgres catalogue (schéma eodia)
                                              └──► Trino (X-Trino-User = la personne)
client MCP ──/mcp (Bearer eoi_…)──► eodia-server :4100 ──(en mémoire)──► /api/* du même serveur
Trino ──OPA──► eodia-server /internal/opa/<secret>/{allow,batch,row-filters,column-masks}
```

Ce serveur est le portage, à l'identique, de l'ancien back Node (`apps/api`, `apps/worker`,
`apps/mcp`, `packages/core`, `compiler`, `drivers`, `engine`, `catalog-schema`), supprimé une
fois la parité atteinte (voir « Historique de la migration »). Les commentaires des crates citent
encore les fichiers TypeScript d'origine (`packages/core/src/…`) : ils renvoient à l'historique
git.

## La sécurité ne se contourne pas

- Toute requête de données passe par **Trino**, sous l'identité de la personne (`X-Trino-User`) :
  `eodia_query::engine` (`run_query`, `run_question`, `run_card`), qui s'appuie sur
  `eodia_base::trino` (`run`, `run_statement(st, Statement::new(sql, user))`). Jamais d'accès
  direct à une source pour des données (les pilotes natifs ne servent qu'au test de connexion et
  à l'introspection). Une intégration signée s'exécute sous `actor.data_user`.
- Les droits se décident **uniquement** dans `base/src/decide.rs` (pur, testé) et sont servis à
  Trino par `base/src/opa.rs`. Ils sont lus dans le catalogue (`snapshot.rs`), gardés 30 s au
  plus, et rechargés aussitôt après une écriture de droits (`st.changed()`).
- CSRF (`x-eodia-csrf: 1` sur toute écriture), cookie de session `httpOnly`, hachage scrypt,
  jetons Bearer `eoi_…` limités à leurs surfaces, espace (`x-eodia-workspace`).
- **Sources déléguées à leur hôte** (`base/src/host.rs`) : les droits d'une personne de l'hôte
  sont demandés à l'hôte (`HOST_ACCESS_URL`), avec un cache, puis lus par `decide.rs`
  (`snapshot.delegated`) ; ses jetons passent à Trino en *extra credentials*. Sans réponse de
  l'hôte, tout est refusé (fail-closed). L'ancien lecteur `BASEDB_URL` (`base/src/basedb.rs`)
  reste inerte tant que `BASEDB_URL` n'est pas défini.

## Le workspace

| Crate | Rôle |
|---|---|
| `crates/base` (`eodia_base`) | Le socle partagé : `config`, `state` (pool Postgres, clients HTTP/HTTPS, `st.ext::<T>()`), `trino` (protocole complet, annulation), `snapshot`, `decide`, `opa`, `actor` (session, Bearer, espace, hôte), `layers` (CSRF, langue, en-têtes), `limits` (taille des corps), `error` (`AppError`, JSON `{error:{code,message,…}}`), `i18n` fr/en/es (`i18n/<code>.json`), `extract` (validation des corps), `audit`, `crypto` (secrets des sources), `db`, `jsnum`/`rows` (nombres et lignes comme JSON/JS), `cache` (résultats), `jobs` (file + worker), `mailer` (SMTP), `users`, `workspaces`, `migrate` (migrations embarquées), `app` (assemblage), `testing` |
| `crates/contracts` (`eodia_contracts`) | Port serde de `packages/contracts/src` : types, validations zod → `validate`, noms JSON identiques. `tools/gen-constants.mts` régénère les constantes depuis le TS et `tools/zod-cases.mts` produit les cas de parité zod (`tsx`) |
| `crates/query` | Compilateur (`compiler::*` : requête du builder → SQL Trino, règles de ligne), moteur (`engine` : `run_query`, `run_question`, `run_card`, cache frais/périmé, préchargement), exports CSV/JSON/XLSX, historique et performance, suggestions d'accueil |
| `crates/content` | Questions, tableaux de bord, dossiers, recherche, favoris, thèmes, commentaires, versions, modèles, métriques, extraits… |
| `crates/sources` | Sources de données, pilotes natifs (test, introspection), synchro, vues, schémas, colonnes, view-owners, source de l'hôte |
| `crates/admin` | Authentification (`auth`, `account`, `oidc`), administration (`people`, `perms`, `settings`), espaces (`spaces`), démarrage (`start` : catalogues Trino, instance `DEMO=1`), contenu de démonstration (`demo`, job `demo_content`) |
| `crates/delivery` | Abonnements, alertes, canaux e-mail / Teams / Slack, rendu PDF/PNG par Gotenberg, résumé chiffré, liens de partage, liens publics et intégrations signées |
| `crates/ai` | Copilote (SSE, outils, pièces jointes dont PDF), conversations, résumés de cartes, explications, conseils de performance ; fournisseurs Anthropic et compatibles OpenAI |
| `crates/mcp` (`eodia_mcp`, bin `eodia-mcp`) | Le serveur MCP : protocole, Streamable HTTP et stdio, les 12 outils, la vue MCP Apps `ui://eodia/chart.html` et l'image PNG des graphiques (ECharts dans QuickJS, puis resvg). Monté sur `/mcp` dans `eodia-server`, ou autonome |
| `crates/server` (bin `eodia-server`, et `eodia-load` pour les mesures) | Assemble les routeurs et les jobs des domaines ; sous-commandes `worker` et `catalog` |

Graphe des dépendances (acyclique) :

```
base ← contracts
content  ← base
sources  ← base
query    ← content, sources
admin    ← content, sources
delivery ← query, content, admin
ai       ← query, content, sources, delivery (résumé d'une carte par lien public)
mcp      ← base, contracts (parle à l'API par son routeur ou en HTTP, jamais à un domaine)
server   ← tous
```

Un crate ne dépend **jamais** d'un crate situé au-dessus de lui ; un service commun descend dans
`base`. Chaque domaine expose `routes()` et `jobs()` ; deux crates qui déclarent la même route ou
le même type de job font échouer `cargo test -p eodia-server` (`domains_merge_without_conflict`).
Une route inconnue de `/api/*` passe par les mêmes couches (jeton, CSRF, garde de démo) puis
rend `404 Not Found` en texte.

## Démarrage

`eodia-server` (`server/src/main.rs`) :

1. joue les migrations du catalogue (`migrate`, sous verrou ; refuse de démarrer si une migration
   scellée a changé) ;
2. **écoute** (`API_HOST:API_PORT`, `0.0.0.0:4100`) — avant de parler à Trino, qui interroge
   l'OPA pour chaque requête, y compris celles du service ;
3. charge l'instantané des droits, puis `admin::start` : attend Trino, recrée les catalogues
   Trino manquants, crée l'instance de démonstration (`DEMO=1`, catalogue sans personne) ;
4. lance la file de jobs si `INPROCESS_WORKER=1` (défaut en développement).

`eodia-server worker` ne fait tourner que la file (migrations et `start` compris) ; il ne prend
que les types de jobs qu'il connaît (`claim` filtre sur `kind`). Les tâches périodiques
(`every_tick`) : synchros planifiées et catalogues (`sources`), vues (5 min), purge du cache
(1 min) et préchauffage (15 min) (`query`), abonnements, alertes (1 min) et purge des envois (6 h)
(`delivery`).

## Construire et lancer

Prérequis : Rust stable. Sous Windows, sans Visual Studio :

- toolchain `stable-x86_64-pc-windows-gnu` (rustup) ;
- **WinLibs** MinGW-w64 UCRT dans `%LOCALAPPDATA%\mingw64` (`.cargo/config.toml` y désigne
  `gcc` comme éditeur de liens ; il n'est lu que depuis `apps/server`).

```powershell
cd apps\server
$env:PATH = "$env:LOCALAPPDATA\mingw64\bin;$env:USERPROFILE\.cargo\bin;$env:PATH"
cargo run --release -p eodia-server        # écoute sur :4100 (ou `pnpm dev:server` à la racine)
cargo build --release -p eodia-server      # target\release\eodia-server.exe (`pnpm build:server`)
cargo test --workspace                     # catalogue :55435 et Trino :58080 requis pour les tests d'intégration
cargo clippy --workspace                   # `pnpm lint:server`
```

Cargo écrit sa progression sur stderr : PowerShell peut signaler un échec alors que tout va
bien. Fiez-vous à `Finished` et à `test result`.

Le web relaie `/api/*` et `/mcp` vers `API_URL` (`apps/web/next.config.ts`,
`http://localhost:4100` par défaut). Trino joint l'OPA par `OPA_URL` (`docker-compose.yml` :
`http://host.docker.internal:4100/internal/opa/dev-opa-secret`) ; le secret doit être
`OPA_SECRET`. Après un changement : `docker compose up -d trino` (Trino ne lit son
environnement qu'au démarrage), puis vérifiez une requête en analyste (lignes filtrées,
e-mails masqués).

En image Docker (`Dockerfile` à la racine), le serveur est construit dans une étape
`rust:slim-bookworm` qui tourne sur la plateforme de la construction et compile **en croisé**
pour la cible (`x86_64-` / `aarch64-unknown-linux-gnu`, gcc croisé de Debian pour le C de ring
et de QuickJS) : l'image arm64 ne compile rien sous émulation. Les binaires `eodia-server` et
`eodia-mcp` sont copiés dans `/usr/local/bin` de l'image finale (rôles `server` — alias `api` —,
`worker`, `mcp`, `all` : voir `docker/entrypoint.sh`).

### Migrations du catalogue

Les migrations sont dans `migrations/` (`NNNN_nom.sql` + `sealed.json`), **embarquées dans le
binaire** à la compilation (`crates/base/build.rs`) : reconstruisez après en avoir ajouté une.
`CATALOG_MIGRATIONS_DIR` fait lire un autre dossier à l'exécution.

```powershell
pnpm catalog new ajout_des_rappels     # crée migrations/NNNN_ajout_des_rappels.sql (rejouable : IF NOT EXISTS)
pnpm catalog check                     # aucune migration scellée n'a changé (aussi dans `pnpm lint`)
pnpm catalog seal 0.2.0                # à la publication
eodia-server catalog                   # scellées, appliquées au catalogue (DATABASE_URL) ; code 1 si une scellée a changé
```

Ne modifiez **jamais** une migration scellée : les installations ont noté sa somme de contrôle
et refusent de démarrer si elle change. La table de suivi est celle de l'ancien Node : une base
existante continue telle quelle.

### Traductions

Les messages restent en français dans le code (`AppError::new(code, "…")`) ; leurs traductions
sont dans `crates/base/i18n/en.json` et `es.json`, embarquées (`include_str!`). `pnpm i18n` les
contrôle (`tooling/i18n/extract-api.mjs` : messages des crates, `{1}`… pour ce que `format!`
calcule).

### MCP

Le MCP est servi par `eodia-server` sur `/mcp` (même port que l'API) : `http://<hôte>:4100/mcp`
(ou l'URL publique du web suivie de `/mcp`), en-tête `Authorization: Bearer eoi_…`. Les outils
appellent l'API **en mémoire** (le routeur, avec le jeton de la personne et
`x-eodia-surface: mcp`) : mêmes contrôles d'identité, de droits et de Trino qu'en HTTP.

Le binaire `eodia-mcp` sert le même MCP seul, devant une API distante, ou en stdio :

```powershell
cargo run --release -p eodia-mcp                                           # http://localhost:4200/mcp, API_URL (défaut :4100)
$env:EODIA_TOKEN = "eoi_…"; cargo run --release -p eodia-mcp -- --stdio   # stdio, EODIA_URL (défaut :4100)
```

Ressources embarquées (`crates/mcp/assets`) :

- `chart.html` (la vue MCP Apps), `render.js` (ECharts et les graphiques du web, empaquetés
  pour QuickJS avec les polyfills `Intl` de FormatJS) et `Geist-Regular.ttf` (la police du PNG) :
  produits par `apps/mcp-view` — après une modification de la vue ou des graphiques du web,
  `pnpm build:mcp-view` à la racine, puis recompilez ;
- `tools.json` : noms, descriptions et schémas d'entrée des outils.

### Variables d'environnement

La configuration (`crates/base/src/config.rs`) lit `.env` puis `.env.local` à la racine du dépôt
(trouvée grâce à `pnpm-workspace.yaml`), sans écraser une variable déjà définie :
`DATABASE_URL`, `DATABASE_SCHEMA`, `TRINO_URL`, `TRINO_SERVICE_USER`, `TRINO_PASSWORD`,
`OPA_SECRET`, `SECRET_KEY`, `SESSION_DAYS`, `MAX_ROWS`, `QUERY_TIMEOUT_MS`, `CACHE_TTL`,
`CACHE_STALE_TTL`, `PASSWORD_LOGIN`, `PUBLIC_URL`, `INSIGHTS_BASE_PATH`, `DEMO*`, `OIDC_*`,
`HOST_*`, `BASEDB_*`, `AI_*`, `SMTP_URL`, `SMTP_FROM`, `RENDER_*`, `SYNC_*`,
`WORKER_CONCURRENCY`, `INPROCESS_WORKER`… (voir le `README.md` racine et `.env.example`).

| Variable | Défaut |
|---|---|
| `API_PORT` / `API_HOST` | `4100` / `0.0.0.0` |
| `CATALOG_MIGRATIONS_DIR` | aucune : les migrations embarquées |
| `PUBLIC_URL` / `EODIA_URL` (liens « ouvrir dans eodia » des outils MCP) | vide |
| `MCP_PORT` / `MCP_HOST` (binaire `eodia-mcp`) | `4200` / `0.0.0.0` |
| `API_URL` (binaire `eodia-mcp` en HTTP, sinon `EODIA_URL`) | `http://localhost:4100` |
| `EODIA_URL` / `EODIA_TOKEN` (`eodia-mcp --stdio`) | `http://localhost:4100` / obligatoire |

## Tests et vérifications

- `cargo test --workspace` : tests unitaires (dont `decide.rs`, `opa.rs`, le compilateur, zod) et
  tests d'intégration `crates/<crate>/tests/*.rs`, montés sur la vraie application
  (`eodia_base::testing::test_app(eodia_<crate>::routes())`, qui saute proprement si le catalogue
  ne répond pas). Le catalogue est **celui de la développeuse** : jamais de `cache_clear`, de
  suppression globale ni de modification de droits existants ; créez vos objets puis
  supprimez-les ; planifiez les jobs de test dans le futur (`run_after`).
- `cargo test -p eodia-query --test compiler_parity` : le SQL du compilateur contre celui de
  l'ancien `@eodia/compiler`, **4564/4564** cas enregistrés (`compiler_cases.json`).
- Sécurité, sur la même requête de comptage de `clients` (`crates/query/tests/run.rs`) :
  `admin` obtient `[16000, 13, "zoe.vincent2518@exemple.fr"]`, `analyste`
  `[1514, 1, "zo•••"]` (filtre de lignes sur la région, e-mail masqué).
- Banc de non-régression (`bench/`, Node.js) : `node bench\parity.mjs --golden [scénarios…]`
  rejoue les scénarios `bench/scenarios/*.json` contre ce serveur (`RUST_URL`, défaut `:4100`)
  et les compare aux réponses enregistrées de l'ancien Node (`bench/golden/<scénario>.json` :
  `socle`, `query`, `content`, `sources`, `delegated`). Les étapes dont la réponse dépend du
  moment (contenus récents, compteurs, refus mémorisés de `view-owners`) peuvent s'en écarter
  sans régression. `-v` affiche les corps, `--only <regex>` filtre les étapes.
- `node bench\cancel.mjs` : annulation par la route et par la déconnexion du client
  (`USER_CANCELED` dans Trino). `target\release\eodia-load.exe` : mesure de charge.

### Conventions de code

- **Ordre de validation** : le corps est validé **avant** l'identité. Prenez `MaybeActor` et le
  corps validé (`Valid<T>`, `ValidJson::read`), puis `actor.required()?`, puis
  `require_right` / `require_admin` / `require_instance_admin`.
- Erreurs par `AppError` (`ApiResult`), messages en français traduits par `base::i18n`.
- Base de données : `let c = st.db().await?;` puis les helpers `db::*` ; `prepare_cached` pour les
  requêtes fréquentes (les requêtes préparées sont gardées par connexion : après une nouvelle
  migration, redémarrez le serveur).
- Après une écriture qui touche aux droits : `st.changed()`.
- `st.ext::<T>()` pour un état partagé par type (caches, LRU) sans toucher à `AppState`.
- Services du socle : `cache`, `jobs` (`enqueue`, `Jobs::handle`, `every_tick`, `Progress`),
  `mailer`, `users::summary_of`, `audit`, `crypto`, `workspaces`, `trino`, `i18n`.
- `state::https_client()` pour les appels HTTPS sortants : rustls + ring, racines du magasin
  système (Windows compris, donc derrière un proxy qui re-signe).
- Corps limités à 16 Mo, 80 Mo pour `/api/v1/copilot` (`limits.rs`).

## Historique de la migration

Le serveur a été écrit lot par lot (`content`, `sources`, `query`, `admin`, `delivery`, `ai`,
`mcp`, `server`) à côté de l'API Node, d'abord derrière un relais (*strangler*) puis seul, chaque
route validée par le banc de parité (mêmes requêtes rejouées sur les deux serveurs, même
catalogue). Résultats avant la suppression de Node, **0 différence** une fois Trino basculé sur
l'OPA du serveur Rust :

| Vérification | Résultat |
|---|---|
| scénarios `socle`, `admin`, `content`, `sources`, `query`, `delegated`, `delivery` | 33, 174, 184, 82, 81, 45, 95 étapes identiques |
| `ai` (fournisseurs Anthropic et OpenAI simulés, `bench/ai-mock.mjs`) | 114/114 et 114/114 ; requêtes au fournisseur 84/84 et 76/76 |
| MCP (HTTP, stdio, 76 PNG comparés au pixel) | 306/306 |
| e-mails et rendus de la diffusion | 8/8 |
| OPA (`allow`, `batch`, `row-filters`, `column-masks`) | 11/11 |
| job `demo_content` ; seed `DEMO=1` sur deux bases vides | 28/28 et 25/25 tables |
| compilateur | 4564/4564 cas |

Après le déplacement dans `apps/server` et avant la suppression de Node : 422/425 étapes
identiques sur `socle`, `query`, `content`, `sources`, `delegated` (les 3 écarts : `refused` de
`view-owners`, l'état en mémoire de l'OPA que Trino interroge). Les réponses de Node ont alors
été enregistrées (`bench/golden`). Les scripts `compare.mjs`, `bench.mjs`, `opa.mjs`,
`delivery-mail.mjs`, `mcp-parity.mjs` et `demo-parity.mts` comparaient les deux serveurs : ils
exigent l'ancien back Node (historique git) et ne servent plus qu'à titre de référence.

Mesures (POC, ms, Windows) : OPA `allow` sous 32 clients, 24 263 req/s contre 2 579 pour Node ;
`GET /api/v1/me`, p50 2,2 contre 6,6 ; requête de 100 lignes, 52 req/s contre 33 (Trino reste le
goulot : ~94 % du temps). Mémoire de travail : ~30 Mo contre 225 Mo.

## Limites et points d'attention

- Écarts volontaires avec l'ancien Node : un JSON mal formé renvoie 400 (et non 500) ; l'import
  d'une configuration collée ignore les clés inconnues ; corps limités (voir plus haut).
- `PUT /api/v1/host/source` répond `{error:{code,message}}` en français, sans `ref` ni
  traduction (la couche `finish` laisse ce chemin intact).
- query : `Date.parse` (filtres de date de l'export XLSX) et `localeCompare` (empreinte des droits)
  sont des approximations fidèles sur les cas testés.
- sources, Oracle : l'introspection native lit le dictionnaire (`ALL_TAB_COMMENTS`,
  `ALL_CONSTRAINTS`…) **par Trino**, dans le catalogue de la source ; non testé faute de base
  Oracle (ni Snowflake, ni SQL Server, ni MySQL). Valeurs : `ORDER BY count DESC` laisse Trino
  ordonner les ex æquo, les `position` peuvent varier d'une synchro à l'autre.
- admin : le job `demo_content` (`admin/src/demo.rs`) rejoue une **trace** de l'ancien
  `demoContent` (`admin/src/demo.json`, désormais la source de vérité) avec les mêmes requêtes
  SQL. OIDC testé contre un fournisseur simulé (`crates/admin/tests/oidc.rs`) : RS/PS 256-512,
  ES256/384 et EdDSA vérifiés ; ES512 et ES256K refusés.
- ai : requêtes au fournisseur identiques à celles des SDK Node (`x-stainless-*`, relances),
  testées contre les fournisseurs simulés seulement. Pièces jointes PDF : port de l'extraction de
  pdf.js (`crates/ai/src/pdf`), identique sur 134/134 PDF de test ; pas de bidi, ni de CFF intégré,
  ni de CMap prédéfinies autres qu'`Identity-H/V`.
- mcp : protocole du SDK 1.32 (versions `2025-11-25` à `2024-10-07`), sans session. Monté dans
  `eodia-server`, `/mcp` n'a pas de `/health` à lui et la politique `frame-ancestors` ne s'y
  applique pas.
- delivery : PDF/PNG par Gotenberg (`RENDER_URL`), e-mails par `lettre` (messages d'erreur SMTP
  de lettre) ; webhooks Teams et Slack jamais testés contre un vrai service. L'intégration signée
  ajoute son visiteur virtuel à l'instantané : Trino doit interroger l'OPA de ce serveur.
- `sources`, view-owners : `refused` liste les refus de l'OPA de ce serveur depuis son démarrage
  (état en mémoire).