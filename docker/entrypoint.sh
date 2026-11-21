#!/bin/sh
# Point d'entrée de l'image eodia insights : un rôle par conteneur, ou tout ensemble.
#
#   server  serveur Rust (port 4200) : API REST, endpoint OPA interne de Trino, MCP sur /mcp,
#           et la file de jobs si INPROCESS_WORKER=1
#   worker  file de jobs seule : synchronisations, préchauffage, abonnements, démo
#   web     interface Next.js (port 3100)
#   all     server (avec sa file de jobs) + web dans un seul conteneur
#
# `api` et `mcp`, rôles des versions Node, désignent désormais `server`.
set -eu

role="${1:-all}"
cd /app

case "$role" in
  server | api | mcp)
    exec /usr/local/bin/eodia-server
    ;;
  worker)
    exec /usr/local/bin/eodia-server worker
    ;;
  web)
    node /app/docker/base-path.mjs
    cd apps/web
    # The standalone build of Next (Dockerfile): its server reads PORT and HOSTNAME.
    export PORT="${WEB_PORT:-3100}" HOSTNAME=0.0.0.0
    exec node server.js
    ;;
  all)
    exec node docker/supervisor.mjs
    ;;
  sh | bash)
    exec /bin/sh
    ;;
  *)
    echo "Rôle inconnu : $role (server, worker, web ou all)" >&2
    exit 64
    ;;
esac