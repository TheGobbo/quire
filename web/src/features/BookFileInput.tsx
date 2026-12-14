import type { Ref } from 'react';
import { useI18n } from '@/i18n';
import { IMPORT_ACCEPT } from '@/state/store/helpers';
import { useStudioSelector } from '@/state/studioStore';

/** The landing card and File ribbon accept the same books and use the same drop workflow. */
export function BookFileInput({ ref }: { ref: Ref<HTMLInputElement> }) {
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
      data-testid="input-import-file"
      onChange={(e) => {
        const files = e.target.files;
        if (files?.length) void importDroppedFiles(files);
        e.target.value = '';
      }}
    />
  );
}
