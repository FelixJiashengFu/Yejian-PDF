# Multi-stage Rust build for Yejian PDF Native MCP Server (yejian-pdf-mcp v2.1.0)
# Build from repository root:
#   docker build -f mcp/Dockerfile -t yejian-pdf-mcp:2.1.0 .
# Or from mcp/ via docker compose:
#   cd mcp && docker compose up -d --build

FROM rust:1-slim-bookworm AS builder
WORKDIR /workspace

ARG INSTALL_PDFIUM=false
ARG PDFIUM_RELEASE=chromium/8193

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
RUN mkdir -p /opt/pdfium && \
    if [ "$INSTALL_PDFIUM" = "true" ]; then \
      ARCH="$(dpkg --print-architecture)"; \
      case "$ARCH" in \
        amd64) PDFIUM_ASSET="pdfium-linux-x64.tgz" ;; \
        arm64) PDFIUM_ASSET="pdfium-linux-arm64.tgz" ;; \
        *) echo "Unsupported arch for PDFium: $ARCH" && exit 1 ;; \
      esac; \
      curl -fsSL "https://github.com/bblanchon/pdfium-binaries/releases/download/${PDFIUM_RELEASE}/${PDFIUM_ASSET}" \
        | tar -xz -C /opt/pdfium lib/libpdfium.so; \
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
