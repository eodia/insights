---
title: Variables d’environnement
description: Toutes les variables lues par eodia insights, et leur valeur par défaut.
---

Le serveur (et le worker, s’il tourne à part) lit sa configuration dans l’environnement, une
fois, au démarrage (`apps/server/crates/base/src/config.rs`) ; lancé depuis le dépôt, il complète
avec les fichiers `.env` puis `.env.local` de sa racine, l’environnement l’emportant. Avec
`docker-compose.prod.yml`, placez-les dans un fichier `.env` à côté de lui : le compose les
transmet aux services. **Une valeur vide vaut « non définie ».**

Les valeurs par défaut sont celles du développement ; `NODE_ENV=production`, que l’image pose
d’office, en change quelques-unes.

## Obligatoires en production

| Variable | Rôle |
|---|---|
| `DOMAIN` | le domaine public, servi en HTTPS par Caddy (compose de production) |
| `SECRET_KEY` | la clé d’instance, 64 caractères hexadécimaux (`openssl rand -hex 32`) : chiffre les mots de passe des sources et les secrets d’intégration |
| `OPA_SECRET` | le secret placé dans le chemin de l’endpoint OPA appelé par Trino (`openssl rand -hex 24`) |
| `DB_PASSWORD` | le mot de passe du PostgreSQL du catalogue (compose de production) |

:::caution[`SECRET_KEY`]
Sans elle, le serveur refuse de démarrer en production. Une valeur qui n’est pas faite de 64
caractères hexadécimaux est acceptée et dérivée par SHA-256, mais préférez le format attendu.
La changer rend illisibles les secrets déjà enregistrés : générez-la une fois, sauvegardez-la
avec le catalogue.
:::

## Fonctionnement

| Variable | Défaut | Rôle |
|---|---|---|
| `NODE_ENV` | `development` | `production` rend `SECRET_KEY` obligatoire et coupe par défaut la démo, le worker intégré et l’alias `localhost` de Trino |
| `PUBLIC_URL` | `http://localhost:3100` ; en production, `https://$DOMAIN` | l’adresse publique : liens de partage, retour OIDC ; `https://` rend le cookie de session `Secure` |
| `SESSION_DAYS` | `14` | durée d’une session, en jours |
| `MAX_ROWS` | `2000` | lignes lues au plus par requête de l’interface |
| `QUERY_TIMEOUT_MS` | `120000` | délai maximal d’une requête |
| `CACHE_TTL` | `300` | durée du cache de résultats, en secondes, quand rien d’autre ne la fixe |
| `CACHE_STALE_TTL` | `604800` | secondes pendant lesquelles un résultat expiré reste affiché à l’ouverture d’un tableau de bord, le temps qu’il soit recalculé (`0` : jamais) |
| `DEMO` | `1` en développement, `0` en production | crée l’instance de démonstration au premier démarrage |
| `INPROCESS_WORKER` | `1` en développement, `0` en production | fait tourner la file de jobs dans le serveur ; le rôle `all` de l’image la pose à `1`, et le compose de production aussi |
| `WORKER_CONCURRENCY` | `3` | tâches qu’un worker mène en même temps (synchronisations, abonnements, alertes…) : une longue synchro ne bloque plus les autres |
| `SYNC_CONCURRENCY` | `4` | requêtes qu’une synchronisation lance en même temps sur sa source (empreintes, valeurs, structure) |
| `SYNC_QUERY_TIMEOUT_MS` | `120000` | délai d’une requête de synchronisation : au-delà, ce schéma, cette table ou cette colonne est sauté cette fois-ci et gardé tel quel, et le rapport le nomme |

## Catalogue

| Variable | Défaut | Rôle |
|---|---|---|
| `DATABASE_URL` | `postgres://eodia:eodia@localhost:55435/eodia` | la base PostgreSQL du catalogue ; le compose de production la construit avec `DB_PASSWORD` |
| `DATABASE_SCHEMA` | `eodia` | le schéma du catalogue dans cette base |

## Trino

