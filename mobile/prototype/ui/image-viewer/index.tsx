// 看图器组件的对外接口:页面只用这里的东西,换实现不动页面。
//   <Thumb image={…} onPress={() => openViewer(list, i)} />   缩略图(登记位置,放大 / 飞回用)
//   openViewer(images, index, fromRect?)                       全屏看图(多张左右翻)
//   openCompare(before, after)                                  改前改后对比
//   <ImageViewerHost />                                         挂在 App 根上一次
import { Compare } from "./Compare";
import { compareReq, viewerReq } from "./state";
import { Viewer } from "./Viewer";

export { openCompare, openViewer, type Rect, type ViewerImage } from "./state";
export { Thumb } from "./Thumb";

export function ImageViewerHost() {
  return (
    <>
      <Each of={viewerReq() ? [viewerReq()!] : []} key={(r) => r.id}>
        {(r) => <Viewer req={r()} onClosed={() => viewerReq.set(null)} />}
      </Each>
      <Each of={compareReq() ? [compareReq()!] : []} key={(r) => r.id}>
        {(r) => <Compare req={r()} onClosed={() => compareReq.set(null)} />}
      </Each>
    </>
  );
}

/** 看图器 / 对比开着(终端页据此收起键盘)。 */
export const viewerOpen = () => !!viewerReq() || !!compareReq();
