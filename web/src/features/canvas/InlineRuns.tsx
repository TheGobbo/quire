import { Fragment } from 'react';
import type { Inline } from '@/client/types';
import styles from './TextEditView.module.css';

export interface InlineRunsProps {
  inlines?: readonly Inline[] | null;
  fallbackText: string;
  footnoteLabel: string;
}

/**
 * Pure semantic renderer for `quire-core`'s `Inline[]` AST inside Text view.
 * Renders real typography (strong, emphasis, super/subscript, line breaks, native ruby,
 * and quiet inline footnote chips) without introducing WYSIWYG or `contentEditable`.
 */
export function InlineRuns({ inlines, fallbackText, footnoteLabel }: InlineRunsProps) {
  if (!inlines || inlines.length === 0) {
    return <>{fallbackText}</>;
  }
  return <>{renderInlineList(inlines, footnoteLabel, 'r')}</>;
}

function renderInlineList(
  inlines: readonly Inline[],
  footnoteLabel: string,
  keyPrefix: string,
) {
  return inlines.map((node, i) => {
    const key = `${keyPrefix}-${i}`;
    switch (node.type) {
      case 'text':
        return <Fragment key={key}>{node.data}</Fragment>;
      case 'strong':
        return (
          <strong key={key}>
            {renderInlineList(node.data, footnoteLabel, `${key}-b`)}
          </strong>
        );
      case 'emphasis':
        return (
          <em key={key}>
            {renderInlineList(node.data, footnoteLabel, `${key}-i`)}
          </em>
        );
      case 'superscript':
        return <sup key={key}>{node.data}</sup>;
      case 'subscript':
        return <sub key={key}>{node.data}</sub>;
      case 'line_break':
        return <br key={key} />;
      case 'ruby':
        return (
          <ruby key={key} className={styles.inlineRuby}>
            {node.data.base}
            <rp>(</rp>
            <rt>{node.data.annotation}</rt>
            <rp>)</rp>
          </ruby>
        );
      case 'footnote':
        return (
          <span
            key={key}
            className={styles.inlineFootnote}
            data-testid="inline-footnote"
          >
            <span className={styles.inlineFootnoteBadge}>{footnoteLabel}</span>
            <span className={styles.inlineFootnoteText}>
              {renderInlineList(node.data, footnoteLabel, `${key}-fn`)}
            </span>
          </span>
        );
    }
  });
}
