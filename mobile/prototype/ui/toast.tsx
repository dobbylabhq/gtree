// 轻提示:一行字(可带一张小图),从底部浮上来,2 秒后自己消失。整个 App 共用一个,挂在根上。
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
  timer = setTimeout(() => current.set(null), opts.ms ?? 2200);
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
    <View testID="toast" class="max-w-[320px] flex-row items-center gap-2 rounded-full bg-primary py-2 pl-3 pr-4 shadow-lg" style={m.style}>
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
      <Text class="truncate text-sm font-medium text-primary-foreground">{props.msg.text}</Text>
    </View>
  );
}
