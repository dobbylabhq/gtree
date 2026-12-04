// 透明图底下的棋盘格:一张按尺寸生成的 SVG(pattern 平铺),不用一格一格画视图。
const cache = new Map<string, string>();

export function checkerUri(w: number, h: number, cell = 10, dark = false): string {
  const W = Math.max(1, Math.round(w));
  const H = Math.max(1, Math.round(h));
  const key = `${W}x${H}:${cell}:${dark}`;
  let uri = cache.get(key);
  if (!uri) {
    const [a, b] = dark ? ["#2a2a2d", "#1f1f22"] : ["#ffffff", "#e4e2df"];
    const svg =
      `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}">` +
      `<defs><pattern id="c" width="${cell * 2}" height="${cell * 2}" patternUnits="userSpaceOnUse">` +
      `<rect width="${cell * 2}" height="${cell * 2}" fill="${a}"/>` +
      `<rect width="${cell}" height="${cell}" fill="${b}"/><rect x="${cell}" y="${cell}" width="${cell}" height="${cell}" fill="${b}"/>` +
      `</pattern></defs><rect width="100%" height="100%" fill="url(#c)"/></svg>`;
    uri = `data:image/svg+xml,${encodeURIComponent(svg)}`;
    cache.set(key, uri);
  }
  return uri;
}
