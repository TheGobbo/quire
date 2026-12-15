import React, { createContext, useContext } from 'react';

export interface QUiLabels {
  back: string;
  close: string;
  dismissDialog: string;
  loading: string;
  dismissNotice: string;
  increaseValue: (label: string) => string;
  decreaseValue: (label: string) => string;
  fallbackValueLabel: string;
  showPreview: string;
  hidePreview: string;
  notToScale: string;
  caseLabels: {
    asWritten: string;
    uppercase: string;
    smallCaps: string;
  };
}

const DEFAULT_UI_LABELS: QUiLabels = {
  back: 'Back',
  close: 'Close',
  dismissDialog: 'Dismiss dialog',
  loading: 'Loading…',
  dismissNotice: 'Dismiss notification',
  increaseValue: (label: string) => `Increase ${label}`,
  decreaseValue: (label: string) => `Decrease ${label}`,
  fallbackValueLabel: 'value',
  showPreview: 'Show preview',
  hidePreview: 'Hide preview',
  notToScale: 'Not to scale',
  caseLabels: {
    asWritten: 'As written',
    uppercase: 'Uppercase',
    smallCaps: 'Small caps',
  },
};

const UiLabelsContext = createContext<QUiLabels>(DEFAULT_UI_LABELS);

export function QUiLabelsProvider({
  value,
  children,
}: {
  value: QUiLabels;
  children: React.ReactNode;
}) {
  return <UiLabelsContext.Provider value={value}>{children}</UiLabelsContext.Provider>;
}

export function useUiLabels(): QUiLabels {
  return useContext(UiLabelsContext);
}
