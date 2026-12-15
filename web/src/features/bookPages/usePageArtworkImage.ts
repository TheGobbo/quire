import { useMemo, useState } from 'react';
import type { ImageDiagnostic, LayoutSpec, PageArtworkFraming, VolumeSettingsView } from '@/client/types';
import { computePreviewPlacement, svgAspectError } from '@/features/panels/artworkFraming';
import { useAssetPreviewUrl } from '@/features/useAssetObjectUrl';

export function usePageArtworkImage(
  assetId: string | null,
  diagnostic: ImageDiagnostic | null,
  images: readonly ImageDiagnostic[],
  settings: VolumeSettingsView | null,
) {
  const inBook = useMemo(() => images.find((i) => i.asset_id === assetId), [images, assetId]);
  const preview = useAssetPreviewUrl(assetId, assetId && !inBook ? 'pages' : undefined);
  const [loaded, setLoaded] = useState<{ url: string; w: number; h: number } | null>(null);
  const url = preview?.url;
  const vector = preview?.mime.split(';', 1)[0].trim().toLowerCase() === 'image/svg+xml';
  // An excluded page can share the viewport of a printed page, never its framing or DPI.
  const svg = useMemo(() => {
    if (!vector || !assetId) return null;
    return diagnostic?.limits?.svg_viewport ?? inBook?.limits?.svg_viewport ??
      settings?.unprinted_page_svg_viewports?.[assetId] ??
      settings?.artwork_diagnostics?.find((d) =>
        d.asset_id === assetId && d.limits?.svg_viewport)?.limits?.svg_viewport;
  }, [vector, assetId, diagnostic, inBook, settings]);
  const natural = loaded?.url === url ? loaded : null;
  // While bytes change under one name, retain the visible image at its own size.
  const refreshing = preview === undefined || preview?.current === false;
  const srcW = refreshing ? natural?.w : vector ? svg?.[0]
    : diagnostic?.width_px ?? inBook?.width_px ?? natural?.w;
  const srcH = refreshing ? natural?.h : vector ? svg?.[1]
    : diagnostic?.height_px ?? inBook?.height_px ?? natural?.h;
  return {
    url,
    refreshing,
    place(layout: LayoutSpec, framing: PageArtworkFraming, minZoom: number, scale = 1) {
      if (!preview || !srcW || !srcH) return null;
      const inset = framing.fit === 'margins';
      const frame = diagnostic?.plate_fit === framing.fit ? diagnostic.limits?.plate_frame_mm : null;
      const width = frame?.[0] ??
        layout.trim_width_mm - (inset ? layout.margin_inner_mm + layout.margin_outer_mm : 0);
      const height = frame?.[1] ??
        layout.trim_height_mm - (inset ? layout.margin_top_mm + layout.margin_bottom_mm : 0);
      return computePreviewPlacement({
        srcW,
        srcH,
        aspectError: vector ? svgAspectError([srcW, srcH]) : 0,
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
      const w = vector ? svg?.[0] : image.naturalWidth;
      const h = vector ? svg?.[1] : image.naturalHeight;
      if (url && w && h) setLoaded({ url, w, h });
    },
  };
}
