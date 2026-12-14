import type { Ref } from 'react';
import { useI18n } from '@/i18n';
import { IMPORT_ACCEPT } from '@/state/store/helpers';
import { useStudioSelector } from '@/state/studioStore';

/** All Open File actions accept the same books and use the same drop workflow. */
export function BookFileInput({ ref, testId = 'input-import-file' }: { ref: Ref<HTMLInputElement>; testId?: string }) {
  const { t } = useI18n();
  const importDroppedFiles = useStudioSelector((s) => s.importDroppedFiles);
  return (
    <input
      ref={ref}
      type="file"
      multiple
      accept={IMPORT_ACCEPT}
      tabIndex={-1}
      aria-label={t('file.openFile')}
      className="q-sr-only"
      data-testid={testId}
      onChange={(e) => {
        const files = e.target.files;
        if (files?.length) void importDroppedFiles(files);
        e.target.value = '';
      }}
    />
  );
}
