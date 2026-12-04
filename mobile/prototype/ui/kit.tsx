// 原型自己的样式层(在 nsh/base 之上):按钮、图标、状态点、页头、卡片。
// 颜色只走 theme.json 里的语义 token:danger 需要你 / warn 有风险 / ai 在干活 / ok git 的新增。
import { fontScale, Image, type JSX, Text, token, View } from "nsh";
import { Button } from "nsh/base";
import type { Status } from "../data";
import { nav } from "../nav";
import { type IconName, iconUri } from "./icons";
import { t } from "../i18n";

type TokenName = Parameters<typeof token>[0];

export function Icon(props: { name: IconName; size?: number; color?: TokenName; stroke?: number }) {
  return (
    <Image
      src={iconUri(props.name, props.stroke ?? 2)}
      style={{
        width: props.size ?? 20,
        height: props.size ?? 20,
        tintColor: String(token(props.color ?? "foreground")),
        pointerEvents: "none",
      }}
    />
  );
}

export type BtnTone = "primary" | "secondary" | "ghost" | "danger";

const toneClass: Record<BtnTone, string> = {
  primary: "bg-primary active:opacity-80",
  secondary: "bg-secondary active:bg-accent",
  ghost: "active:bg-muted",
  danger: "bg-danger active:opacity-80",
};
const toneText: Record<BtnTone, string> = {
  primary: "text-primary-foreground",
  secondary: "text-secondary-foreground",
  ghost: "text-foreground",
  danger: "text-on-danger",
};

/** 按钮:主操作 primary、不可逆的 danger、其余 secondary(同桌面 gtree 的规矩)。 */
export function Btn(props: {
  label: string;
  tone?: BtnTone;
  onPress: () => void;
  hint?: string;
  icon?: IconName;
  disabled?: boolean;
  grow?: boolean;
  testID?: string;
  size?: "md" | "lg";
}) {
  const tone = () => props.tone ?? "secondary";
  return (
    <Button
      testID={props.testID}
      disabled={props.disabled}
      onPress={props.onPress}
      class={`min-h-11 flex-row items-center justify-center gap-2 rounded-(--radius-control) ${props.hint ? "px-3" : "px-4"} transition-transform duration-150 active:scale-[0.98] disabled:opacity-40 ${toneClass[tone()]} ${props.grow ? "flex-1" : ""} ${props.size === "lg" ? "min-h-12 py-3" : "py-2.5"}`}
    >
      <If when={props.icon}>
        {(name) => <Icon name={name()} size={18} color={tone() === "primary" ? "primary-foreground" : tone() === "danger" ? "on-danger" : "foreground"} />}
      </If>
      <View class="shrink items-center">
        <Text maxFontSizeMultiplier={1.3} class={`text-center text-base font-semibold ${toneText[tone()]}`}>{props.label}</Text>
        <If when={props.hint}>
          <Text maxFontSizeMultiplier={1.3} class={`text-center text-xs leading-4 ${tone() === "primary" ? "text-primary-foreground opacity-70" : "text-muted-foreground"}`}>{props.hint}</Text>
        </If>
      </View>
    </Button>
  );
}

const statusColor: Record<Status, string> = { waiting: "bg-danger", working: "bg-ai", idle: "bg-muted-foreground/40" };
// 用 getter:`statusLabel[s]` 每次读当前语言(放在 JSX 里跟着切换)
export const statusLabel: Record<Status, string> = {
  get waiting() {
    return t().home.statusWaiting;
  },
  get working() {
    return t().home.statusWorking;
  },
  get idle() {
    return t().home.statusIdle;
  },
};

export function StatusDot(props: { status: Status; size?: "sm" | "md" }) {
  return <View class={`${props.size === "md" ? "size-2.5" : "size-2"} rounded-full ${statusColor[props.status]}`} />;
}

/** 页头:返回、标题、副标题、右侧按钮;顶上让出安全区。 */
export function PageHeader(props: { title: string; subtitle?: string; back?: boolean; right?: JSX.Element; large?: boolean }) {
  return (
    <View class="border-b border-border bg-background pt-[env(safe-area-inset-top)] pl-[env(safe-area-inset-left)] pr-[env(safe-area-inset-right)]">
      <View class={`flex-row items-center gap-1 px-2 ${props.large ? "min-h-14" : "min-h-12"}`}>
        <If when={props.back}>
          <Button onPress={() => nav.pop()} class="size-11 items-center justify-center rounded-full active:bg-muted" testID="back">
            <Icon name="chevron-left" size={24} />
          </Button>
        </If>
        <View class={`flex-1 ${props.back ? "" : "px-3"}`}>
          {/* 大字号时标题最多两行、放大有上限,别被右边的按钮挤成「…」 */}
          <Text
            maxFontSizeMultiplier={1.6}
            class={`${fontScale() > 1.3 ? "line-clamp-2" : "truncate"} ${props.large ? "text-2xl font-bold" : "text-base font-semibold"} text-foreground`}
          >
            {props.title}
          </Text>
          <If when={props.subtitle}>
            <Text maxFontSizeMultiplier={1.4} class="truncate text-xs text-muted-foreground">
              {props.subtitle}
            </Text>
          </If>
        </View>
        {props.right}
      </View>
    </View>
  );
}

export function IconBtn(props: { icon: IconName; onPress: () => void; label: string; color?: TokenName; testID?: string }) {
  return (
    <Button
      onPress={props.onPress}
      accessibilityLabel={props.label}
      testID={props.testID}
      class="size-11 items-center justify-center rounded-full active:bg-muted"
    >
      <Icon name={props.icon} size={22} color={props.color} />
    </Button>
  );
}

export function SectionLabel(props: { children: string; right?: JSX.Element }) {
  return (
    <View class="flex-row items-center justify-between px-5 pb-2 pt-5">
      {/* 不转大写:分组名常是项目名(shop-web),转成 SHOP-WEB 就不是它了 */}
      <Text class="truncate flex-1 text-xs font-semibold text-muted-foreground">{props.children}</Text>
      {props.right}
    </View>
  );
}

/** +12 −3:新增用 git 的绿,删除用灰(红留给「需要你」)。 */
export function LineCounts(props: { added: number; removed: number }) {
  return (
    <View class="flex-row gap-1.5">
      <Text class="font-mono text-xs text-ok">+{props.added}</Text>
      <Text class="font-mono text-xs text-muted-foreground">−{props.removed}</Text>
    </View>
  );
}

/** 路径:文件名在前加粗,目录灰色在后。 */
export function PathText(props: { path: string; class?: string }) {
  const name = () => props.path.split("/").pop() ?? props.path;
  const dir = () => props.path.split("/").slice(0, -1).join("/");
  return (
    <Text class={`truncate text-sm text-foreground ${props.class ?? ""}`}>
      <Text class="font-semibold">{name()}</Text>
      <Text class="text-muted-foreground">{dir() ? `  ${dir()}` : ""}</Text>
    </Text>
  );
}
