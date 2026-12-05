import { describe, expect, it } from 'vitest';
import { buildMcpConnectionConfig } from './SettingsDialog';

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
