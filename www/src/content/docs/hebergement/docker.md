---
title: Docker
description: L’image unique d’eodia insights, ses rôles, et les services du déploiement de production.
---

eodia insights se construit en **une seule image** à partir du `Dockerfile` du dépôt ; elle est
publiée sur Docker Hub sous le nom `eodia/insights`. Elle contient le serveur — un binaire Rust,
`eodia-server`, qui sert l’API, l’endpoint OPA de Trino, le MCP et la file de jobs — et
l’interface ; l’argument donné au conteneur choisit ce qu’il fait tourner.
`docker-compose.prod.yml` assemble cette image avec PostgreSQL, Trino et Caddy. Toute la
configuration passe par des [variables d’environnement](/insights/hebergement/variables/).

:::tip[Vous venez d’une version antérieure ?]
Depuis la 0.7, un seul serveur, sur le port 4100 comme l’ancienne API, remplace l’API, le worker
et le serveur MCP : voir [Passer à la 0.7](/insights/hebergement/passer-a-la-0-7/).
:::

## L’image

```bash
docker build -t eodia-insights .
```

Elle repose sur Node 22 (pour l’interface) et Debian Bookworm, tourne sous l’utilisateur `node`,
et lance ses processus sous `tini`. Le serveur est compilé à part, en Rust, et copié dans
`/usr/local/bin` (`eodia-server`, et `eodia-mcp`, le MCP autonome, en HTTP ou en stdio) ;
l’interface est compilée par `next build` en sortie autonome. L’image est construite pour
`linux/amd64` et `linux/arm64`.

| Rôle | Commande | Port | Ce qu’il fait |
|---|---|---|---|
| `server` | `docker run eodia-insights server` | 4100 | REST `/api/v1`, authentification, pages publiques, endpoint OPA interne, MCP sur `/mcp` ; la file de jobs avec `INPROCESS_WORKER=1` |
| `web` | `docker run eodia-insights web` | 3100 | l’interface Next.js |
| `worker` | `docker run eodia-insights worker` | — | la file de jobs seule : synchronisations, préchauffage des tableaux de bord, abonnements |
| `mcp` | `docker run eodia-insights mcp` | 4200 | facultatif : le MCP seul (`eodia-mcp`, port `MCP_PORT`), qui relaie à l’API d’`API_URL` ; le serveur sert déjà `/mcp` |
| `all` (défaut) | `docker run eodia-insights` | 3100, 4100 | `server` (avec sa file de jobs) et `web` dans un seul conteneur |

Le rôle `api` des versions antérieures est encore accepté, comme synonyme de `server`.

En mode `all`, un petit superviseur lance les deux processus, préfixe leurs journaux
(`[server]`, `[web]`), relaie l’arrêt, et **arrête tout le conteneur dès que l’un d’eux
meurt** : l’orchestrateur le relance alors entier plutôt que de laisser tourner une instance à
moitié vivante. Il fait tourner la file de jobs dans le serveur (`INPROCESS_WORKER=1`, sauf
valeur contraire). L’interface relaie `/api/*` et `/mcp` au serveur : l’adresse affichée dans
« API et MCP » répond sans proxy devant.

:::caution[Le rôle `server` seul ne fait pas tourner les jobs par défaut]
L’image est en `NODE_ENV=production`, où `INPROCESS_WORKER` vaut `0`. Un conteneur `server`
lancé seul doit donc recevoir `INPROCESS_WORKER=1`, ou être accompagné d’un conteneur `worker` ;
sinon les synchronisations, le préchauffage et les abonnements restent en attente.
:::

:::note[`API_URL` est figé au build]
L’interface relaie `/api/*` et `/mcp` vers le serveur, à l’adresse `API_URL` lue **au build**
(défaut : `http://127.0.0.1:4100`, ce qui convient au mode `all`). Derrière Caddy, `/api/*` et
`/mcp` vont directement au serveur et ce relais ne sert pas. Pour une autre disposition :

```bash
docker build --build-arg API_URL=http://server:4100 -t eodia-insights .
```
:::

## Le déploiement de production

`docker-compose.prod.yml` fait tourner un service par rôle :

