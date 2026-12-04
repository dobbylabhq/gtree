//! gtree 手机 App 自带的原生模块(`nsh.json` `"rust": "native"`,TSX 里 `import { Keychain, Bonjour } from "gtree/native"`)。
//! iOS App 阶段 2(docs/mobile.md 第〇节):
//! - [`Keychain`]:配对用的东西(连接码、路线、电脑指纹、设备身份)存钥匙串,`AfterFirstUnlockThisDeviceOnly`、不进 iCloud;
//! - [`Bonjour`]:局域网里找自己那台电脑(电脑换了 IP 时),浏览几秒就停。
//!
//! 网页版(wasm)和别的平台上 `available()` 是 false、调用报错,TS 那边自动退回原来的做法(`remote/secure.ts`、`remote/mdns.ts`)。

use nsh_core::prelude::*;

#[cfg(target_os = "ios")]
mod keychain_ios;

/// 钥匙串里放配对用的小块文本(按 key 存,一条一个钥匙串条目)。
#[module]
pub struct Keychain;

#[module]
impl Keychain {
    /// 这台设备能不能用(只有 iOS App 里是 true)。
    pub fn available() -> bool {
        cfg!(target_os = "ios")
    }

    /// 读一条;没有时是 null。读不了(钥匙串出错)时抛错 —— 调用方据此知道「不是没有,是读不到」,不能当成没有去覆盖。
    pub fn get(key: String) -> Result<Option<String>, String> {
        #[cfg(target_os = "ios")]
        return keychain_ios::get(&key);
        #[cfg(not(target_os = "ios"))]
        {
            let _ = key;
            Err("unsupported".into())
        }
    }

    /// 写一条(有就覆盖)。只在这台设备上、开机解锁过一次之后能读;不进 iCloud 钥匙串。
    pub fn set(key: String, value: String) -> Result<(), String> {
        #[cfg(target_os = "ios")]
        return keychain_ios::set(&key, &value);
        #[cfg(not(target_os = "ios"))]
        {
            let _ = (key, value);
            Err("unsupported".into())
        }
    }

    /// 删一条(没有也算成功)。
    pub fn remove(key: String) -> Result<(), String> {
        #[cfg(target_os = "ios")]
        return keychain_ios::remove(&key);
        #[cfg(not(target_os = "ios"))]
        {
            let _ = key;
            Err("unsupported".into())
        }
    }
}

/// 浏览找到的一台电脑。
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct BonjourService {
    /// 实例名(电脑广播的短标记)
    pub name: String,
    pub port: u32,
    /// 解析出的地址(IPv4 在前)
    pub addrs: Vec<String>,
}

/// 局域网服务发现(Bonjour)。
#[module]
pub struct Bonjour;

#[module]
impl Bonjour {
    /// 这台设备能不能浏览(iOS App 里是 true;网页版没有)。
    pub fn available() -> bool {
        cfg!(any(target_os = "ios", target_os = "macos"))
    }

    /// 浏览 `service`(如 `_gtree._tcp`)最多 `ms` 毫秒,只解析实例名在 `names` 里的;想要的都找到了就提前回来。
    /// 没给本地网络权限时报 `policy_denied`。
    pub async fn browse(service: String, names: Vec<String>, ms: u32) -> Result<Vec<BonjourService>, String> {
        #[cfg(any(target_os = "ios", target_os = "macos"))]
        {
            let ms = ms.clamp(200, 10_000);
            let r = blocking(move || gtree_dnssd::browse(&service, &names, std::time::Duration::from_millis(ms as u64), gtree_dnssd::ANY))
                .await
                .map_err(|e| e.to_string())?;
            let found = r.map_err(|e| if e.kind() == std::io::ErrorKind::PermissionDenied { "policy_denied".to_string() } else { e.to_string() })?;
            Ok(found
                .into_iter()
                .map(|f| BonjourService { name: f.name, port: f.port as u32, addrs: f.addrs.iter().map(|a| a.to_string()).collect() })
                .collect())
        }
        #[cfg(not(any(target_os = "ios", target_os = "macos")))]
        {
            let _ = (service, names, ms);
            Err("unsupported".into())
        }
    }
}

/// 这个 crate 的 UI 集合:TSX 从 `gtree/native` 导入。
#[native_module("gtree/native")]
fn native(registry: &mut Registry) {
    registry.module::<Keychain>().module::<Bonjour>();
}
