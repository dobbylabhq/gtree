//! iOS 钥匙串(Security.framework 的 SecItem*):每个 key 一个「通用密码」条目,
//! service = `com.dobbylab.gtree.pairing`,account = key。
//! - `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`:开机解锁过一次之后后台也能读(回到前台重连、以后推送唤醒都要);
//!   只属于这台设备,换手机 / 从备份恢复到别的手机都不跟过去;
//! - `kSecAttrSynchronizable = false`:不进 iCloud 钥匙串;
//! - App 删了重装还在(iOS 不随 App 删除钥匙串条目),配对不丢。

use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::data::CFData;
use core_foundation::dictionary::CFDictionary;
use core_foundation::string::CFString;
use core_foundation_sys::base::{CFGetTypeID, CFRelease, CFTypeRef, OSStatus};
use core_foundation_sys::data::CFDataRef;
use core_foundation_sys::dictionary::CFDictionaryRef;
use core_foundation_sys::string::CFStringRef;

const SERVICE: &str = "com.dobbylab.gtree.pairing";
const ERR_ITEM_NOT_FOUND: OSStatus = -25300;
const ERR_DUPLICATE_ITEM: OSStatus = -25299;

#[link(name = "Security", kind = "framework")]
extern "C" {
    static kSecClass: CFStringRef;
    static kSecClassGenericPassword: CFStringRef;
    static kSecAttrService: CFStringRef;
    static kSecAttrAccount: CFStringRef;
    static kSecAttrSynchronizable: CFStringRef;
    static kSecAttrAccessible: CFStringRef;
    static kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly: CFStringRef;
    static kSecReturnData: CFStringRef;
    static kSecMatchLimit: CFStringRef;
    static kSecMatchLimitOne: CFStringRef;
    static kSecValueData: CFStringRef;
    fn SecItemAdd(attributes: CFDictionaryRef, result: *mut CFTypeRef) -> OSStatus;
    fn SecItemCopyMatching(query: CFDictionaryRef, result: *mut CFTypeRef) -> OSStatus;
    fn SecItemUpdate(query: CFDictionaryRef, attributes: CFDictionaryRef) -> OSStatus;
    fn SecItemDelete(query: CFDictionaryRef) -> OSStatus;
}

fn k(s: CFStringRef) -> CFString {
    // SAFETY: Security.framework 的常量,进程内一直有效
    unsafe { CFString::wrap_under_get_rule(s) }
}

/// 找这一条的查询(类、service、account、只在不同步的那一份里找)。
fn query(key: &str) -> Vec<(CFString, CFType)> {
    // SAFETY: 读常量
    unsafe {
        vec![
            (k(kSecClass), k(kSecClassGenericPassword).as_CFType()),
            (k(kSecAttrService), CFString::new(SERVICE).as_CFType()),
            (k(kSecAttrAccount), CFString::new(key).as_CFType()),
            (k(kSecAttrSynchronizable), CFBoolean::false_value().as_CFType()),
        ]
    }
}

fn err(what: &str, s: OSStatus) -> String {
    format!("keychain {what}: OSStatus {s}")
}

pub fn get(key: &str) -> Result<Option<String>, String> {
    let mut q = query(key);
    // SAFETY: 读常量
    unsafe {
        q.push((k(kSecReturnData), CFBoolean::true_value().as_CFType()));
        q.push((k(kSecMatchLimit), k(kSecMatchLimitOne).as_CFType()));
    }
    let dict = CFDictionary::from_CFType_pairs(&q);
    let mut out: CFTypeRef = std::ptr::null();
    // SAFETY: dict 有效;out 由 Copy 规则交给我们,下面释放
    let s = unsafe { SecItemCopyMatching(dict.as_concrete_TypeRef(), &mut out) };
    if s == ERR_ITEM_NOT_FOUND {
        return Ok(None);
    }
    if s != 0 {
        return Err(err("get", s));
    }
    if out.is_null() {
        return Err(err("get", -1));
    }
    // SAFETY: out 非空、是 Copy 规则拿到的
    unsafe {
        if CFGetTypeID(out) != CFData::type_id() {
            CFRelease(out);
            return Err(err("get", -2));
        }
        let data = CFData::wrap_under_create_rule(out as CFDataRef);
        String::from_utf8(data.bytes().to_vec()).map(Some).map_err(|_| err("get", -3))
    }
}

pub fn set(key: &str, value: &str) -> Result<(), String> {
    let data = CFData::from_buffer(value.as_bytes());
    // SAFETY: 读常量
    let (accessible_k, accessible_v, value_k) = unsafe { (k(kSecAttrAccessible), k(kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly), k(kSecValueData)) };
    let mut add = query(key);
    add.push((accessible_k.clone(), accessible_v.as_CFType()));
    add.push((value_k.clone(), data.as_CFType()));
    let add = CFDictionary::from_CFType_pairs(&add);
    // SAFETY: 字典有效;不要返回值
    let s = unsafe { SecItemAdd(add.as_concrete_TypeRef(), std::ptr::null_mut()) };
    if s == 0 {
        return Ok(());
    }
    if s != ERR_DUPLICATE_ITEM {
        return Err(err("add", s));
    }
    let q = CFDictionary::from_CFType_pairs(&query(key));
    let upd = CFDictionary::from_CFType_pairs(&[(accessible_k, accessible_v.as_CFType()), (value_k, data.as_CFType())]);
    // SAFETY: 两个字典都有效
    let s = unsafe { SecItemUpdate(q.as_concrete_TypeRef(), upd.as_concrete_TypeRef()) };
    if s == 0 {
        Ok(())
    } else {
        Err(err("update", s))
    }
}

pub fn remove(key: &str) -> Result<(), String> {
    let q = CFDictionary::from_CFType_pairs(&query(key));
    // SAFETY: 字典有效
    let s = unsafe { SecItemDelete(q.as_concrete_TypeRef()) };
    if s == 0 || s == ERR_ITEM_NOT_FOUND {
        Ok(())
    } else {
        Err(err("delete", s))
    }
}
