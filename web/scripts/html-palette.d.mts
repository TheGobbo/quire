export interface TokensPalette {
  light: Record<string, string>;
  dark: Record<string, string>;
}

export function readTokensPalette(tokensCss: string): TokensPalette;
export function readTokensPaletteFromFile(tokensCssPath: string): TokensPalette;
export function injectHtmlPalette(html: string, palette: TokensPalette): string;
