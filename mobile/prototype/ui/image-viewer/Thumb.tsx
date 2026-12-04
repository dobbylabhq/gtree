// 缩略图:登记自己的位置(看图器从这里放大、关的时候飞回这里),看图器开着时把自己藏起来。
import { cleanup, Image, type JSX, View, type ViewRef } from "nsh";
import { checkerUri } from "./checker";
import { t } from "../../i18n";
import { hiddenThumb, registerThumb, unregisterThumb, type ViewerImage } from "./state";

export function Thumb(props: {
  image: ViewerImage;
  size?: number;
  width?: number;
  height?: number;
  onPress?: () => void;
  onLongPress?: () => void;
  class?: string;
  testID?: string;
  /** 角标(比如「改前 → 改后」)。 */
  badge?: JSX.Element;
}) {
  let ref: ViewRef | undefined;
  const key = props.image.key;
  cleanup(() => ref && unregisterThumb(key, ref));
  const w = () => props.width ?? props.size ?? 56;
  const h = () => props.height ?? props.size ?? 56;
  const tall = () => props.image.height / props.image.width > 1.6;
  return (
    <View
      ref={(r) => {
        ref = r;
        registerThumb(key, r);
      }}
      testID={props.testID}
      onPress={props.onPress}
      onLongPress={props.onLongPress}
      accessibilityLabel={t().misc.viewImage(props.image.name)}
      class={`overflow-hidden rounded-lg border border-border bg-muted active:opacity-70 ${props.class ?? ""}`}
      style={{ width: w(), height: h(), opacity: hiddenThumb() === key ? 0 : 1 }}
    >
      <If when={props.image.alpha}>
        <Image src={checkerUri(w(), h(), 6)} style={{ position: "absolute", left: 0, top: 0, width: w(), height: h(), pointerEvents: "none" }} />
      </If>
      <Image
        src={props.image.preview}
        style={{ width: w(), height: h(), objectFit: "cover", objectPosition: tall() ? "top" : "center", pointerEvents: "none" }}
      />
      {props.badge}
    </View>
  );
}
