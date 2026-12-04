// 页面这边怎么用看图器:把某个 agent 改过的图片变成 ViewerImage,点了打开看图 / 对比。
import { Picker } from "nsh";
import type { Agent, FileChange } from "../data";
import { toast } from "../ui/toast";
import { t } from "../i18n";
import { isImagePath, PICS, type PicId } from "../images";
import { agentById, allAgents } from "../store";
import { openCompare, openViewer, type Rect, type ViewerImage } from "../ui/image-viewer";

function pic(id: PicId, a: Agent, path: string, which: "before" | "after"): ViewerImage {
  return { ...PICS[id], key: `${a.id}:${path}:${which}`, path, from: `${a.worktree} · ${a.project}` };
}

/** 它改过的图片(改后的版本)。 */
export function imagesOf(a: Agent): ViewerImage[] {
  return a.changes.filter((f) => f.image).map((f) => pic(f.image!.after, a, f.path, "after"));
}

export const imageChanges = (a: Agent): FileChange[] => a.changes.filter((f) => f.image);

/** 点了改动列表 / 等你卡片里的一张图:有改前就对比,新加的图直接看。 */
export function openChange(agentId: string, path: string) {
  const a = agentById(agentId);
  const f = a?.changes.find((c) => c.path === path);
  if (!a || !f?.image) return;
  if (f.image.before) void openCompare(pic(f.image.before, a, path, "before"), pic(f.image.after, a, path, "after"));
  else void openViewer(imagesOf(a), imagesOf(a).findIndex((i) => i.path === path));
}

/** 看它改过的所有图,从第 i 张开始。 */
export function openAgentImages(agentId: string, index: number) {
  const a = agentById(agentId);
  if (a) void openViewer(imagesOf(a), index);
}

/** 终端里点了图片路径:先在它的改动里找,再在别的 agent 里找同名的。找不到返回 false。 */
export function openImagePath(agentId: string, path: string, from: Rect | null): boolean {
  if (!isImagePath(path)) return false;
  const a = agentById(agentId);
  const tail = (p: string) => p.split("/").slice(-2).join("/");
  const lines = a ? [a, ...allAgents().filter((x) => x.id !== a.id)] : allAgents();
  for (const line of lines) {
    const list = imagesOf(line);
    const i = list.findIndex((img) => img.path === path || tail(img.path) === tail(path));
    if (i >= 0) {
      void openViewer(list, i, from);
      return true;
    }
  }
  return false;
}

/** 给 agent 发图:系统照片选择器选好,原型里给一句回执(真实版本传到电脑上,路径粘进它的输入)。 */
export async function sendPhotos(agentId: string) {
  const a = agentById(agentId);
  if (!a) return;
  let picked: { file: File }[] = [];
  try {
    picked = await Picker.pickImages({ multiple: true, limit: 9, maxDimension: 2048, quality: 0.85 });
  } catch {
    toast(t().home.albumFailed, { icon: "triangle-alert" });
    return;
  }
  if (!picked.length) return;
  const srcs = picked.map((p) => URL.createObjectURL(p.file));
  toast(t().home.sentTo(a.worktree, picked.length), { images: srcs, ms: 2800 });
}
