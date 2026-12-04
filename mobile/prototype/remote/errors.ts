// 请求失败的类型和地址小工具(client / e2e 共用,放单独一个文件免得互相引用)。
/** 请求失败:status 0 = 够不到电脑(断网 / 超时),401 = 连接码不对,409 = 这个终端不在 gtree 里。 */
export class RemoteError extends Error {
  constructor(
    public status: number,
    message?: string,
    /** 电脑给的 error 码(device_pending / device_denied …)和它自报的电脑名(有的话)。 */
    public code?: string,
    public computer?: string,
    /** device_pending 时电脑给的配对校验码(4 位数,电脑上的提示里显示同一个)。 */
    public check?: string,
  ) {
    super(message ?? `HTTP ${status}`);
  }
}

export const wsBase = (base: string) => base.replace(/^http/, "ws");