| Variable | Défaut | Rôle |
|---|---|---|
| `TRINO_URL` | `http://localhost:58080` ; `http://trino:8080` dans le compose | l’adresse de Trino |
| `TRINO_SERVICE_USER` | `eodia-service` | l’utilisateur Trino de l’application (catalogues, synchronisation), à qui l’endpoint OPA accorde tout |
| `TRINO_PASSWORD` | — | le mot de passe Trino, si votre cluster exige une authentification |
| `TRINO_LOCALHOST_ALIAS` | `host.docker.internal` en développement | le nom par lequel Trino, en conteneur, joint une base déclarée sur `localhost` |
| `OPA_URL` | — | lue par **Trino** : l’adresse de l’endpoint OPA, `http://server:4100/internal/opa/<secret>` (le nom du service qui fait tourner le serveur, port 4100) ; le compose la construit |

## Connexion

| Variable | Défaut | Rôle |
|---|---|---|
| `PASSWORD_LOGIN` | `1` | `0` coupe la connexion par mot de passe : SSO seul |
| `OIDC_ISSUER` | — | l’émetteur OpenID Connect ; active le SSO |
| `OIDC_CLIENT_ID` | — | l’identifiant du client OIDC |
| `OIDC_CLIENT_SECRET` | — | son secret, pour un client confidentiel |
| `OIDC_LABEL` | `Se connecter avec SSO` | le libellé du bouton de connexion |
| `OIDC_SCOPES` | `openid email profile` | les portées demandées |
| `OIDC_ATTRIBUTE_CLAIMS` | — | les claims copiés en attributs, séparés par des virgules : `region,departement` |
| `OIDC_GROUPS_CLAIM` | — | le claim qui porte les groupes à refléter |
| `HOST_SSO_SECRET` | — | le secret partagé avec une application hôte : ses utilisateurs se connectent par `/api/auth/host`, et elle pose sa source par `PUT /api/v1/host/source` |
| `HOST_SSO_ISSUER` | `host` | l’émetteur des jetons de l’hôte, audience de ceux qu’insights lui envoie |
| `HOST_ACCESS_URL` | — | où le serveur demande les droits d’une personne sur la source de l’hôte : chacun y lit avec ses propres droits chez l’hôte |
| `HOST_PUBLIC_URL` | — | l’adresse publique de l’hôte, seule autorisée à afficher l’interface dans un cadre ; lue aussi par le web à la construction |
| `INSIGHTS_BASE_PATH` | — | le chemin sous lequel l’interface est servie (`/insights`) : lu par le web **à la construction**, ou au démarrage du rôle `web` dans l’image ; `PUBLIC_URL` et `RENDER_PAGE_URL` l’incluent alors, le serveur répond toujours sous `/api` |

Voir [Authentification unique](/insights/hebergement/sso/).

## E-mails

| Variable | Défaut | Rôle |
|---|---|---|
| `SMTP_URL` | — | le serveur d’envoi, en URL de connexion SMTP : `smtps://utilisateur:motdepasse@smtp.exemple.fr:465` |
| `SMTP_FROM` | `eodia insights <noreply@localhost>` | l’expéditeur |

Sans SMTP, aucun e-mail ne part : le lien d’une invitation, comme celui d’une réinitialisation de mot
de passe (bouton « Réinitialiser le mot de passe » sur la fiche d’une personne, réservé aux
administrateurs de l’instance ; valable 24 heures, une seule fois), s’affiche pour être transmis à la main,
et les [abonnements et alertes](/insights/fonctionnalites/abonnements/) ne partent que vers Teams et Slack.
Avec SMTP, « Mot de passe oublié ? » sur la page de connexion envoie ce lien par e-mail à la personne
elle-même ; sans SMTP, il l’invite à s’adresser à un administrateur.

## Rendu des abonnements

