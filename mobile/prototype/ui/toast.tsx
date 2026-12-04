// 轻提示:一句话(最多两行,可带一张小图),从底部浮上来,2 秒后自己消失(长的一句多留一会儿)。整个 App 共用一个,挂在根上。
// 浮在内容上面,不把下面的东西往下推;文案仍按一行能看懂来写,两行只是兜底。
import { createMotion, Image, signal, Text, View } from "nsh";
import type { ImageAsset } from "nsh";
import { Icon } from "./kit";
import type { IconName } from "./icons";

interface ToastMsg {
  id: number;
  text: string;
  icon?: IconName;
  images?: (string | ImageAsset)[];
}

const current = signal<ToastMsg | null>(null);
let seq = 0;
let timer: ReturnType<typeof setTimeout> | undefined;

export function toast(text: string, opts: { icon?: IconName; images?: (string | ImageAsset)[]; ms?: number } = {}) {
  current.set({ id: ++seq, text, icon: opts.icon, images: opts.images });
  if (timer) clearTimeout(timer);
  // 长句(大概要折成两行的)多留一会儿,来得及读完
  const min = text.length > 22 ? 3800 : 2200;
  timer = setTimeout(() => current.set(null), Math.max(opts.ms ?? 0, min));
}

/** 根上放一个;`dark` 时用在看图器这种黑底上。 */
export function ToastHost() {
  return (
    <View class="absolute inset-x-0 bottom-0 items-center pb-[calc(env(safe-area-inset-bottom)+88px)]" style={{ pointerEvents: "none", zIndex: 70 }}>
      <Each of={current() ? [current()!] : []} key={(t) => t.id}>
        {(t) => <ToastPill msg={t()} />}
      </Each>
    </View>
  );
}

function ToastPill(props: { msg: ToastMsg }) {
  const m = createMotion({ enter: "fadeInUp", duration: 220 });
  return (
    <View testID="toast" class="mx-4 max-w-[340px] flex-row items-center gap-2 rounded-[20px] bg-primary py-2 pl-3 pr-4 shadow-lg" style={m.style}>
      <If when={props.msg.images?.length}>
        <View class="flex-row">
          <Each of={(props.msg.images ?? []).slice(0, 3)}>
            {(src, i) => (
              <Image src={src()} class={`size-7 rounded-md border border-primary ${i() > 0 ? "-ml-3" : ""}`} style={{ objectFit: "cover" }} />
            )}
          </Each>
        </View>
      </If>
      <If when={props.msg.images?.length ? undefined : props.msg.icon}>
        {(icon) => <Icon name={icon()} size={16} color="primary-foreground" />}
      </If>
      <Text class="line-clamp-2 shrink text-sm leading-5 font-medium text-primary-foreground">{props.msg.text}</Text>
    </View>
  );
}
