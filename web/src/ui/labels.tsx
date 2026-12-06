import React, { createContext, useContext } from 'react';

export interface QUiLabels {
  back: string;
  dismissDialog: string;
  dismissNotice: string;
  increaseValue: (label: string) => string;
  decreaseValue: (label: string) => string;
  fallbackValueLabel: string;
}

const DEFAULT_UI_LABELS: QUiLabels = {
  back: 'Back',
  dismissDialog: 'Dismiss dialog',
  dismissNotice: 'Dismiss notification',
  increaseValue: (label: string) => `Increase ${label}`,
  decreaseValue: (label: string) => `Decrease ${label}`,
  fallbackValueLabel: 'value',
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