| Variable | Défaut | Rôle |
|---|---|---|
| `RENDER_URL` | — | un service [Gotenberg](https://gotenberg.dev) : `http://render:3000` avec le profil `render` du compose de production |
| `RENDER_PAGE_URL` | `PUBLIC_URL` | l’adresse de l’interface vue par ce service : `http://web:3100` dans le compose |

Sans service de rendu, un abonnement en PDF ou en image envoie à la place le résumé écrit du
tableau de bord (chiffres clés, premières lignes). Le service n’ouvre que la page d’impression,
avec un jeton qui ne lit qu’un tableau de bord, sous l’identité d’une personne, cinq minutes.

## Copilot

| Variable | Défaut | Rôle |
|---|---|---|
| `AI_PROVIDER` | `anthropic` si `ANTHROPIC_API_KEY` est définie, sinon `openai` si `OPENAI_API_KEY` l’est, sinon `none` | `anthropic`, `openai`, `mistral`, `openai-compatible` ou `none` |
| `AI_API_KEY` | `ANTHROPIC_API_KEY`, sinon `OPENAI_API_KEY` | la clé du fournisseur |
| `AI_MODEL` | `claude-sonnet-5-5` (Anthropic), `mistral-large-latest` (Mistral), `gpt-4.1` (les autres) | le modèle |
| `AI_BASE_URL` | l’adresse du fournisseur | obligatoire pour `openai-compatible` |
| `AI_HOURLY_QUOTA` | — (illimité) | messages du copilot par personne et par heure ; sans cette variable, aucune limite. Un entier supérieur à 0, sinon le serveur refuse de démarrer |
| `AI_PROVIDER_SSL_VERIFY` | `true` | `false` : le certificat du fournisseur n’est pas vérifié — ses appels seulement |
| `AI_OPENAI_RESPONSE_TYPE` | `chat` | API des fournisseurs de type OpenAI : `chat` (`/chat/completions`) ou `responses` (`/responses`) |
| `AI_VISION` | `true` | `false` : le copilot ne regarde pas l’écran (capture d’une carte ou d’un tableau de bord) |

Voir [Copilot](/insights/fonctionnalites/copilot/).

## Cartes

| Variable | Défaut | Rôle |
|---|---|---|
| `MAP_TILES_URL` | — (OpenStreetMap, sobre ou détaillé au choix de chaque carte) | le fond de toutes les cartes, en tuiles `https://…/{z}/{x}/{y}.png` (votre serveur de tuiles, un fournisseur sous contrat) ; `off` : aucun fond, les contours seuls |
| `MAP_TILES_ATTRIBUTION` | `© OpenStreetMap` | le crédit affiché sous la carte avec `MAP_TILES_URL` (HTML permis) |
| `MAP_CARTO_KEY` | — | une clé [CARTO](https://carto.com/basemaps) : le fond « Sobre » vient alors de CARTO, avec ou sans le nom des villes et des pays |

Sans `MAP_TILES_URL`, le navigateur charge les tuiles sur `tile.openstreetmap.org` (les fonds
« Sobre », « Teinté » et « Pastel » les restylent), sur `tile.opentopomap.org` pour le fond « Relief »,
ou chez CARTO avec `MAP_CARTO_KEY`. Les tuiles d’OpenStreetMap sont
réservées à un usage modéré ([politique d’usage](https://operations.osmfoundation.org/policies/tiles/)),
celles de CARTO gratuites jusqu’à un plafond mensuel (plus bas pour un usage commercial) :
en production, préférez votre propre serveur de tuiles ou un fournisseur sous contrat. Les contours (pays, régions, départements)
et la liste des communes sont livrés avec l’interface ; ils ne quittent jamais votre réseau.

## Processus et ports

| Variable | Défaut | Lue par | Rôle |
|---|---|---|---|
| `API_PORT`, `API_HOST` | `4100`, `0.0.0.0` | le serveur | son écoute : API, endpoint OPA et MCP (`/mcp`) ; `RUST_PORT` et `RUST_HOST`, de la 0.7.0, sont encore acceptées |
| `WEB_PORT` | `3100` | l’image (rôle `web`) | l’écoute de l’interface |
| `API_URL` | `http://localhost:4100` ; `http://127.0.0.1:4100` dans l’image | l’interface (**au build**), `eodia-mcp` | l’adresse du serveur, à qui l’interface relaie `/api/*` |
| `MCP_URL` | `API_URL` | l’interface (au build) | à qui l’interface relaie `/mcp` : le serveur, sauf disposition particulière |
| `CATALOG_MIGRATIONS_DIR` | — (migrations intégrées au binaire) | le serveur | un dossier de migrations à appliquer à la place de celles du binaire |
| `MCP_PORT`, `MCP_HOST` | `4200`, `0.0.0.0` | `eodia-mcp` (rôle `mcp`) | l’écoute du serveur MCP autonome, en HTTP ; inutile pour `/mcp` du serveur |
| `EODIA_URL`, `EODIA_TOKEN` | `http://localhost:4100`, — | `eodia-mcp --stdio` | l’adresse de l’application et le jeton |

## Compose de production

| Variable | Défaut | Rôle |
|---|---|---|
| `ACME_EMAIL` | — | l’adresse de contact pour Let’s Encrypt |
| `IMAGE` | `eodia-insights:latest` | l’image utilisée pour `server` et `web` (`eodia/insights:0.8.8` pour l’image publiée) |
