# Multi-stage Rust build for Yejian PDF Native MCP Server (yejian-pdf-mcp v2.1.0)
# Build from repository root:
#   docker build -f mcp/Dockerfile -t yejian-pdf-mcp:2.1.0 .
# Or from mcp/ via docker compose:
#   cd mcp && docker compose up -d --build

FROM rust:1-slim-bookworm AS builder
WORKDIR /workspace

ARG INSTALL_PDFIUM=false
ARG PDFIUM_RELEASE=chromium/8193
ARG PDFIUM_SHA256_AMD64=36c4e0662cd8189e43a67632dc39ed895ff80d68d51213058f17cc2d186845d3
ARG PDFIUM_SHA256_ARM64=b1277515589da87eff56325f56cbd2cf1c7e5a0cf9ab5ef82af46f3690d36792

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    curl \
    pkg-config \
    && rm -rf /var/lib/apt/lists/*

# Copy workspace manifests & sources needed for yejian-core + yejian-mcp
COPY Cargo.toml Cargo.lock ./
COPY crates/yejian-core ./crates/yejian-core
COPY crates/yejian-mcp ./crates/yejian-mcp
COPY README.md SHA256SUMS.txt ./
COPY docs/ ./docs/
COPY mcp/ui/reader.html ./mcp/ui/reader.html
COPY mcp/assets/sample-yejian.pdf ./mcp/assets/sample-yejian.pdf

# Retain the workspace dependency graph without copying or building the desktop source.
COPY crates/yejian-desktop/Cargo.toml ./crates/yejian-desktop/Cargo.toml
RUN mkdir -p crates/yejian-desktop/src \
    && printf 'fn main() {}\n' > crates/yejian-desktop/src/main.rs

RUN cargo build --locked --release -p yejian-mcp --bin yejian-pdf-mcp

# Optionally bundle matching bblanchon/pdfium-binaries libpdfium.so (BSD-3-Clause)
RUN set -eu && \
    mkdir -p /opt/pdfium && \
    if [ "$INSTALL_PDFIUM" = "true" ]; then \
      ARCH="$(dpkg --print-architecture)" && \
      case "$ARCH" in \
        amd64) \
          PDFIUM_ASSET="pdfium-linux-x64.tgz" && \
          PDFIUM_SHA256="$PDFIUM_SHA256_AMD64" ;; \
        arm64) \
          PDFIUM_ASSET="pdfium-linux-arm64.tgz" && \
          PDFIUM_SHA256="$PDFIUM_SHA256_ARM64" ;; \
        *) echo "Unsupported arch for PDFium: $ARCH" >&2 && exit 1 ;; \
      esac && \
      if [ -z "$PDFIUM_SHA256" ]; then \
        echo "Missing expected SHA-256 digest for PDFium ($ARCH)" >&2 && exit 1; \
      fi && \
      curl -fsSL -o /tmp/pdfium.tgz \
        "https://github.com/bblanchon/pdfium-binaries/releases/download/${PDFIUM_RELEASE}/${PDFIUM_ASSET}" && \
      printf '%s  %s\n' "$PDFIUM_SHA256" /tmp/pdfium.tgz | sha256sum -c - && \
      tar -xzf /tmp/pdfium.tgz -C /opt/pdfium lib/libpdfium.so && \
      rm -f /tmp/pdfium.tgz; \
    fi

FROM debian:bookworm-slim
WORKDIR /app

ENV YEJIAN_MCP_TRANSPORT=http \
    YEJIAN_MCP_HTTP_MODE=auto \
    YEJIAN_MCP_HOST=0.0.0.0 \
    YEJIAN_MCP_PORT=3333 \
    YEJIAN_ALLOWED_DIRS=/data/pdfs \
    YEJIAN_DATA_DIR=/data/memory \
    YEJIAN_PDFIUM_LIB_DIR=/usr/local/lib/yejian

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd -r -u 10001 -m -d /app yejian \
    && mkdir -p /data/memory /data/pdfs /usr/local/lib/yejian \
    && chown -R yejian:yejian /data /app \
    && chown root:root /usr/local/lib/yejian \
    && chmod 0755 /usr/local/lib/yejian

COPY --from=builder /workspace/target/release/yejian-pdf-mcp /usr/local/bin/yejian-pdf-mcp
COPY --from=builder /opt/pdfium/ /usr/local/lib/yejian/

RUN if [ -f /usr/local/lib/yejian/lib/libpdfium.so ]; then \
      mv /usr/local/lib/yejian/lib/libpdfium.so /usr/local/lib/yejian/libpdfium.so && rmdir /usr/local/lib/yejian/lib; \
    fi \
    && if [ -f /usr/local/lib/yejian/libpdfium.so ]; then \
      chown root:root /usr/local/lib/yejian/libpdfium.so && chmod 0644 /usr/local/lib/yejian/libpdfium.so; \
    fi \
    && chown root:root /usr/local/lib/yejian && chmod 0755 /usr/local/lib/yejian \
    && chmod +x /usr/local/bin/yejian-pdf-mcp

USER yejian
EXPOSE 3333

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD curl -fsS http://127.0.0.1:3333/health >/dev/null || exit 1

ENTRYPOINT ["/usr/local/bin/yejian-pdf-mcp"]
CMD ["--transport", "http", "--host", "0.0.0.0", "--port", "3333"]
