import { describe, expect, it } from 'vitest';
import { buildMcpConnectionConfig, isLoopbackHostname } from './SettingsDialog';

describe('SettingsDialog MCP snippet helpers', () => {
  it('distinguishes loopback hostnames from LAN hostnames', () => {
    expect(isLoopbackHostname('localhost')).toBe(true);
    expect(isLoopbackHostname('LOCALHOST')).toBe(true);
    expect(isLoopbackHostname('127.0.0.1')).toBe(true);
    expect(isLoopbackHostname('::1')).toBe(true);
    expect(isLoopbackHostname('[::1]')).toBe(true);

    expect(isLoopbackHostname('192.168.1.42')).toBe(false);
    expect(isLoopbackHostname('bindery.local')).toBe(false);
    expect(isLoopbackHostname('10.0.0.5')).toBe(false);
  });

  it('selects lanMcpUrl on non-loopback hosts and localMcpUrl on loopback hosts', () => {
    const runtime = {
      localMcpUrl: 'http://127.0.0.1:7420/mcp',
      lanMcpUrl: 'http://192.168.1.42:7420/mcp',
      authRequired: false,
    };

    const localCfg = buildMcpConnectionConfig(runtime, 'localhost');
    expect(localCfg.mcpUrl).toBe('http://127.0.0.1:7420/mcp');
    expect(localCfg.authRequired).toBe(false);
    expect(localCfg.codexCmd).toBe('codex mcp add quire --url http://127.0.0.1:7420/mcp');
    expect(localCfg.codexToml).not.toContain('Authorization');
    expect(localCfg.claudeCmd).not.toContain('--header');
    expect(localCfg.antigravityJson).not.toContain('Authorization');
    expect(localCfg.mcpJsonSnippet).not.toContain('Authorization');

    const lanCfg = buildMcpConnectionConfig(runtime, '192.168.1.42');
    expect(lanCfg.mcpUrl).toBe('http://192.168.1.42:7420/mcp');
    expect(lanCfg.codexCmd).toBe('codex mcp add quire --url http://192.168.1.42:7420/mcp');
    expect(lanCfg.codexToml).toContain('url = "http://192.168.1.42:7420/mcp"');
    expect(lanCfg.claudeCmd).toContain('http://192.168.1.42:7420/mcp');
    expect(JSON.parse(lanCfg.antigravityJson)).toEqual({
      mcpServers: { quire: { serverUrl: 'http://192.168.1.42:7420/mcp' } },
    });
    expect(JSON.parse(lanCfg.mcpJsonSnippet)).toEqual({
      mcpServers: { quire: { url: 'http://192.168.1.42:7420/mcp' } },
    });

    const fallbackCfg = buildMcpConnectionConfig(
      { localMcpUrl: 'http://127.0.0.1:7420/mcp', lanMcpUrl: null, authRequired: false },
      '192.168.1.42',
    );
    expect(fallbackCfg.mcpUrl).toBe('http://127.0.0.1:7420/mcp');
  });

  it('includes a placeholder Bearer Authorization header across all provider snippets when authRequired is true', () => {
    const cfg = buildMcpConnectionConfig(
      {
        localMcpUrl: 'http://127.0.0.1:7420/mcp',
        lanMcpUrl: 'http://192.168.1.42:7420/mcp',
        authRequired: true,
      },
      '192.168.1.42',
    );

    expect(cfg.authRequired).toBe(true);
    expect(cfg.mcpUrl).toBe('http://192.168.1.42:7420/mcp');
    expect(cfg.codexToml).toBe(
      '[mcp_servers.quire]\nurl = "http://192.168.1.42:7420/mcp"\nhttp_headers = { Authorization = "Bearer <YOUR_TOKEN>" }',
    );
    expect(cfg.claudeCmd).toBe(
      'claude mcp add --transport http --header "Authorization: Bearer <YOUR_TOKEN>" quire http://192.168.1.42:7420/mcp',
    );
    expect(JSON.parse(cfg.antigravityJson)).toEqual({
      mcpServers: {
        quire: {
          serverUrl: 'http://192.168.1.42:7420/mcp',
          headers: {
            Authorization: 'Bearer <YOUR_TOKEN>',
          },
        },
      },
    });
    expect(JSON.parse(cfg.mcpJsonSnippet)).toEqual({
      mcpServers: {
        quire: {
          url: 'http://192.168.1.42:7420/mcp',
          headers: {
            Authorization: 'Bearer <YOUR_TOKEN>',
          },
        },
      },
    });
  });
});
