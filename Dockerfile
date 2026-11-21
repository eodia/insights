# syntax=docker/dockerfile:1.7
#
# Image unique d'eodia insights : le serveur (Rust : API REST, point de décision OPA de Trino,
# MCP sur /mcp, file de jobs) et le web (Next.js), choisis par l'argument du conteneur
# (`docker run eodia-insights server`, voir docker/entrypoint.sh).
#
#   docker build -t eodia-insights .
#   docker build --build-arg API_URL=http://server:4200 -t eodia-insights .
#   docker buildx build --platform linux/amd64,linux/arm64 -t eodia/insights:x.y.z --push .
#
# API_URL est lu par next.config.ts AU BUILD : les rewrites `/api/*` et `/mcp` de Next y sont
# figés. Derrière Caddy (docker-compose.prod.yml), `/api/*` et `/mcp` vont directement au
# serveur et ce relais ne sert pas ; en mode `all`, le serveur est sur 127.0.0.1:4200 (la valeur
# par défaut).
#
# Multi-architecture sans émulation pour ce qui coûte : le serveur est compilé en croisé
# (gcc aarch64 / x86-64) et le web construit une seule fois, sur la plateforme de la
# construction ($BUILDPLATFORM). Seule l'étape finale (apt-get) tourne sous la plateforme cible.

ARG NODE_VERSION=22
ARG RUST_VERSION=1

# ── Serveur : un binaire autonome (migrations, traductions et vues MCP embarquées) ──────
FROM --platform=$BUILDPLATFORM rust:${RUST_VERSION}-slim-bookworm AS server
ARG TARGETARCH
# Le triplet Rust et le préfixe gcc de la cible ; la chaîne croisée seulement si elle diffère
# de la plateforme de construction (ring et QuickJS ont du C à compiler pour la cible).
RUN set -eu; \
    case "$TARGETARCH" in \
      amd64) gnu=x86_64-linux-gnu;  cross="gcc-x86-64-linux-gnu libc6-dev-amd64-cross" ;; \
      arm64) gnu=aarch64-linux-gnu; cross="gcc-aarch64-linux-gnu libc6-dev-arm64-cross" ;; \
      *) echo "Architecture non prise en charge : $TARGETARCH" >&2; exit 1 ;; \
    esac; \
    if [ "$(dpkg --print-architecture)" != "$TARGETARCH" ]; then \
      apt-get update; \
      apt-get install -y --no-install-recommends $cross; \
      rm -rf /var/lib/apt/lists/*; \
    fi; \
    triple="$(echo "$gnu" | sed 's/-linux-gnu$/-unknown-linux-gnu/')"; \
    rustup target add "$triple"; \
    { echo "export CARGO_BUILD_TARGET=$triple"; \
      echo "export TRIPLE=$triple"; \
      echo "export CC_$(echo "$triple" | tr - _)=$gnu-gcc"; \
      echo "export AR_$(echo "$triple" | tr - _)=$gnu-ar"; \
      echo "export CARGO_TARGET_$(echo "$triple" | tr a-z- A-Z_)_LINKER=$gnu-gcc"; \
    } > /etc/cross-env
ENV CARGO_PROFILE_RELEASE_STRIP=debuginfo
WORKDIR /src
COPY apps/server/ ./
RUN --mount=type=cache,id=eodia-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=eodia-cargo-target-${TARGETARCH},target=/src/target \
    set -eu; . /etc/cross-env; \
    cargo build --release --locked --bin eodia-server --bin eodia-mcp; \
    mkdir -p /out; \
    cp "target/$TRIPLE/release/eodia-server" "target/$TRIPLE/release/eodia-mcp" /out/

# ── Web : Node + pnpm, construit une fois pour toutes les architectures ─────────────────
FROM --platform=$BUILDPLATFORM node:${NODE_VERSION}-bookworm-slim AS base
ENV PNPM_HOME=/pnpm \
    PATH=/pnpm:$PATH \
    NEXT_TELEMETRY_DISABLED=1 \
    CI=1
# Les certificats racine du système : next/font télécharge les polices Google au build, par un
# client Rust (Turbopack) qui ne fait confiance qu'au magasin du système.
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/*
RUN corepack enable && corepack prepare pnpm@9.15.0 --activate
WORKDIR /app

# Dépendances : seulement les manifestes, pour garder la couche en cache ; celles du web seul.
FROM base AS deps
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
COPY apps/web/package.json apps/web/
COPY apps/mcp-view/package.json apps/mcp-view/
COPY packages/contracts/package.json packages/contracts/
RUN --mount=type=cache,id=eodia-pnpm-store,target=/pnpm/store \
    pnpm install --frozen-lockfile --filter "@eodia/web..."

# Sources + next build, en sortie autonome (standalone : seuls les modules utilisés).
FROM deps AS build
COPY packages/ packages/
COPY apps/web/ apps/web/
ARG API_URL=http://127.0.0.1:4200
ARG PUBLIC_URL=http://localhost:3100
ENV API_URL=${API_URL}
ENV PUBLIC_URL=${PUBLIC_URL}
# Le chemin de l'interface (INSIGHTS_BASE_PATH, basePath de Next) se choisit au démarrage : la
# construction porte un marqueur à sa place, que docker/base-path.mjs remplace (rôle `web`).
RUN INSIGHTS_BASE_PATH=/__insights_base_path__ INSIGHTS_STANDALONE=1 \
    pnpm --filter @eodia/web build
COPY docker/entrypoint.sh docker/supervisor.mjs docker/base-path.mjs /out/docker/
# /out : la sortie autonome (server.js, .next, node_modules réduits), plus les fichiers
# statiques que Next n'y copie pas. Aucun module natif n'y est nécessaire (pas de next/image) :
# sharp, propre à l'architecture de la construction, est retiré.
RUN set -eu; \
    cp -a apps/web/.next/standalone/. /out/; \
    cp -a apps/web/.next/static /out/apps/web/.next/static; \
    cp -a apps/web/public /out/apps/web/public; \
    rm -rf /out/apps/web/.next/cache /out/node_modules/.pnpm/sharp@* /out/node_modules/.pnpm/@img+*; \
    sed -i 's/\r$//' /out/docker/entrypoint.sh; \
    chmod +x /out/docker/entrypoint.sh; \
    if find /out -name '*.node' | grep -q .; then \
      echo "Module natif dans la sortie du web : il ne servirait qu'à $(uname -m)." >&2; \
      find /out -name '*.node' >&2; exit 1; \
    fi

# ── Exécution ────────────────────────────────────────────────────────────────────────
FROM node:${NODE_VERSION}-bookworm-slim AS runtime
ENV NODE_ENV=production \
    NEXT_TELEMETRY_DISABLED=1 \
    RUST_PORT=4200 \
    WEB_PORT=3100
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates tini \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=server /out/ /usr/local/bin/
COPY --from=build --chown=node:node /out/ /app/
USER node
EXPOSE 3100 4200
ENTRYPOINT ["/usr/bin/tini", "--", "/app/docker/entrypoint.sh"]
CMD ["all"]