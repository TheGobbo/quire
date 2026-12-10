import { type ComponentType, useMemo, useState } from 'react';
import { QBadge, QInput, QSectionHeading, QSegmentedControl } from '@/ui';
import * as AllIcons from '@/ui/icons';
import type { IconProps } from '@/ui/icons';
import styles from './KitchenSink.module.css';

type IconSizeMode = '12' | '13' | '15' | 'ribbon';

const ICON_GROUPS: ReadonlyArray<{ title: string; names: readonly string[] }> = [
  {
    title: 'Bookbinding & Imposition',
    names: [
      'Book',
      'BookMarked',
      'BookOpen',
      'Creep',
      'CropMarks',
      'FlipSide',
      'Layers',
      'OrientLandscape',
      'OrientPortrait',
      'PageFrame',
      'Printer',
      'RotateSheet',
      'Ruler',
      'Scissors',
      'SheetFold',
      'Split',
      'StackedPages',
    ],
  },
  {
    title: 'Typography, Text & Assets',
    names: [
      'AlignLeft',
      'AlignCenter',
      'AlignRight',
      'Code2',
      'DropCap',
      'Eraser',
      'FileEdit',
      'FileText',
      'Fleuron',
      'FoldVertical',
      'Image',
      'InkDrop',
      'Palette',
      'Pencil',
      'Quote',
      'Replace',
      'Type',
    ],
  },
  {
    title: 'Workspace, Files & Actions',
    names: [
      'ArrowLeft',
      'Check',
      'ChevronDown',
      'ChevronLeft',
      'ChevronRight',
      'ChevronUp',
      'Copy',
      'Download',
      'ExternalLink',
      'Eye',
      'EyeOff',
      'FileDown',
      'FolderMinus',
      'FolderOpen',
      'FolderPlus',
      'FolderTree',
      'GraduationCap',
      'History',
      'Link2',
      'Maximize',
      'Moon',
      'MoveHorizontal',
      'Package',
      'PanelLeft',
      'Play',
      'Power',
      'Redo2',
      'RefreshCw',
      'RotateCcw',
      'RotateCw',
      'Save',
      'Search',
      'Settings',
      'SlidersHorizontal',
      'Sun',
      'Trash2',
      'TriangleAlert',
      'Undo2',
      'Upload',
      'X',
      'ZoomIn',
      'ZoomOut',
    ],
  },
];

type IconEntry = { name: string; Component: ComponentType<IconProps> };

function collectIconEntries(): { groups: Array<{ title: string; items: IconEntry[] }>; total: number } {
  const byName = new Map<string, ComponentType<IconProps>>();
  for (const [name, value] of Object.entries(AllIcons)) {
    if (typeof value === 'function') {
      byName.set(name, value as ComponentType<IconProps>);
    }
  }
  const seen = new Set<string>();
  const groups: Array<{ title: string; items: IconEntry[] }> = [];

  for (const group of ICON_GROUPS) {
    const items: IconEntry[] = [];
    for (const name of group.names) {
      const Component = byName.get(name);
      if (Component) {
        items.push({ name, Component });
        seen.add(name);
      }
    }
    if (items.length > 0) groups.push({ title: group.title, items });
  }

  // Catch any newly exported icon automatically so the dictionary never drifts.
  const extras: IconEntry[] = [];
  for (const [name, Component] of byName) {
    if (!seen.has(name)) extras.push({ name, Component });
  }
  if (extras.length > 0) {
    extras.sort((a, b) => a.name.localeCompare(b.name));
    groups.push({ title: 'Uncategorized Exports', items: extras });
  }

  return { groups, total: byName.size };
}

export function IconDictionarySection() {
  const [sizeMode, setSizeMode] = useState<IconSizeMode>('15');
  const [query, setQuery] = useState('');
  const { groups, total } = useMemo(() => collectIconEntries(), []);
  const filter = query.trim().toLowerCase();

  const filtered = useMemo(
    () =>
      groups
        .map((g) => ({
          title: g.title,
          items: filter ? g.items.filter((i) => i.name.toLowerCase().includes(filter)) : g.items,
        }))
        .filter((g) => g.items.length > 0),
    [groups, filter],
  );

  const visibleCount = filtered.reduce((sum, g) => sum + g.items.length, 0);
  const px = sizeMode === '12' ? 12 : sizeMode === '13' ? 13 : sizeMode === 'ribbon' ? 20 : 15;
  const strokeWidth = sizeMode === 'ribbon' ? 1.75 : 2;

  return (
    <section id="icons" className={styles.card} data-testid="ks-icons-section">
      <div className={styles.sectionHeaderRow}>
        <div className={styles.sectionHeaderGrow}>
          <QSectionHeading ruled as="h2" icon={<AllIcons.Fleuron size={15} aria-hidden="true" />}>
            Icon Dictionary
          </QSectionHeading>
        </div>
        <div className={styles.iconControls}>
          <QBadge tone="neutral" testId="ks-icon-count">
            {visibleCount === total ? `${total} icons` : `${visibleCount} / ${total}`}
          </QBadge>
          <div className={styles.iconSearch}>
            <QInput
              ariaLabel="Filter icons"
              placeholder="Filter icon name..."
              value={query}
              testId="ks-icon-filter"
              onChange={setQuery}
            />
          </div>
          <QSegmentedControl<IconSizeMode>
            ariaLabel="Icon preview size"
            value={sizeMode}
            testId="ks-icon-size-mode"
            onChange={setSizeMode}
            options={[
              { value: '12', label: '12px' },
              { value: '13', label: '13px' },
              { value: '15', label: '15px' },
              { value: 'ribbon', label: '20px ribbon' },
            ]}
          />
        </div>
      </div>

      {filtered.length === 0 ? (
        <p className={styles.helperText}>No icons match "{query}".</p>
      ) : (
        filtered.map((group) => (
          <div key={group.title} className={styles.iconGroup}>
            <span className={styles.iconGroupTitle}>
              {group.title} ({group.items.length})
            </span>
            <div className={styles.iconGrid}>
              {group.items.map(({ name, Component }) => (
                <div
                  key={name}
                  className={`${styles.iconTile} ${sizeMode === 'ribbon' ? styles.iconTileRibbon : ''}`}
                  data-testid={`ks-icon-${name}`}
                  data-q-tip={`${name} (${px}px, stroke ${strokeWidth})`}
                >
                  <Component size={px} strokeWidth={strokeWidth} aria-hidden="true" />
                  <span className={styles.iconName}>{name}</span>
                </div>
              ))}
            </div>
          </div>
        ))
      )}
    </section>
  );
}
