import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { InMemoryTransport } from '@modelcontextprotocol/sdk/inMemory.js';
import { describe, expect, it } from 'vitest';
import { loadConfig } from '../src/config.js';
import { createYejianMcpServer } from '../src/server.js';

const FORBIDDEN_SCHEMA_KEYS = new Set([
  '$ref',
  '$defs',
  'definitions',
  'oneOf',
  'anyOf',
  'allOf',
  'not',
  'const',
  'exclusiveMinimum',
  'exclusiveMaximum',
  'patternProperties',
  'dependentSchemas',
  'if',
  'then',
  'else',
]);

function assertModelAgnosticSchema(node: unknown, pathLabel: string): void {
  if (!node || typeof node !== 'object') return;
  if (Array.isArray(node)) {
    node.forEach((item, idx) => assertModelAgnosticSchema(item, `${pathLabel}[${idx}]`));
    return;
  }

  const obj = node as Record<string, unknown>;
  for (const key of Object.keys(obj)) {
    if (FORBIDDEN_SCHEMA_KEYS.has(key)) {
      throw new Error(`Forbidden JSON Schema keyword "${key}" found at ${pathLabel}`);
    }
    if (key === 'type' && Array.isArray(obj[key])) {
      throw new Error(
        `Array "type" (${JSON.stringify(obj[key])}) is disallowed at ${pathLabel}; avoid .nullable()`
      );
    }
    assertModelAgnosticSchema(obj[key], `${pathLabel}.${key}`);
  }
}

describe('Model-agnostic strict JSON Schema & MCP capability audit', () => {
  it('exposes 9 tools, 8 resources, and 3 prompts with flat US/CN LLM-safe schemas', async () => {
    const config = loadConfig([]);
    const server = createYejianMcpServer(config);
    const client = new Client({ name: 'schema-auditor', version: '1.0.0' });

    const [clientTransport, serverTransport] = InMemoryTransport.createLinkedPair();
    await Promise.all([server.connect(serverTransport), client.connect(clientTransport)]);

    try {
      const { tools } = await client.listTools();
      expect(tools).toHaveLength(9);

      for (const tool of tools) {
        expect(tool.name).toMatch(/^[a-z][a-z0-9_]{0,39}$/);
        expect(tool.description && tool.description.length).toBeGreaterThan(10);
        expect(tool.inputSchema.type).toBe('object');
        assertModelAgnosticSchema(tool.inputSchema, tool.name);

        const props = (tool.inputSchema.properties ?? {}) as Record<string, Record<string, unknown>>;
        for (const [propName, propSchema] of Object.entries(props)) {
          expect(typeof propSchema.description).toBe('string');
          expect((propSchema.description as string).length).toBeGreaterThan(3);
          expect(['string', 'number', 'integer', 'boolean', 'array']).toContain(propSchema.type);
          // Flat only: no nested object properties
          expect(propSchema.type).not.toBe('object');
          if (!propName) throw new Error('Empty property name');
        }
      }

      const { resources } = await client.listResources();
      expect(resources).toHaveLength(8);

      const { prompts } = await client.listPrompts();
      expect(prompts).toHaveLength(3);

      const readRes = await client.readResource({ uri: 'yejian://presets/backgrounds' });
      expect(readRes.contents[0].mimeType).toBe('application/json');
      const parsedBgs = JSON.parse((readRes.contents[0] as { text: string }).text);
      expect(parsedBgs).toHaveLength(24);
    } finally {
      await client.close();
      await server.close();
    }
  });
});
