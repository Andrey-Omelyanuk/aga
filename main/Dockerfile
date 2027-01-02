ARG KUBECTL_VERSION=v1.34.2
# sha256 kubectl ${KUBECTL_VERSION} (dl.k8s.io/release/<ver>/bin/linux/<arch>/kubectl.sha256):
# при смене версии обновить оба.
ARG KUBECTL_SHA256_AMD64=9591f3d75e1581f3f7392e6ad119aab2f28ae7d6c6e083dc5d22469667f27253
ARG KUBECTL_SHA256_ARM64=95df604e914941f3172a93fa8feeb1a1a50f4011dfbe0c01e01b660afc8f9b85

FROM rust:1.98-slim-bookworm AS builder

WORKDIR /app

# Устанавливаем зависимости для сборки
RUN apt-get update && apt-get install -y \
    pkg-config \
    libssl-dev \
    cmake \
    curl \
    && rm -rf /var/lib/apt/lists/*

# kubectl — команды в подах станций (`kubectl exec`, agent/exec.rs).
# Статический бинарь: версия — ARG, архитектура — платформа сборки
# (TARGETARCH от BuildKit), контрольная сумма сверяется с закреплённой.
ARG KUBECTL_VERSION
ARG KUBECTL_SHA256_AMD64
ARG KUBECTL_SHA256_ARM64
ARG TARGETARCH
RUN set -eu; \
    arch="${TARGETARCH:-amd64}"; \
    case "$arch" in \
      amd64) sum="$KUBECTL_SHA256_AMD64" ;; \
      arm64) sum="$KUBECTL_SHA256_ARM64" ;; \
      *) echo "unsupported arch: $arch" >&2; exit 1 ;; \
    esac; \
    curl -fsSL "https://dl.k8s.io/release/${KUBECTL_VERSION}/bin/linux/${arch}/kubectl" -o /tmp/kubectl; \
    echo "${sum}  /tmp/kubectl" | sha256sum -c -; \
    chmod +x /tmp/kubectl

# Профиль сборки — из Cargo.toml (LTO). Локальные стенды его ослабляют
# (infra/build.sh): правка ядра доезжает до стенда за секунды, а не минуты.
ARG CARGO_PROFILE_RELEASE_LTO=true
ARG CARGO_PROFILE_RELEASE_OPT_LEVEL=3
ARG CARGO_PROFILE_RELEASE_INCREMENTAL=false

# Зависимости — строго по Cargo.lock (--locked). Реестр cargo и target/ —
# кеш BuildKit между сборками (в слой не попадают), поэтому бинарь копируется
# из target/ в том же RUN. Фингерпринт приложения сбрасываем: зависимости
# берутся из кеша, а сам крейт пересобирается всегда — метки времени COPY не
# гарантируют, что cargo заметит правки исходников. locked — параллельные сборки
# (стенды из разных веток) не подменяют друг другу бинарь в общем target/.
COPY Cargo.toml Cargo.lock build.rs ./
COPY src/ ./src/
# Миграции БД тоже в бинаре (sqlx::migrate! в db.rs).
COPY migrations/ ./migrations/
# Промпты агентов встраиваются в бинарь (include_str! в agent.rs).
COPY prompts/ ./prompts/
# Тестовый набор: скиллы и код проектов (include_str! в seed.rs).
COPY seed/ ./seed/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/app/target,sharing=locked \
    rm -rf target/release/.fingerprint/aga-* \
    && cargo build --release --locked \
    && cp target/release/aga /app/aga

# Финальный образ
FROM debian:bookworm-slim

# git: репозитории проектов в ядре (`git http-backend` для станций, отправка
# во внешний репозиторий и подтягивание оттуда); ssh — внешние адреса
# git@host:path с ключом проекта.
RUN apt-get update \
    && apt-get install -y --no-install-recommends git openssh-client ca-certificates \
    && rm -rf /var/lib/apt/lists/*

# Создаём пользователя для запуска
RUN useradd -r -u 1000 -g nogroup aga

WORKDIR /app

# Копируем бинарник из builder
COPY --from=builder /app/aga /app/aga
COPY --from=builder /tmp/kubectl /usr/local/bin/kubectl

# Веб-клиент — отдельный сервис (front/), ядро статику не раздаёт.

# Создаём директории для данных
RUN mkdir -p /var/lib/aga/work /etc/aga/keys && \
    chown -R aga:nogroup /var/lib/aga /etc/aga && \
    chmod 755 /var/lib/aga /var/lib/aga/work

USER aga

ENTRYPOINT ["/app/aga"]
