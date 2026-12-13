import { describe, expect, it, vi } from 'vitest';
import type { QDialogActions } from '../QOverlays';
import { runFieldAction, UNGUARDED_DIALOG_ACTIONS } from './QOptionsField';

const guardedDialog = (): QDialogActions => ({
  requestClose: vi.fn(),
  requestCloseAnd: vi.fn(),
  requestGuard: vi.fn(),
});

describe('button field actions', () => {
  it("hand the action the options dialog's own actions, so leaving goes through its guard", () => {
    const dialog = guardedDialog();
    const leave = vi.fn();
    const onAction = vi.fn((_values: { n: number }, d: QDialogActions) => d.requestGuard(leave));

    runFieldAction({ onAction }, { n: 1 }, dialog);

    expect(onAction).toHaveBeenCalledWith({ n: 1 }, dialog);
    expect(dialog.requestGuard).toHaveBeenCalledWith(leave);
    // The guard, not the field, decides whether and when the dialog is left.
    expect(leave).not.toHaveBeenCalled();
  });

  it('run at once outside an options dialog, where there is nothing to guard', () => {
    const leave = vi.fn();
    const after = vi.fn();
    UNGUARDED_DIALOG_ACTIONS.requestGuard(leave);
    UNGUARDED_DIALOG_ACTIONS.requestCloseAnd(after);
    expect(leave).toHaveBeenCalledOnce();
    expect(after).toHaveBeenCalledOnce();
  });

  it('leave a field without an action alone', () => {
    expect(() => runFieldAction({}, {}, guardedDialog())).not.toThrow();
  });
});
