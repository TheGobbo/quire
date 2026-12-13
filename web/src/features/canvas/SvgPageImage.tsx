import { memo, useLayoutEffect, useRef } from 'react';

function supportsBlobUrls(): boolean {
  return (
    typeof window !== 'undefined' &&
    typeof URL !== 'undefined' &&
    typeof URL.createObjectURL === 'function' &&
    typeof URL.revokeObjectURL === 'function' &&
    typeof Blob !== 'undefined'
  );
}

/**
 * Renders a self-contained Typst page SVG as a single `<img>` backed by a Blob URL.
 * Keeping the SVG out of the live DOM avoids tens of thousands of glyph `<use>`/`<path>`
 * nodes per spread while preserving crisp vector scaling at every zoom level.
 */
export const SvgPageImage = memo(function SvgPageImage({
  svg,
  className,
}: {
  svg: string;
  className?: string;
}) {
  const imgRef = useRef<HTMLImageElement | null>(null);
  const canUseBlobUrl = supportsBlobUrls();

  useLayoutEffect(() => {
    if (!canUseBlobUrl || !svg) return;
    const img = imgRef.current;
    if (!img) return;
    const url = URL.createObjectURL(new Blob([svg], { type: 'image/svg+xml;charset=utf-8' }));
    img.src = url;
    return () => {
      img.removeAttribute('src');
      URL.revokeObjectURL(url);
    };
  }, [canUseBlobUrl, svg]);

  if (!svg) {
    return <div className={className} />;
  }

  if (!canUseBlobUrl) {
    return (
      <div
        className={className}
        // Fallback for non-browser environments without Blob URL support.
        dangerouslySetInnerHTML={{ __html: svg }}
      />
    );
  }

  return (
    <div className={className}>
      <img ref={imgRef} alt="" draggable={false} decoding="sync" />
    </div>
  );
});
