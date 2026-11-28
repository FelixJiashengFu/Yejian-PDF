FROM node:22-slim AS builder
WORKDIR /app
COPY package*.json ./
RUN npm ci
COPY tsconfig.json ./
COPY src ./src
COPY scripts ./scripts
RUN npm run generate:sample && npm run build && npm prune --omit=dev

FROM node:22-slim
WORKDIR /app
ENV NODE_ENV=production \
    YEJIAN_MCP_TRANSPORT=http \
    YEJIAN_MCP_HOST=0.0.0.0 \
    YEJIAN_MCP_PORT=3333 \
    YEJIAN_DATA_DIR=/data/memory

RUN mkdir -p /data/memory /data/pdfs && chown -R node:node /data /app
COPY --from=builder --chown=node:node /app/node_modules ./node_modules
COPY --from=builder --chown=node:node /app/dist ./dist
COPY --from=builder --chown=node:node /app/assets ./assets
COPY --from=builder --chown=node:node /app/package.json ./package.json

USER node
EXPOSE 3333

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD node -e "fetch('http://127.0.0.1:3333/health').then(r=>process.exit(r.ok?0:1)).catch(()=>process.exit(1))"

ENTRYPOINT ["node", "dist/cli.js"]
CMD ["--transport", "http", "--host", "0.0.0.0", "--port", "3333"]
