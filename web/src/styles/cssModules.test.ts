import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

const SRC_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const SKIP_DIRS = new Set([path.join(SRC_DIR, 'wasm-pkg')]);
const CSS_MODULE_IMPORT_RE =
  /\bimport\s+([A-Za-z_$][A-Za-z0-9_$]*)\s+from\s+['"]([^'"]+\.module\.css)['"]/g;
const AT_GROUP_RE = /^@(?:media|supports|container|layer|scope|document|starting-style)\b/i;
const KEYFRAMES_RE = /^@(?:-webkit-)?keyframes\b/i;

function walkFiles(dir: string, predicate: (filePath: string) => boolean): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (SKIP_DIRS.has(full)) continue;
      out.push(...walkFiles(full, predicate));
    } else if (entry.isFile() && predicate(full)) {
      out.push(full);
    }
  }
  return out.sort();
}

function stripCssComments(css: string): string {
  return css.replace(/\/\*[\s\S]*?\*\//g, '');
}

/** Removes `:global(...)` groups with balanced parentheses so global classes are not treated as local exports. */
function stripGlobalPseudo(selector: string): string {
  let out = '';
  let i = 0;
  while (i < selector.length) {
    if (selector.startsWith(':global(', i)) {
      let depth = 1;
      i += ':global('.length;
      while (i < selector.length && depth > 0) {
        if (selector[i] === '(') depth += 1;
        else if (selector[i] === ')') depth -= 1;
        i += 1;
      }
      out += ' ';
      continue;
    }
    out += selector[i];
    i += 1;
  }
  return out;
}

/** Extracts every local class name declared in selectors of a `.module.css` file. */
function declaredCssClasses(css: string): Set<string> {
  const clean = stripCssComments(css);
  const classes = new Set<string>();
  const stack: Array<'at-group' | 'rule' | 'keyframes'> = [];
  let buf = '';

  const scanSelector = (raw: string) => {
    let sel = raw.replace(/"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'/g, ' ');
    sel = sel.replace(/\[[^\]]*\]/g, ' ');
    sel = stripGlobalPseudo(sel);
    for (const m of sel.matchAll(/\.(-?[a-zA-Z_][a-zA-Z0-9_-]*)/g)) {
      classes.add(m[1]);
    }
  };

  let i = 0;
  while (i < clean.length) {
    const ch = clean[i];
    if (ch === '"' || ch === "'") {
      const q = ch;
      buf += ch;
      i += 1;
      while (i < clean.length) {
        buf += clean[i];
        if (clean[i] === '\\' && i + 1 < clean.length) {
          buf += clean[i + 1];
          i += 2;
          continue;
        }
        if (clean[i] === q) {
          i += 1;
          break;
        }
        i += 1;
      }
      continue;
    }
    if (ch === '{') {
      const header = buf.trim();
      buf = '';
      const top = stack.at(-1);
      if (top === 'keyframes') {
        stack.push('keyframes');
      } else if (top === 'rule') {
        const lastSemi = header.lastIndexOf(';');
        const nested = (lastSemi >= 0 ? header.slice(lastSemi + 1) : header).trim();
        if (AT_GROUP_RE.test(nested)) {
          stack.push('at-group');
        } else {
          if (!nested.startsWith('@')) scanSelector(nested);
          stack.push('rule');
        }
      } else if (AT_GROUP_RE.test(header)) {
        stack.push('at-group');
      } else if (KEYFRAMES_RE.test(header)) {
        stack.push('keyframes');
      } else if (header.startsWith('@')) {
        stack.push('rule');
      } else {
        scanSelector(header);
        stack.push('rule');
      }
      i += 1;
      continue;
    }
    if (ch === '}') {
      buf = '';
      stack.pop();
      i += 1;
      continue;
    }
    if (ch === ';' && (stack.length === 0 || stack.at(-1) === 'at-group')) {
      buf = '';
      i += 1;
      continue;
    }
    buf += ch;
    i += 1;
  }
  return classes;
}

/**
 * Strips `//` and block comments from TS/TSX source while preserving newlines (so line numbers
 * remain exact) and leaving single, double, and template strings intact.
 */
function stripTsComments(source: string): string {
  const out: string[] = [];
  const tplBraceDepth: number[] = [];
  let i = 0;

  while (i < source.length) {
    const ch = source[i];
    const next = source[i + 1];

    if (ch === "'" || ch === '"') {
      const q = ch;
      out.push(ch);
      i += 1;
      while (i < source.length) {
        out.push(source[i]);
        if (source[i] === '\\' && i + 1 < source.length) {
          out.push(source[i + 1]);
          i += 2;
          continue;
        }
        if (source[i] === q) {
          i += 1;
          break;
        }
        i += 1;
      }
      continue;
    }

    if (ch === '`') {
      out.push(ch);
      i += 1;
      while (i < source.length) {
        if (source[i] === '\\' && i + 1 < source.length) {
          out.push(source[i], source[i + 1]);
          i += 2;
          continue;
        }
        if (source[i] === '$' && source[i + 1] === '{') {
          out.push('${');
          tplBraceDepth.push(0);
          i += 2;
          break;
        }
        out.push(source[i]);
        if (source[i] === '`') {
          i += 1;
          break;
        }
        i += 1;
      }
      continue;
    }

    if (tplBraceDepth.length > 0) {
      if (ch === '{') {
        tplBraceDepth[tplBraceDepth.length - 1] += 1;
      } else if (ch === '}') {
        if (tplBraceDepth[tplBraceDepth.length - 1] === 0) {
          tplBraceDepth.pop();
          out.push('}');
          i += 1;
          while (i < source.length) {
            if (source[i] === '\\' && i + 1 < source.length) {
              out.push(source[i], source[i + 1]);
              i += 2;
              continue;
            }
            if (source[i] === '$' && source[i + 1] === '{') {
              out.push('${');
              tplBraceDepth.push(0);
              i += 2;
              break;
            }
            out.push(source[i]);
            if (source[i] === '`') {
              i += 1;
              break;
            }
            i += 1;
          }
          continue;
        }
        tplBraceDepth[tplBraceDepth.length - 1] -= 1;
      }
    }

    if (ch === '/' && next === '/') {
      i += 2;
      while (i < source.length && source[i] !== '\n') i += 1;
      continue;
    }

    if (ch === '/' && next === '*') {
      i += 2;
      while (i < source.length) {
        if (source[i] === '*' && source[i + 1] === '/') {
          i += 2;
          break;
        }
        if (source[i] === '\n') out.push('\n');
        i += 1;
      }
      continue;
    }

    out.push(ch);
    i += 1;
  }

  return out.join('');
}

function lineNumberAt(text: string, index: number): number {
  let line = 1;
  for (let i = 0; i < index; i += 1) {
    if (text[i] === '\n') line += 1;
  }
  return line;
}

describe('CSS Modules class-reference invariants', () => {
  it('resolves every CSS module class access across web/src/ against its imported .module.css file', () => {
    const cssFiles = walkFiles(SRC_DIR, (f) => f.endsWith('.module.css'));
    expect(cssFiles.length).toBeGreaterThan(0);

    const classesByFile = new Map<string, Set<string>>();
    for (const file of cssFiles) {
      classesByFile.set(file, declaredCssClasses(readFileSync(file, 'utf8')));
    }

    const tsFiles = walkFiles(SRC_DIR, (f) => /\.(?:ts|tsx)$/.test(f));
    const missing: string[] = [];
    let checkedRefs = 0;

    for (const file of tsFiles) {
      const source = stripTsComments(readFileSync(file, 'utf8'));
      const imports = [...source.matchAll(CSS_MODULE_IMPORT_RE)];
      if (imports.length === 0) continue;

      for (const imp of imports) {
        const ident = imp[1];
        const spec = imp[2];
        const resolved = spec.startsWith('@/')
          ? path.resolve(SRC_DIR, spec.slice(2))
          : path.resolve(path.dirname(file), spec);
        const classes = classesByFile.get(resolved);
        if (!classes) {
          missing.push(`${path.relative(SRC_DIR, file)}: missing CSS module "${spec}"`);
          continue;
        }

        const relTs = path.relative(SRC_DIR, file);
        const relCss = path.relative(SRC_DIR, resolved);

        // Dot property access: `styles.foo` / `studioStyles.bar`
        const dotRe = new RegExp(`(?<![A-Za-z0-9_$.])${ident}\\.([A-Za-z_$][A-Za-z0-9_$]*)`, 'g');
        for (const m of source.matchAll(dotRe)) {
          checkedRefs += 1;
          const prop = m[1];
          if (!classes.has(prop)) {
            missing.push(
              `${relTs}:${lineNumberAt(source, m.index)}: ${ident}.${prop} is not defined in ${relCss}`,
            );
          }
        }

        // Static string bracket access: `styles['btn-ghost']` / `styles["btn-xs"]`
        const staticBracketRe = new RegExp(
          `(?<![A-Za-z0-9_$.])${ident}\\[\\s*(?:'([^'\\n]+)'|"([^"\\n]+)")\\s*\\]`,
          'g',
        );
        for (const m of source.matchAll(staticBracketRe)) {
          checkedRefs += 1;
          const prop = m[1] ?? m[2];
          if (!classes.has(prop)) {
            missing.push(
              `${relTs}:${lineNumberAt(source, m.index)}: ${ident}['${prop}'] is not defined in ${relCss}`,
            );
          }
        }

        // Dynamic template bracket access: `styles[\`btn-${size}\`]` -> verify prefix/suffix exists
        const dynBracketRe = new RegExp(
          `(?<![A-Za-z0-9_$.])${ident}\\[\\s*\`([a-zA-Z0-9_-]+)\\$\\{[^}\\n]+\\}([^\`\\n]*)\`\\s*\\]`,
          'g',
        );
        for (const m of source.matchAll(dynBracketRe)) {
          checkedRefs += 1;
          const prefix = m[1];
          const suffix = m[2];
          const hasMatch = [...classes].some(
            (cls) =>
              cls.startsWith(prefix) &&
              cls.endsWith(suffix) &&
              cls.length > prefix.length + suffix.length,
          );
          if (!hasMatch) {
            missing.push(
              `${relTs}:${lineNumberAt(source, m.index)}: ${ident}[\`${prefix}\${...}${suffix}\`] matches no class in ${relCss}`,
            );
          }
        }
      }
    }

    expect(checkedRefs).toBeGreaterThan(0);
    expect(missing).toEqual([]);
  });

  it('extracts local classes cleanly across @media, :global(), attributes, and nested selectors', () => {
    const classes = declaredCssClasses(`
      /* .commentedOut { color: red; } */
      .card[data-state='open'] { opacity: 0.5; }
      :global([data-theme='dark']) .darkOnly { color: #fff; }
      :global(.notLocal) .isLocal { display: block; }
      @keyframes spin { from { transform: rotate(0deg); } to { transform: rotate(360deg); } }
      @media (max-width: 640px) {
        .compact { padding: 4px; }
      }
      .parent {
        color: inherit;
        & .nestedChild { gap: 4px; }
      }
    `);
    expect(classes).toEqual(new Set(['card', 'darkOnly', 'isLocal', 'compact', 'parent', 'nestedChild']));
  });
});
