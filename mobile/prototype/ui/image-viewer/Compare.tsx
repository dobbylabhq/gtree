// 改前改后对比(改动页里改过的图片):滑杆分割(默认)/ 叠加(调透明度)/ 并排。尺寸不同时标出来。
// 两张按同一个比例缩放(按较宽的那张铺满宽度),尺寸变了一眼能看出;长截图上下滚动,两张一起动。
import { cleanup, createAnimatedValue, createMotion, Image, reduceMotion, Scroll, signal, Text, untracked, View, windowSize } from "nsh";
import { Button } from "nsh/base";
import { Icon } from "../kit";
import { pushOverlay } from "../overlay";
import { checkerUri } from "./checker";
import { hiddenThumb, type CompareRequest, type ViewerImage } from "./state";
import { ImageActions } from "./Viewer";
import { t } from "../../i18n";

type Mode = "slider" | "overlay" | "side";
const MODES: { k: Mode; label: () => string }[] = [
  { k: "slider", label: () => t().misc.modeSlider },
  { k: "overlay", label: () => t().misc.modeOverlay },
  { k: "side", label: () => t().misc.modeSide },
];

export function Compare(props: { req: CompareRequest; onClosed: () => void }) {
  const { before, after } = props.req;
  const W = untracked(() => windowSize().width);
  const PAD = 12;
  const CW = W - PAD * 2;
  const maxW = Math.max(before.width, after.width);
  const k = CW / maxW;
  const bw = before.width * k;
  const bh = before.height * k;
  const aw = after.width * k;
  const ah = after.height * k;
  const stageH = Math.max(bh, ah);
  const sameSize = before.width === after.width && before.height === after.height;

  const mode = signal<Mode>("slider");
  const actions = signal(false);
  hiddenThumb.set(after.key);

  // 进出场:整层淡入,内容从缩略图那边微微放大(减少动态效果时动效自己落到终点)
  const layer = createMotion({ enter: "fadeIn", duration: 200 });
  const body = createMotion({ enter: "zoomIn", duration: 260 });
  let closing = false;
  const close = async () => {
    if (closing) return;
    closing = true;
    hiddenThumb.set(null);
    if (!untracked(reduceMotion)) await layer.play("fadeOut", { duration: 160 });
    props.onClosed();
  };
  cleanup(pushOverlay(() => void close()));

  // 滑杆:split 是分割线的 x(0..CW),拖动直接驱动它
  const split = createAnimatedValue(CW / 2);
  const splitC = split.interpolate({ inputRange: [0, CW], outputRange: [0, CW] });
  // 叠加:改后那张的透明度(0..1),由底部滑条驱动
  const TW = W - 32 - 96;
  const opx = createAnimatedValue(TW / 2);
  const op = opx.interpolate({ inputRange: [0, TW], outputRange: [0, 1] });
  let opNow = 0.5;

  const Img = (p: { img: ViewerImage; w: number; h: number }) => (
    <View style={{ width: p.w, height: p.h }}>
      <If when={p.img.alpha}>
        <Image src={checkerUri(p.w, p.h, 8)} style={{ position: "absolute", left: 0, top: 0, width: p.w, height: p.h }} />
      </If>
      <Image src={p.img.full} style={{ position: "absolute", left: 0, top: 0, width: p.w, height: p.h, objectFit: "fill" }} />
    </View>
  );

  return (
    <View testID="compare" class="absolute inset-0" style={{ zIndex: 50, backgroundColor: "#0c0c0d", ...layer.style }}>
      {/* 头 */}
      <View class="gap-2 px-2 pb-2 pt-[calc(env(safe-area-inset-top)+4px)]">
        <View class="flex-row items-center gap-1">
          <Button testID="compare-close" accessibilityLabel={t().common.close} onPress={() => void close()} class="size-11 items-center justify-center rounded-full active:opacity-60">
            <Icon name="x" size={22} color="primary-foreground" />
          </Button>
          <View class="flex-1">
            <Text class="truncate text-base font-semibold" style={{ color: "#fff" }}>
              {after.name}
            </Text>
            <Text class="truncate text-xs" style={{ color: "#ffffff99" }}>
              {t().misc.beforeAfter}{after.from ? ` · ${after.from}` : ""}
            </Text>
          </View>
          <Button testID="compare-share" accessibilityLabel={t().misc.share} onPress={() => actions.set(true)} class="size-11 items-center justify-center rounded-full active:opacity-60">
            <Icon name="share" size={22} color="primary-foreground" />
          </Button>
        </View>
        <View class="mx-2 flex-row rounded-full p-0.5" style={{ backgroundColor: "#ffffff1f" }}>
          <Each of={MODES}>
            {(m) => (
              <Button
                testID={`compare-${m().k}`}
                onPress={() => mode.set(m().k)}
                selected={mode() === m().k}
                class="h-8 flex-1 items-center justify-center rounded-full"
                style={{ backgroundColor: mode() === m().k ? "#ffffff" : "transparent" }}
              >
                <Text class="text-sm font-semibold" style={{ color: mode() === m().k ? "#111" : "#ffffffb3" }}>
                  {m().label()}
                </Text>
              </Button>
            )}
          </Each>
        </View>
        <View class="mx-2 flex-row items-center gap-1.5">
          <If
            when={!sameSize}
            else={
              <Text class="text-xs" style={{ color: "#ffffff99" }}>
                {t().misc.sizeSame} · {after.width} × {after.height}
              </Text>
            }
          >
            <Icon name="triangle-alert" size={14} color="term-warn" />
            <Text testID="compare-size" class="text-xs text-term-warn">
              {t().misc.sizeChanged}{before.width} × {before.height} → {after.width} × {after.height}
            </Text>
          </If>
        </View>
      </View>

      <View class="relative flex-1" style={body.style}>
        <Scroll class="flex-1" contentClass="px-3 pb-[calc(env(safe-area-inset-bottom)+96px)] pt-1">
          {/* 滑杆:改后在下,改前裁在分割线左边 */}
          <If when={mode() === "slider"}>
            <View
              testID="compare-stage"
              style={{ width: CW, height: stageH }}
              onPress={(e) => void split.spring(Math.max(0, Math.min(CW, e.position.x)), { stiffness: 300, damping: 30 })}
            >
              <Img img={after} w={aw} h={ah} />
              <View class="absolute left-0 top-0 overflow-hidden" style={{ width: CW, height: stageH, translate: [splitC.sub(CW), 0] }}>
                <View class="absolute left-0 top-0" style={{ width: CW, height: stageH, translate: [splitC.mul(-1).add(CW), 0] }}>
                  <View style={{ width: CW, height: stageH, backgroundColor: "#0c0c0d" }}>
                    <Img img={before} w={bw} h={bh} />
                  </View>
                </View>
              </View>
              <View class="absolute left-0 top-0" style={{ width: 2, height: stageH, backgroundColor: "#fff", translate: [splitC.sub(1), 0] }} />
            </View>
          </If>

          <If when={mode() === "overlay"}>
            <View
              testID="compare-stage"
              style={{ width: CW, height: stageH }}
              onPress={() => {
                // 点一下在改前 / 改后之间切
                opNow = opNow > 0.5 ? 0 : 1;
                void opx.spring(opNow * TW, { stiffness: 300, damping: 32 });
              }}
            >
              <Img img={before} w={bw} h={bh} />
              <View class="absolute left-0 top-0" style={{ opacity: op }}>
                <Img img={after} w={aw} h={ah} />
              </View>
            </View>
          </If>

          <If when={mode() === "side"}>
            <View class="flex-row gap-2">
              <Each of={[before, after]}>
                {(img, i) => {
                  const cw = (CW - 8) / 2;
                  const s = cw / maxW;
                  return (
                    <View class="gap-1.5" style={{ width: cw }}>
                      <Text class="text-xs font-semibold" style={{ color: "#ffffffcc" }}>
                        {i() === 0 ? t().misc.before : t().misc.after} · {img().width} × {img().height}
                      </Text>
                      <Img img={img()} w={img().width * s} h={img().height * s} />
                    </View>
                  );
                }}
              </Each>
            </View>
          </If>
        </Scroll>

        {/* 滑杆的把手:拖它(或点图上任意处)移动分割线 */}
        <If when={mode() === "slider"}>
          <Chip label={t().misc.before} left />
          <Chip label={t().misc.after} />
          <View
            testID="compare-handle"
            class="absolute top-0 bottom-0 items-center justify-center"
            style={{ left: PAD - 22, width: 44, translate: [splitC, 0] }}
            pan={{ x: split }}
            onPanEnd={(e) => {
              const v = e.value?.x ?? 0;
              if (v < 0 || v > CW) void split.spring(Math.max(0, Math.min(CW, v)), { stiffness: 300, damping: 30 });
            }}
          >
            <View class="size-9 flex-row items-center justify-center rounded-full shadow-lg" style={{ backgroundColor: "#fff" }}>
              <Icon name="chevron-left" size={14} color="primary" />
              <Icon name="chevron-right" size={14} color="primary" />
            </View>
          </View>
        </If>

        {/* 叠加:底部透明度滑条 */}
        <If when={mode() === "overlay"}>
          <View class="absolute inset-x-4 bottom-0 flex-row items-center gap-3 rounded-2xl px-4 py-3 mb-[calc(env(safe-area-inset-bottom)+12px)]" style={{ backgroundColor: "#1c1c1ee6" }}>
            <Text class="text-xs font-semibold" style={{ color: "#ffffffcc", width: 28 }}>
              {t().misc.before}
            </Text>
            <View testID="compare-opacity" class="h-8 justify-center" style={{ width: TW }}>
              <View class="h-1 rounded-full" style={{ width: TW, backgroundColor: "#ffffff40" }} />
              <View
                class="absolute size-7 rounded-full shadow-lg"
                style={{ left: -14, backgroundColor: "#fff", translate: [opx.interpolate({ inputRange: [0, TW], outputRange: [0, TW] }), 0] }}
                hitSlop={12}
                pan={{ x: opx }}
                onPanEnd={(e) => {
                  const v = Math.max(0, Math.min(TW, e.value?.x ?? 0));
                  opNow = v / TW;
                  void opx.spring(v, { stiffness: 300, damping: 30 });
                }}
              />
            </View>
            <Text class="text-xs font-semibold" style={{ color: "#ffffffcc", width: 28 }}>
              {t().misc.after}
            </Text>
          </View>
        </If>
      </View>

      <ImageActions open={actions()} image={after} onClose={() => actions.set(false)} />
    </View>
  );
}

function Chip(props: { label: string; left?: boolean }) {
  return (
    <View
      class={`absolute top-2 rounded-full px-2.5 py-1 ${props.left ? "left-5" : "right-5"}`}
      style={{ backgroundColor: "#000000a6", pointerEvents: "none" }}
    >
      <Text class="text-xs font-semibold" style={{ color: "#fff" }}>
        {props.label}
      </Text>
    </View>
  );
}
