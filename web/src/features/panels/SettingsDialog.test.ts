import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import { buildMcpConnectionConfig, STARTER_THEME_CSS } from './SettingsDialog';

describe('SettingsDialog MCP snippet helpers', () => {
  it('builds loopback MCP connection snippets for all supported clients', () => {
    const cfg = buildMcpConnectionConfig({ localMcpUrl: 'http://127.0.0.1:7420/mcp' });
    expect(cfg.mcpUrl).toBe('http://127.0.0.1:7420/mcp');
    expect(cfg.codexCmd).toBe('codex mcp add quire --url http://127.0.0.1:7420/mcp');
    expect(cfg.codexToml).toBe('[mcp_servers.quire]\nurl = "http://127.0.0.1:7420/mcp"');
    expect(cfg.claudeCmd).toBe('claude mcp add --transport http quire http://127.0.0.1:7420/mcp');
    expect(JSON.parse(cfg.antigravityJson)).toEqual({
      mcpServers: { quire: { serverUrl: 'http://127.0.0.1:7420/mcp' } },
    });
    expect(JSON.parse(cfg.mcpJsonSnippet)).toEqual({
      mcpServers: { quire: { url: 'http://127.0.0.1:7420/mcp' } },
    });
  });

  it('falls back to the default loopback MCP URL when runtime info omits localMcpUrl', () => {
    const cfg = buildMcpConnectionConfig(null);
    expect(cfg.mcpUrl).toBe('http://127.0.0.1:7420/mcp');
    expect(cfg.codexToml).not.toContain('Authorization');
    expect(cfg.claudeCmd).not.toContain('--header');
  });
});

describe('STARTER_THEME_CSS defaults', () => {
  it('stays synced with tokens.css Light and Dark default Garnet seeds', () => {
    const tokensCss = readFileSync(resolve(__dirname, '../../styles/tokens.css'), 'utf8');
    const block = (css: string, sel: string) => {
      const escaped = sel.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
      const m = new RegExp(`^${escaped}\\s*\\{([\\s\\S]*?)\\n\\}`, 'm').exec(css);
      return m?.[1] ?? '';
    };
    const tokenVal = (body: string, name: string) =>
      new RegExp(`${name}\\s*:\\s*([^;]+);`).exec(body)?.[1]?.trim();

    for (const sel of [':root', ":root[data-theme='dark']"]) {
      const expected = block(tokensCss, sel);
      const starter = block(STARTER_THEME_CSS, sel);
      expect(tokenVal(starter, '--q-accent'), `${sel} --q-accent`).toBe(tokenVal(expected, '--q-accent'));
      expect(tokenVal(starter, '--q-accent-fill'), `${sel} --q-accent-fill`).toBe(
        tokenVal(expected, '--q-accent-fill'),
      );
    }
  });
});
