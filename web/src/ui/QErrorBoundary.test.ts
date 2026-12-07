import { readFileSync } from 'node:fs';
import path from 'node:path';
import { isValidElement, type ReactElement, type ReactNode } from 'react';
import { describe, expect, it, vi } from 'vitest';
import { QErrorBoundary, type QErrorBoundaryLabels, type QErrorBoundaryProps } from './QErrorBoundary';

const LABELS: QErrorBoundaryLabels = {
  title: 'Studio ran into an unexpected display error',
  body: 'Reload to recover, or reset local browser storage if a corrupted saved draft or asset prevents startup.',
  reload: 'Reload Studio',
  resetStorage: 'Reset browser storage...',
  resetConfirmTitle: 'Delete all local browser data?',
  resetConfirmBody:
    'This deletes saved browser drafts across all open tabs, uploaded fonts and assets, and saved preferences, then reloads Studio. Files exported to disk are not affected.',
  resetConfirmAction: 'Delete local data & reload',
  cancel: 'Cancel',
};

interface TestElementProps {
  children?: ReactNode;
  role?: string;
  disabled?: boolean;
  onClick?: () => unknown;
  'data-testid'?: string;
}

function findByTestId(node: ReactNode, testId: string): ReactElement<TestElementProps> | null {
  if (Array.isArray(node)) {
    for (const child of node) {
      const hit = findByTestId(child, testId);
      if (hit) return hit;
    }
    return null;
  }
  if (!isValidElement<TestElementProps>(node)) return null;
  if (node.props['data-testid'] === testId) return node;
  return findByTestId(node.props.children, testId);
}

function collectText(node: ReactNode): string {
  if (typeof node === 'string' || typeof node === 'number') return String(node);
  if (Array.isArray(node)) return node.map(collectText).join(' ');
  if (isValidElement<TestElementProps>(node)) return collectText(node.props.children);
  return '';
}

function createBoundaryInstance(props: QErrorBoundaryProps) {
  const boundary = new QErrorBoundary(props);
  // React class instances outside a mounted reconciler no-op `setState`; wire an immediate state updater.
  boundary.setState = ((
    updater:
      | Partial<QErrorBoundary['state']>
      | ((prev: QErrorBoundary['state']) => Partial<QErrorBoundary['state']> | null)
      | null,
    cb?: () => void,
  ) => {
    const patch = typeof updater === 'function' ? updater(boundary.state) : updater;
    if (patch) {
      boundary.state = { ...boundary.state, ...patch };
    }
    cb?.();
  }) as QErrorBoundary['setState'];
  return boundary;
}