| Service | Image | Rôle |
|---|---|---|
| `catalog` | `postgres:17-alpine` | le catalogue de l’application (volume `catalog-data`) |
| `trino` | `trinodb/trino:483` | le moteur ; ses autorisations sont demandées au serveur |
| `server` | `eodia-insights` | l’API, l’endpoint OPA, le MCP et la file de jobs (`INPROCESS_WORKER=1`) ; applique les migrations au démarrage |
| `web` | `eodia-insights` | l’interface |
| `render` | `gotenberg/gotenberg:8.20.1` | facultatif (profil `render`) : les abonnements en PDF ou en image |
| `caddy` | `caddy:2-alpine` | HTTPS automatique, ports 80 et 443 (volumes `caddy-data`, `caddy-config`) |

L’ordre de démarrage compte : le serveur attend le catalogue, mais **pas** Trino — il doit
écouter avant que Trino ne l’interroge. L’interface attend que le serveur réponde à sa
vérification de santé (`/api/health`, port 4100).

```bash
docker compose -f docker-compose.prod.yml up -d --build    # construire et démarrer
docker compose -f docker-compose.prod.yml logs -f server   # suivre le serveur
docker compose -f docker-compose.prod.yml ps               # état et santé des services
docker compose -f docker-compose.prod.yml down             # arrêter (les volumes restent)
```

`IMAGE` choisit l’image utilisée (défaut `eodia-insights:latest`) ; pour l’image publiée,
`IMAGE=eodia/insights:0.8.0` par exemple. En production, épinglez une version exacte plutôt que
`latest`.

### Trino

Trino lit trois fichiers de `docker/trino/etc`, montés en lecture seule :

| Fichier | Contenu |
|---|---|
| `config.properties` | un coordinateur qui est aussi worker ; catalogues dynamiques (`catalog.management=dynamic`) gardés en mémoire (`catalog.store=memory`) ; 1 Go de mémoire par requête |
| `access-control.properties` | le contrôle d’accès `opa`, pointé sur le serveur (`${ENV:OPA_URL}`) : `/allow`, `/batch`, `/row-filters`, `/column-masks` |
| `jvm.config` | les options de la JVM, dont 2 Go de tas (`-Xmx2G`) |

Trino ne garde **rien** sur disque : l’application est la source de vérité. Elle recrée les
catalogues de toutes les sources à son démarrage, lors des tâches périodiques de la file de jobs
(au plus une fois par minute) s’il en manque, et dès qu’une requête trouve un catalogue absent.
Un redémarrage de Trino se répare donc seul.

L’adresse de l’endpoint OPA vient de `OPA_URL`, que le compose construit :
`http://server:4100/internal/opa/${OPA_SECRET}`. Le nom d’hôte est celui du service qui fait
tourner le serveur : dans une pile en mode `all` (un seul service `insights`, par exemple), ce
sera `http://insights:4100/internal/opa/${OPA_SECRET}`. Après un changement, recréez Trino
(`docker compose up -d trino`) : il ne lit son environnement qu’au démarrage.

### Caddy

`docker/Caddyfile` sert `DOMAIN` en HTTPS (Let’s Encrypt ; `ACME_EMAIL` en contact),
compresse les réponses, pose HSTS et quelques en-têtes de sécurité, puis répartit :

| Chemin | Vers |
|---|---|
| `/api/*` | `server:4100`, sans tampon (le copilot et la progression des synchronisations parlent en SSE) |
| `/mcp*` | `server:4100`, sans tampon |
| `/internal/*` | réponse 404 : l’endpoint OPA n’est jamais exposé |
| le reste | `web:3100` |

## Plusieurs workers

Les jobs vivent dans le catalogue PostgreSQL. Plusieurs processus peuvent les faire tourner
ensemble — le serveur avec `INPROCESS_WORKER=1`, et autant de conteneurs `worker` que voulu :
chacun prend les siens par `FOR UPDATE SKIP LOCKED`, et un job dont le worker s’est arrêté est
repris par un autre. Les migrations sont appliquées par le premier processus qui démarre,
serveur ou worker, sous un verrou.

## Sauvegarder

Deux choses suffisent à reconstruire une instance :

- la base du **catalogue** (`catalog`), par exemple avec `pg_dump` ;
- la clé **`SECRET_KEY`** : sans elle, les mots de passe des sources et les secrets
  d’intégration de la sauvegarde sont illisibles.

Trino n’a rien à sauvegarder.
