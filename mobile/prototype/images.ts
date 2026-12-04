// 原型里的假图片(assets/img/,由 scratchpad 里的脚本用无头 Chrome 画出来的「像 App 的截图」)。
// 真实版本里:桌面先按手机屏幕缩好(preview)发过来,放大超过屏幕分辨率才取原图(full)。
import type { ViewerImage } from "./ui/image-viewer";
import iconAfter from "./assets/img/icon-after.png";
import iconAfterPreview from "./assets/img/icon-after.preview.png";
import iconBefore from "./assets/img/icon-before.png";
import iconBeforePreview from "./assets/img/icon-before.preview.png";
import loginAfter from "./assets/img/login-after.png";
import loginAfterPreview from "./assets/img/login-after.preview.jpg";
import loginBefore from "./assets/img/login-before.png";
import loginBeforePreview from "./assets/img/login-before.preview.jpg";
import pricingAfter from "./assets/img/pricing-after.png";
import pricingAfterPreview from "./assets/img/pricing-after.preview.jpg";
import pricingBefore from "./assets/img/pricing-before.png";
import pricingBeforePreview from "./assets/img/pricing-before.preview.jpg";
import relayFlow from "./assets/img/relay-flow.svg";

type Pic = Omit<ViewerImage, "key" | "path" | "from">;

export const PICS = {
  loginBefore: { name: "login.png", preview: loginBeforePreview, full: loginBefore, width: 780, height: 1688, format: "PNG" },
  loginAfter: { name: "login.png", preview: loginAfterPreview, full: loginAfter, width: 780, height: 1688, format: "PNG" },
  pricingBefore: { name: "pricing.png", preview: pricingBeforePreview, full: pricingBefore, width: 780, height: 3200, format: "PNG" },
  pricingAfter: { name: "pricing.png", preview: pricingAfterPreview, full: pricingAfter, width: 780, height: 4800, format: "PNG" },
  iconBefore: { name: "icon.png", preview: iconBeforePreview, full: iconBefore, width: 512, height: 512, format: "PNG", alpha: true },
  iconAfter: { name: "icon.png", preview: iconAfterPreview, full: iconAfter, width: 512, height: 512, format: "PNG", alpha: true },
  relayFlow: { name: "relay-flow.svg", preview: relayFlow, full: relayFlow, width: 720, height: 480, format: "SVG" },
} satisfies Record<string, Pic>;

export type PicId = keyof typeof PICS;

const IMAGE_EXT = /\.(png|jpe?g|gif|webp|svg)$/i;
export const isImagePath = (path: string) => IMAGE_EXT.test(path);
