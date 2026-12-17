# Security

## Report a problem

Please report a vulnerability privately through GitHub:
**[Report a vulnerability](https://github.com/TheGobbo/quire/security/advisories/new)**.
Say which version you use, whether it is the browser or the desktop app, and how to reproduce it. If a
file triggers the problem, attach the smallest one that does, and only if you may share it.

If GitHub does not offer you that form, open an issue that says only that you have a security report,
with no details, and we will arrange a private way to send it.

There is no bounty and no guaranteed response time.

## Supported versions

Fixes go into the next release and the live site. Older releases get no separate fixes, so please check
that the [latest release](https://github.com/TheGobbo/quire/releases/latest) still has the problem.

## What Quire protects

Quire runs on your own machine, without accounts or telemetry. These are the places where it meets
something it should not trust:

- **Files you open.** EPUB, Word, Markdown, HTML, text, PDF, `.quire`, font and image files can come from
  anyone. None of them should run code, read other files, or crash Quire in a way that loses your work.
- **The local server.** `quire serve` listens only on your own computer and checks where each request
  comes from. A web page you visit should not be able to reach your books through it.
- **MCP over HTTP.** An assistant connected this way must not be able to read or write files by path.
  MCP over stdio (`quire mcp`) can, because the assistant runs with your own permissions.

## Not a vulnerability here

- Anyone who can already run programs as you can read your books.
- The local server has no login, so while it runs, another account on the same computer can reach it.
- A tunnel you open yourself, with SSH or `adb`, gives whoever can use it the same access you have.
- The desktop builds are not signed. Check a download against `SHA256SUMS.txt` in its release.

## Dependencies

`make audit` checks every Rust and web package against the public advisory databases. It runs before
each release. [deny.toml](deny.toml) lists any accepted Rust advisory with the reason.
