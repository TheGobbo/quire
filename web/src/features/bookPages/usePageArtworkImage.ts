import { useMemo, useState } from 'react';
import type { ImageDiagnostic, LayoutSpec, PageArtworkFraming } from '@/client/types';
import { computePreviewPlacement, svgAspectError } from '@/features/panels/artworkFraming';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';

export function usePageArtworkImage(
  assetId: string | null,
  diagnostic: ImageDiagnostic | null,
  images: readonly ImageDiagnostic[],
) {
  const inBook = useMemo(() => images.find((i) => i.asset_id === assetId), [images, assetId]);
  const url = useAssetObjectUrl(assetId, assetId && !inBook ? 'pages' : undefined);
  const [loaded, setLoaded] = useState<{ url: string; w: number; h: number } | null>(null);
  // A page excluded from print may have no diagnostic. Use its own loaded image until measured.
  const natural = loaded?.url === url ? loaded : null;
  const svg = diagnostic?.limits?.svg_viewport ?? inBook?.limits?.svg_viewport;
  return {
    url,
    place(layout: LayoutSpec, framing: PageArtworkFraming, minZoom: number, scale = 1) {
      const inset = framing.fit === 'margins';
      const frame = diagnostic?.plate_fit === framing.fit ? diagnostic.limits?.plate_frame_mm : null;
      const width = frame?.[0] ??
        layout.trim_width_mm - (inset ? layout.margin_inner_mm + layout.margin_outer_mm : 0);
      const height = frame?.[1] ??
        layout.trim_height_mm - (inset ? layout.margin_top_mm + layout.margin_bottom_mm : 0);
      return computePreviewPlacement({
        srcW: diagnostic?.width_px ?? inBook?.width_px ?? svg?.[0] ?? natural?.w ?? 4,
        srcH: diagnostic?.height_px ?? inBook?.height_px ?? svg?.[1] ?? natural?.h ?? 3,
        aspectError: svgAspectError(svg),
        frameW: width * scale,
        frameH: height * scale,
        fit: framing.fit,
        rotation: framing.rotation,
        zoom: framing.zoom,
        minZoom,
        offsetX: framing.offset_x,
        offsetY: framing.offset_y,
      });
    },
    onLoad: (image: HTMLImageElement) => {
      if (url && image.naturalWidth > 0 && image.naturalHeight > 0) {
        setLoaded({ url, w: image.naturalWidth, h: image.naturalHeight });
      }
    },
  };
}
