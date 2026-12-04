// 几处页面都用的短词。各区域自己的文字放各自的文件,这里只放真正共用的。
export interface Text {
  cancel: string;
  done: string;
  close: string;
  retry: string;
  copy: string;
  justNow: string;
  /** 电脑没报名字时的称呼 */
  computer: string;
  /** 「N 分钟前」 */
  minutesAgo: (n: number) => string;
  /** 「N 小时前」 */
  hoursAgo: (n: number) => string;
  /** 列表分隔(「、」/ ", ") */
  listSep: string;
  /** 「标题:详情」之间的冒号(英文带空格) */
  colon: string;
}

export const en: Text = {
  cancel: "Cancel",
  done: "Done",
  close: "Close",
  retry: "Retry",
  copy: "Copy",
  justNow: "now",
  computer: "Computer",
  minutesAgo: (n) => `${n} min ago`,
  hoursAgo: (n) => `${n} h ago`,
  listSep: ", ",
  colon: ": ",
};

export const ja: Text = {
  cancel: "キャンセル",
  done: "完了",
  close: "閉じる",
  retry: "再試行",
  copy: "コピー",
  justNow: "たった今",
  computer: "パソコン",
  minutesAgo: (n) => `${n} 分前`,
  hoursAgo: (n) => `${n} 時間前`,
  listSep: "、",
  colon: ":",
};

export const zh: Text = {
  cancel: "取消",
  done: "完成",
  close: "关闭",
  retry: "重试",
  copy: "复制",
  justNow: "刚刚",
  computer: "电脑",
  minutesAgo: (n) => `${n} 分钟前`,
  hoursAgo: (n) => `${n} 小时前`,
  listSep: "、",
  colon: ":",
};
