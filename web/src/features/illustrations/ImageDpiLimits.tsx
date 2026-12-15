import type { ImageDiagnostic } from '@/client/types';
import { useI18n } from '@/i18n';
import { QSegmentedControl } from '@/ui';
import styles from './Illustrations.module.css';

interface ImageDpiLimitsProps {
  images: ImageDiagnostic[];
  scope?: string;
  disabled: boolean;
  onChange: (enabled: boolean) => Promise<boolean>;
}

export function ImageDpiLimits({ images, scope, disabled, onChange }: ImageDpiLimitsProps) {
  const { t, formatNumber } = useI18n();
  // A placement change can alter eligibility. Wait for the engine's next inventory.
  if (images.some((item) => item.limits === null)) {
    return <div className={styles.dpiLimits} role="note">{t('images.recheckDpi')}</div>;
  }
  const eligible = images.filter((item) => item.dpi_cap_eligible);
  const total = eligible.length;
  if (total < 2) return null;
  const enabled = eligible.filter((item) => item.cap_to_natural_size).length;
  const dpi = eligible[0].limits?.dpi_marks.find((m) => m.is_cap)?.dpi;
  if (dpi == null) return null;
  const label = `${t('images.dpiLimits')} · ${formatNumber(enabled, 0)}/${formatNumber(total, 0)}`;
  const tip = t('images.dpiLimitsTip', {
    enabled: formatNumber(enabled, 0), total: formatNumber(total, 0), dpi: formatNumber(dpi, 0),
  });
  return (
    <div className={styles.dpiLimits} data-testid="image-dpi-limits">
      {scope && <div className={styles.allBooks}>{scope}</div>}
      <QSegmentedControl
        ariaLabel={tip}
        label={label}
        title={tip}
        disabled={disabled}
        value={enabled === total ? 'on' : enabled === 0 ? 'off' : 'mixed'}
        options={[
          { value: 'on', label: t('images.dpiAllOn'), testId: 'image-dpi-all-on' },
          { value: 'off', label: t('images.dpiAllOff'), testId: 'image-dpi-all-off' },
        ]}
        onChange={(value) => onChange(value === 'on')}
      />
    </div>
  );
}
