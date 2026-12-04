// 看图器的状态:打开请求、缩略图登记(做「从点击处放大」要量它的位置)、正被放大的那张缩略图(藏起来)。
import { signal, type ViewRef } from "nsh";
import type { ImageAsset } from "nsh";

export type Src = string | ImageAsset;

/** 一张要看的图。 */
export interface ViewerImage {
  /** 唯一键:同一张图的缩略图用同一个键登记,看图器据此飞回原位。 */
  key: string;
  /** 文件名。 */
  name: string;
  /** 在仓库里的路径(「复制路径」「在电脑上打开」用)。 */
  path: string;
  /** 首屏显示的版本(按手机屏幕缩好的)。 */
  preview: Src;
  /** 原图:放大超过屏幕分辨率才去取。 */
  full: Src;
  /** 有就在放大时现取原图(真连电脑:经加密通道取回),取到的地址换掉 `full`。 */
  loadFull?: () => Promise<string>;
  /** 原图像素尺寸。 */
  width: number;
  height: number;
  format: string;
  /** 带透明通道:底下画棋盘格。 */
  alpha?: boolean;
  /** 来自谁:「pricing-v2 · shop-web」。 */
  from?: string;
}

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface ViewerRequest {
  id: number;
  images: ViewerImage[];
  index: number;
  /** 打开时缩略图在屏幕上的位置;没有就从中间淡入放大。 */
  from: Rect | null;
}

export interface CompareRequest {
  id: number;
  before: ViewerImage;
  after: ViewerImage;
  from: Rect | null;
}

export const viewerReq = signal<ViewerRequest | null>(null);
export const compareReq = signal<CompareRequest | null>(null);
/** 正在看图器里显示的那张的键:对应的缩略图隐身,飞回时正好落在空位上。 */
export const hiddenThumb = signal<string | null>(null);

const thumbs = new Map<string, ViewRef>();
export function registerThumb(key: string, ref: ViewRef) {
  thumbs.set(key, ref);
}
export function unregisterThumb(key: string, ref: ViewRef) {
  if (thumbs.get(key) === ref) thumbs.delete(key);
}

/** 缩略图在屏幕上的位置(不在屏幕上就是 null)。 */
export async function measureThumb(key: string): Promise<Rect | null> {
  const ref = thumbs.get(key);
  if (!ref) return null;
  try {
    const m = await ref.measure();
    if (!m || m.bounds.size.width < 1) return null;
    return { x: m.pagePosition.x, y: m.pagePosition.y, w: m.bounds.size.width, h: m.bounds.size.height };
  } catch {
    return null;
  }
}

let seq = 0;

/** 打开看图器:`from` 给了就从那个矩形放大(比如终端里点中的路径),否则找登记过的缩略图。 */
export async function openViewer(images: ViewerImage[], index = 0, from?: Rect | null) {
  if (!images.length) return;
  const rect = from ?? (await measureThumb(images[index].key));
  viewerReq.set({ id: ++seq, images, index: Math.max(0, Math.min(images.length - 1, index)), from: rect });
}

/** 打开改前改后对比。 */
export async function openCompare(before: ViewerImage, after: ViewerImage) {
  const rect = await measureThumb(after.key);
  compareReq.set({ id: ++seq, before, after, from: rect });
}
