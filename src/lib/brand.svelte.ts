// Runtime product identity for the web UI. The frontend bundle contains no
// product-name literal; the Rust bootstrap payload supplies the display name
// and handle so the built WebView2 renderer memory stays neutral under Stealth
// Evasion and shows the product name only in a normal build.
export const brand = $state({ name: 'Assistant', handle: 'Assistant' });

export function setBrand(name: string | null | undefined, handle: string | null | undefined): void {
  brand.name = name && name.trim() ? name.trim() : 'Assistant';
  brand.handle = handle && handle.trim() ? handle.trim() : 'Assistant';
}