describe('QErrorBoundary (R3B-03, R3B-05, R3B-16)', () => {
  it('renders children directly when no error is active', () => {
    const sentinel = 'healthy-studio-tree';
    const boundary = createBoundaryInstance({
      labels: LABELS,
      children: sentinel,
    });
    expect(boundary.render()).toBe(sentinel);
  });

  it('renders fallback on error and reloads without touching browser storage', () => {
    const onReload = vi.fn();
    const onResetStorage = vi.fn();
    const boundary = createBoundaryInstance({
      labels: LABELS,
      onReload,
      onResetStorage,
      children: null,
    });
    boundary.setState(QErrorBoundary.getDerivedStateFromError(new Error('render boom')));

    const tree = boundary.render();
    const root = findByTestId(tree, 'studio-error-boundary');
    expect(root).not.toBeNull();
    expect(root?.props.role).toBe('alert');
    expect(collectText(tree)).toContain(LABELS.title);
    expect(collectText(tree)).toContain(LABELS.body);
    expect(findByTestId(tree, 'error-boundary-reset-confirm')).toBeNull();

    const reloadBtn = findByTestId(tree, 'error-boundary-reload');
    expect(reloadBtn).not.toBeNull();
    reloadBtn?.props.onClick?.();
    expect(onReload).toHaveBeenCalledTimes(1);
    expect(onResetStorage).not.toHaveBeenCalled();
  });

  it('requires two-step inline confirmation before calling onResetStorage and supports cancel (R3B-05)', async () => {
    const onReload = vi.fn();
    const onResetStorage = vi.fn(async () => undefined);
    const boundary = createBoundaryInstance({
      labels: LABELS,
      onReload,
      onResetStorage,
      children: null,
    });
    boundary.setState(QErrorBoundary.getDerivedStateFromError(new Error('render boom')));

    // Step 1: initial reset button reveals confirmation panel and MUST NOT reset storage or reload.
    const cancelFocus = vi.fn();
    const resetFocus = vi.fn();
    const initialTree = boundary.render();
    const resetBtn = findByTestId(initialTree, 'error-boundary-reset');
    expect(resetBtn).not.toBeNull();
    const resetRef = (resetBtn as unknown as { ref?: { current: unknown } })?.ref;
    expect(resetRef).toBeDefined();
    resetBtn?.props.onClick?.();
    expect(onResetStorage).not.toHaveBeenCalled();
    expect(onReload).not.toHaveBeenCalled();

    const confirmTree = boundary.render();
    const confirmPanel = findByTestId(confirmTree, 'error-boundary-reset-confirm');
    expect(confirmPanel).not.toBeNull();
    expect(findByTestId(confirmTree, 'error-boundary-reset')).toBeNull();
    expect(collectText(confirmPanel)).toContain(LABELS.resetConfirmTitle);
    expect(collectText(confirmPanel)).toContain(LABELS.resetConfirmBody);

    // Cancel closes the confirmation panel without touching storage or reloading, restoring focus (`R3C-06`).
    const cancelBtn = findByTestId(confirmTree, 'error-boundary-reset-cancel');
    expect(cancelBtn).not.toBeNull();
    const cancelRef = (cancelBtn as unknown as { ref?: { current: unknown } })?.ref;
    expect(cancelRef).toBeDefined();
    if (resetRef) resetRef.current = { focus: resetFocus };
    if (cancelRef) cancelRef.current = { focus: cancelFocus };
    cancelBtn?.props.onClick?.();
    expect(resetFocus).toHaveBeenCalledTimes(1);
    expect(onResetStorage).not.toHaveBeenCalled();
    expect(onReload).not.toHaveBeenCalled();

    const cancelledTree = boundary.render();
    expect(findByTestId(cancelledTree, 'error-boundary-reset-confirm')).toBeNull();
    expect(findByTestId(cancelledTree, 'error-boundary-reset')).not.toBeNull();

    // Step 2: re-open focuses cancel button (`R3C-06`) and confirm calls onResetStorage once, then reloads.
    findByTestId(cancelledTree, 'error-boundary-reset')?.props.onClick?.();
    expect(cancelFocus).toHaveBeenCalledTimes(1);
    const reopenTree = boundary.render();
    const confirmActionBtn = findByTestId(reopenTree, 'error-boundary-reset-confirm-action');
    expect(confirmActionBtn).not.toBeNull();
    await confirmActionBtn?.props.onClick?.();
    expect(onResetStorage).toHaveBeenCalledTimes(1);
    expect(onReload).toHaveBeenCalledTimes(1);
  });

  it('omits reset controls when onResetStorage is not supplied', () => {
    const boundary = createBoundaryInstance({
      labels: LABELS,
      onReload: vi.fn(),
      children: null,
    });
    boundary.setState(QErrorBoundary.getDerivedStateFromError(new Error('boom')));
    const tree = boundary.render();
    expect(findByTestId(tree, 'error-boundary-reload')).not.toBeNull();
    expect(findByTestId(tree, 'error-boundary-reset')).toBeNull();
    expect(findByTestId(tree, 'error-boundary-reset-confirm')).toBeNull();
  });

  it('uses only verified tokens from tokens.css and keeps pure UI kit boundary (R3B-03, R3B-16)', () => {
    const uiDir = path.resolve(process.cwd(), 'src/ui');
    const tokensCss = readFileSync(path.resolve(process.cwd(), 'src/styles/tokens.css'), 'utf8');
    const boundaryCss = readFileSync(path.join(uiDir, 'QErrorBoundary.module.css'), 'utf8');
    const boundaryTsx = readFileSync(path.join(uiDir, 'QErrorBoundary.tsx'), 'utf8');

    const definedTokens = new Set(
      [...tokensCss.matchAll(/(--q-[a-z0-9-]+)\s*:/g)].map((m) => m[1]),
    );
    const usedTokens = [...boundaryCss.matchAll(/var\(\s*(--q-[a-z0-9-]+)\s*\)/g)].map((m) => m[1]);
    expect(usedTokens.length).toBeGreaterThan(0);
    for (const token of usedTokens) {
      expect(definedTokens.has(token), `Unknown token ${token} in QErrorBoundary.module.css`).toBe(
        true,
      );
    }
    expect(boundaryTsx).not.toMatch(/from\s+['"]@\/client\//);
    expect(boundaryTsx).not.toContain('componentDidCatch');
  });
});
