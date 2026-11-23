---
title: Passer à la 0.7
description: Mettre à jour une instance existante vers la 0.7 et son serveur Rust — même port, mêmes rôles, un compose de la 0.6 qui tourne tel quel.
---

La 0.7 remplace le back-end Node — l’API, le worker et le serveur MCP — par **un seul
serveur**, `eodia-server`, écrit en Rust. Il écoute sur le même port que l’ancienne API,
**4100**, et sert l’API, l’endpoint OPA que Trino interroge, le MCP sur `/mcp` et la file de
jobs.

Pour une instance en 0.6, la mise à jour se fait **sans toucher à la configuration** : un compose
de la 0.6 — services `api`, `worker`, `web` et `mcp`, Trino qui appelle
`http://api:4100/internal/opa/…`, Caddy qui envoie `/api/*` à `api:4100` et `/mcp*` à
`mcp:4200` — tourne tel quel. Vos données ne bougent pas : le catalogue, les droits, les
sources, les questions et les tableaux de bord sont repris tels quels, et le serveur applique
lui-même les migrations du catalogue à son démarrage.

:::caution[Passez directement à la 0.7.1, pas à la 0.7.0]
La 0.7.0 écoutait sur le port **4200** : avec un compose de la 0.6, Trino ne joignait plus
l’endpoint OPA et toute requête échouait sur « Failed to query OPA backend ». La 0.7.1 revient au
port 4100. Si vous avez déjà adapté votre instance à la 0.7.0, remettez **4100** partout où vous
aviez mis 4200 pour le serveur : l’`OPA_URL` de Trino (puis `docker compose up -d trino`), le
`Caddyfile` ou votre proxy, la vérification de santé et l’`API_URL` du build de l’interface.
:::

## Ce qui reste

- **Le port 4100**, pour l’API et l’endpoint OPA — et désormais aussi pour le MCP, sur `/mcp`.
- **Les rôles de l’image.** `api` est un synonyme de `server` ; `worker`, `web` et `all` ne
  changent pas ; `mcp` lance le MCP seul, `eodia-mcp`, sur `MCP_PORT` (4200 par défaut), en
  relayant à l’API d’`API_URL` — exactement ce qu’attend le service `mcp` d’un compose de la 0.6.
- **La file de jobs**, dans un service `worker` (avec `INPROCESS_WORKER: '0'`) comme dans le
  compose de la 0.6, ou dans le serveur avec `INPROCESS_WORKER: "1"`.
- **Les variables d’environnement**, dont `API_PORT` et `API_HOST` (défaut : `4100`, `0.0.0.0`).
- **L’adresse publique du MCP** : `https://bi.exemple.fr/mcp`.

## Ce qui peut se simplifier

Rien de ce qui suit n’est obligatoire.

- **Le service `mcp` devient facultatif**, puisque le serveur sert déjà `/mcp`. Pour vous en
  passer, retirez-le du compose (et des `depends_on` de Caddy), retirez `MCP_URL: http://mcp:4200`
  du service `web`, et envoyez `/mcp` au serveur :

  ```diff
   	handle /mcp* {
  -		reverse_proxy mcp:4200 {
  +		reverse_proxy api:4100 {
   			flush_interval -1
   		}
   	}
  ```

- **Le service `worker` aussi** : avec `INPROCESS_WORKER: "1"`, le serveur fait tourner la file
  de jobs lui-même. Gardez le service `worker` si vous préférez séparer les deux.
- **Le compose du dépôt**, `docker-compose.prod.yml`, adopte cette forme : un service `server`
  (API, OPA, MCP et file de jobs), `web`, Trino qui appelle
  `http://server:4100/internal/opa/${OPA_SECRET}`, et Caddy qui envoie `/api/*` et `/mcp*` à
  `server:4100`. Si vous le reprenez, reprenez aussi le `Caddyfile` qui l’accompagne.

Après avoir retiré des services, relancez la pile avec `--remove-orphans` pour supprimer leurs
anciens conteneurs.

## Ce qui change

- **En mode `all`**, le superviseur lance deux processus, `server` et `web`, au lieu de quatre ;
  la file de jobs tourne dans le serveur et `WITH_MCP` n’est plus lue. Le MCP n’y a plus de port à
  lui : il répond sur `/mcp`, ports 3100 et 4100. Un client qui visait `http://hote:4200/mcp`
  passe à `http://hote:4100/mcp`.
- **Le MCP en stdio.** Un client qui lançait `apps/mcp/src/server.ts --stdio` utilise désormais le
  binaire `eodia-mcp --stdio`, avec les mêmes `EODIA_URL` et `EODIA_TOKEN` : voir
  [Serveur MCP](/insights/integrations/mcp/#en-stdio).

## Mettre à jour

1. Sauvegardez le catalogue, et gardez `SECRET_KEY` avec la sauvegarde :

   ```bash
   docker compose -f docker-compose.prod.yml exec catalog pg_dump -U eodia eodia > catalogue-avant-0.7.sql
   ```

2. Épinglez la version : `IMAGE=eodia/insights:0.7.1`, puis
   `docker compose -f docker-compose.prod.yml pull` — ou reconstruisez l’image depuis
   l’étiquette `v0.7.1` (`docker compose -f docker-compose.prod.yml build`).
3. Relancez la pile :

   ```bash
   docker compose -f docker-compose.prod.yml up -d
   ```

## Vérifier

1. **Le serveur répond.** `https://bi.exemple.fr/api/health` renvoie `{"ok":true,"trino":true}` ;
   `"trino": false` signifie que le serveur ne joint pas Trino.
2. **Trino joint le serveur.** Remplacez `api` par le nom de votre service s’il diffère :

   ```bash
   docker compose -f docker-compose.prod.yml exec trino curl -s http://api:4100/api/health
   docker compose -f docker-compose.prod.yml logs --since 10m trino | grep -i "OPA backend"
   ```

   La première commande répond le même JSON ; la seconde ne doit rien afficher.
3. **Les droits s’appliquent.** Connectez-vous avec un compte soumis à une règle de lignes ou à un
   masque de colonne, et ouvrez une question sur la table concernée : seules ses lignes
   apparaissent, et les colonnes masquées le sont. Sur l’instance de démonstration,
   `analyste@eodia.local` voit des lignes filtrées et des e-mails masqués.
4. **Le MCP répond** : un client MCP se connecte à `https://bi.exemple.fr/mcp` avec son jeton.

## Nouveautés de la 0.7

- **Un serveur réécrit en Rust.** L’endpoint OPA que Trino interroge avant chaque instruction
  répond environ **10 fois plus vite** (24 263 décisions par seconde contre 2 579), et le serveur
  occupe **environ 40 Mo de mémoire** au lieu de 225.
- **Une mesure personnalisée dans « Résumer »** : une expression SQL comme mesure d’une question
  de l’éditeur visuel, pour qui a le niveau SQL sur la source.
- **Des jauges personnalisables** : style (compteur, demi-cercle, anneau…), épaisseur, zones de
  couleur, échelle et libellé.
- **Des options de légende** : position, alignement, symbole, et le choix de masquer une série
  d’un clic.
- **Des options rangées en accordéons**, les plus rares repliées.
- **Des onglets de tableau de bord redessinés**, soulignés plus sobrement.
- **Des dépendances à jour** : TypeScript 7, Next.js 16.4.
