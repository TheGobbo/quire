import type { Ref } from 'react';
import { useI18n } from '@/i18n';
import { IMPORT_ACCEPT, MANUSCRIPT_ACCEPT } from '@/state/store/helpers';
import { type StudioState, useStudioSelector, useStudioStoreApi } from '@/state/studioStore';

type BookFileSurface = 'studio' | 'options' | null;

function bookFileSurface(): BookFileSurface {
  const dialogs = document.querySelectorAll('[role="dialog"], [role="alertdialog"]');
  if (!dialogs.length) return 'studio';
  // A loading shell, a dirty form or a second layer still owns the interaction.
  return dialogs.length === 1 &&
    dialogs[0]!.querySelector('[data-q-slot="options-dialog-body"]') !== null &&
    !document.querySelector('[role="alertdialog"], [data-q-confirm="true"], [data-q-dirty="true"]')
    ? 'options' : null;
}

function bookFilesAllowed(state: StudioState, surface: BookFileSurface, reading = false): boolean {
  if (state.route !== 'studio' || state.serverStopped || (state.structuralBusy && !reading)) return false;
  if (state.settingsOpen || state.formatGuideOpen || state.bookshelfOpen ||
      state.pendingReplace || state.pendingCombineFiles || state.exportPreflight) {
    return false;
  }
  return state.activeModal ? state.activeModal.kind === 'bookOptions' && surface === 'options' : surface === 'studio';
}

export function canReceiveBookFiles(state: StudioState, reading = false): boolean {
  return bookFilesAllowed(state, bookFileSurface(), reading);
}

export function BookFileInput({
  ref, testId = 'input-import-file', append = false,
}: { ref?: Ref<HTMLInputElement>; testId?: string; append?: boolean }) {
  const { t } = useI18n();
  const store = useStudioStoreApi();
  const projectGen = useStudioSelector((s) => s.projectGen);
  const accept = (state: StudioState, reading = false) => {
    if (state.projectGen !== projectGen || state.serverStopped) return false;
    if (canReceiveBookFiles(state, reading)) return true;
    store.getState().pushToast('warn', t('toast.chooseFileAgain'));
    return false;
  };
  return (
    <input
      key={projectGen}
      ref={ref}
      type="file"
      multiple={!append}
      accept={append ? MANUSCRIPT_ACCEPT : IMPORT_ACCEPT}
      tabIndex={-1}
      aria-label={t(append ? 'file.appendManuscript' : 'file.openFile')}
      className="q-sr-only"
      data-testid={testId}
      onChange={(e) => {
        const files = e.target.files;
        const state = store.getState();
        if (files?.length) {
          if (!append) void state.importDroppedFiles(files, accept);
          else if (accept(state)) void state.appendManuscript(files[0]!, undefined, (s) => accept(s, true));
        }
        e.target.value = '';
      }}
    />
  );
}
