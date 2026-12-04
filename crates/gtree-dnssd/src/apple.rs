//! dns_sd 的 FFI(`/usr/include/dns_sd.h`,macOS / iOS 的 libSystem 里都有)。
//! 浏览在调用方的线程上同步跑(poll 各个连接的 socket,到点就停),调用方自己放到后台线程。

use super::{name_matches, parse_txt, Found};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::ptr;
use std::time::{Duration, Instant};

#[repr(C)]
struct OpaqueRef {
    _p: [u8; 0],
}
type DnsRef = *mut OpaqueRef;
type Flags = u32;
type Err = i32;

const FLAGS_ADD: Flags = 0x2;
const PROTOCOL_IPV4: u32 = 0x01;
const PROTOCOL_IPV6: u32 = 0x02;
/// `kDNSServiceErr_PolicyDenied`:iOS 上没给本地网络权限,或 Info.plist 的 NSBonjourServices 里没写这个类型
const ERR_POLICY_DENIED: Err = -65570;

type RegisterReply = Option<unsafe extern "C" fn(DnsRef, Flags, Err, *const c_char, *const c_char, *const c_char, *mut c_void)>;
type BrowseReply = unsafe extern "C" fn(DnsRef, Flags, u32, Err, *const c_char, *const c_char, *const c_char, *mut c_void);
type ResolveReply = unsafe extern "C" fn(DnsRef, Flags, u32, Err, *const c_char, *const c_char, u16, u16, *const u8, *mut c_void);
type AddrReply = unsafe extern "C" fn(DnsRef, Flags, u32, Err, *const c_char, *const libc::sockaddr, u32, *mut c_void);

extern "C" {
    fn DNSServiceRegister(
        sd: *mut DnsRef,
        flags: Flags,
        iface: u32,
        name: *const c_char,
        regtype: *const c_char,
        domain: *const c_char,
        host: *const c_char,
        port_be: u16,
        txt_len: u16,
        txt: *const c_void,
        cb: RegisterReply,
        ctx: *mut c_void,
    ) -> Err;
    fn DNSServiceBrowse(sd: *mut DnsRef, flags: Flags, iface: u32, regtype: *const c_char, domain: *const c_char, cb: BrowseReply, ctx: *mut c_void) -> Err;
    fn DNSServiceResolve(
        sd: *mut DnsRef,
        flags: Flags,
        iface: u32,
        name: *const c_char,
        regtype: *const c_char,
        domain: *const c_char,
        cb: ResolveReply,
        ctx: *mut c_void,
    ) -> Err;
    fn DNSServiceGetAddrInfo(sd: *mut DnsRef, flags: Flags, iface: u32, protocol: u32, host: *const c_char, cb: AddrReply, ctx: *mut c_void) -> Err;
    fn DNSServiceRefSockFD(sd: DnsRef) -> c_int;
    fn DNSServiceProcessResult(sd: DnsRef) -> Err;
    fn DNSServiceRefDeallocate(sd: DnsRef);
}

fn dns_err(what: &str, code: Err) -> io::Error {
    if code == ERR_POLICY_DENIED {
        return io::Error::new(io::ErrorKind::PermissionDenied, "policy_denied");
    }
    io::Error::other(format!("{what}: dns_sd error {code}"))
}

fn cstr(s: &str) -> io::Result<CString> {
    CString::new(s).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in name"))
}

/// 注册着的服务:活着就一直在广播,丢掉(Drop)即注销。
pub struct Registration {
    sd: DnsRef,
}

// 只是一条到 mDNSResponder 的 socket 连接,在哪个线程释放都行
unsafe impl Send for Registration {}
unsafe impl Sync for Registration {}

impl Registration {
    /// 注册 `name.regtype.local.`,端口 `port`,只在网卡 `iface` 上(`ANY` = 所有,`LOCAL_ONLY` = 只在本机)。
    /// 主机名用这台机器默认的(SRV 指向 `<主机名>.local.`,mDNSResponder 本来就在应答它)。
    /// 不给回调:注册结果、重名自动改名都不用知道(重名时实例名变成「name (2)」,浏览方按 `name_matches` 认)。
    pub fn register(name: &str, regtype: &str, port: u16, txt: &[(&str, &str)], iface: u32) -> io::Result<Registration> {
        let name = cstr(name)?;
        let regtype = cstr(regtype)?;
        let txt = super::txt_record(txt);
        let mut sd: DnsRef = ptr::null_mut();
        // SAFETY: 参数都是有效的 C 字符串 / 缓冲区,只在调用期间读;回调为空(文档允许)
        let e = unsafe {
            DNSServiceRegister(
                &mut sd,
                0,
                iface,
                name.as_ptr(),
                regtype.as_ptr(),
                ptr::null(),
                ptr::null(),
                port.to_be(),
                txt.len() as u16,
                txt.as_ptr() as *const c_void,
                None,
                ptr::null_mut(),
            )
        };
        if e != 0 || sd.is_null() {
            return Err(dns_err("register", e));
        }
        Ok(Registration { sd })
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        // SAFETY: sd 是 DNSServiceRegister 给的、只释放这一次
        unsafe { DNSServiceRefDeallocate(self.sd) };
    }
}

/// 本机哪块网卡上有这个 IPv4 地址(注册只在那块网卡上广播:服务只听那个地址,别的网卡上的人解析到别的地址也连不上)。
pub fn interface_of(ip: Ipv4Addr) -> Option<u32> {
    let mut list: *mut libc::ifaddrs = ptr::null_mut();
    // SAFETY: getifaddrs 填链表,用完 freeifaddrs;每个节点的指针在链表释放前有效
    unsafe {
        if libc::getifaddrs(&mut list) != 0 {
            return None;
        }
        let mut out = None;
        let mut p = list;
        while !p.is_null() {
            let a = (*p).ifa_addr;
            if !a.is_null() && (*a).sa_family as c_int == libc::AF_INET {
                let sin = &*(a as *const libc::sockaddr_in);
                if Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)) == ip {
                    let idx = libc::if_nametoindex((*p).ifa_name);
                    if idx != 0 {
                        out = Some(idx);
                        break;
                    }
                }
            }
            p = (*p).ifa_next;
        }
        libc::freeifaddrs(list);
        out
    }
}

enum Kind {
    Browse,
    Resolve,
    Addr,
}

struct Op {
    sd: DnsRef,
    kind: Kind,
    /// 回调的上下文(Resolve / Addr 用;Browse 的上下文是 State 本身)
    _ctx: Option<Box<Ctx>>,
    done: bool,
}

struct Ctx {
    state: *mut State,
    idx: usize,
}

struct State {
    regtype: CString,
    wanted: Vec<String>,
    found: Vec<Found>,
    /// 回调里新开的连接,主循环接过去 poll
    new_ops: Vec<Op>,
    /// 哪些连接该停了(回调里不能释放自己,主循环释放)
    finish: Vec<DnsRef>,
    error: Option<Err>,
    iface_filter: u32,
}

unsafe extern "C" fn on_browse(
    _sd: DnsRef,
    flags: Flags,
    iface: u32,
    err: Err,
    name: *const c_char,
    _regtype: *const c_char,
    domain: *const c_char,
    ctx: *mut c_void,
) {
    let st = &mut *(ctx as *mut State);
    if err != 0 {
        st.error = Some(err);
        return;
    }
    if flags & FLAGS_ADD == 0 || name.is_null() {
        return;
    }
    let n = CStr::from_ptr(name).to_string_lossy().into_owned();
    if !st.wanted.iter().any(|w| name_matches(&n, w)) || st.found.iter().any(|f| f.name == n) {
        return;
    }
    let idx = st.found.len();
    st.found.push(Found { name: n, host: String::new(), port: 0, addrs: Vec::new(), txt: Vec::new() });
    let mut c = Box::new(Ctx { state: st as *mut State, idx });
    let mut sd: DnsRef = ptr::null_mut();
    let iface = if st.iface_filter == super::LOCAL_ONLY { super::LOCAL_ONLY } else { iface };
    let e = DNSServiceResolve(&mut sd, 0, iface, name, st.regtype.as_ptr(), domain, on_resolve, &mut *c as *mut Ctx as *mut c_void);
    if e == 0 && !sd.is_null() {
        st.new_ops.push(Op { sd, kind: Kind::Resolve, _ctx: Some(c), done: false });
    }
}

unsafe extern "C" fn on_resolve(
    sd: DnsRef,
    _flags: Flags,
    iface: u32,
    err: Err,
    _fullname: *const c_char,
    host: *const c_char,
    port_be: u16,
    txt_len: u16,
    txt: *const u8,
    ctx: *mut c_void,
) {
    let c = &*(ctx as *const Ctx);
    let st = &mut *c.state;
    st.finish.push(sd);
    if err != 0 || host.is_null() {
        return;
    }
    let f = &mut st.found[c.idx];
    if !f.host.is_empty() {
        return;
    }
    f.host = CStr::from_ptr(host).to_string_lossy().into_owned();
    f.port = u16::from_be(port_be);
    if !txt.is_null() && txt_len > 0 {
        f.txt = parse_txt(std::slice::from_raw_parts(txt, txt_len as usize));
    }
    let mut c2 = Box::new(Ctx { state: c.state, idx: c.idx });
    let mut asd: DnsRef = ptr::null_mut();
    let iface = if iface == super::LOCAL_ONLY || st.iface_filter == super::LOCAL_ONLY { 0 } else { iface };
    let e = DNSServiceGetAddrInfo(&mut asd, 0, iface, PROTOCOL_IPV4 | PROTOCOL_IPV6, host, on_addr, &mut *c2 as *mut Ctx as *mut c_void);
    if e == 0 && !asd.is_null() {
        st.new_ops.push(Op { sd: asd, kind: Kind::Addr, _ctx: Some(c2), done: false });
    }
}

unsafe extern "C" fn on_addr(_sd: DnsRef, flags: Flags, _iface: u32, err: Err, _host: *const c_char, addr: *const libc::sockaddr, _ttl: u32, ctx: *mut c_void) {
    let c = &*(ctx as *const Ctx);
    let st = &mut *c.state;
    if err != 0 || addr.is_null() || flags & FLAGS_ADD == 0 {
        return;
    }
    let ip = match (*addr).sa_family as c_int {
        libc::AF_INET => {
            let sin = &*(addr as *const libc::sockaddr_in);
            IpAddr::V4(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)))
        }
        libc::AF_INET6 => {
            let sin6 = &*(addr as *const libc::sockaddr_in6);
            IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.s6_addr))
        }
        _ => return,
    };
    let f = &mut st.found[c.idx];
    if !f.addrs.contains(&ip) {
        f.addrs.push(ip);
        // IPv4 在前(手机只用私有 IPv4)
        f.addrs.sort_by_key(|a| a.is_ipv6());
    }
}

/// 浏览 `regtype`(如 `_gtree._tcp`),只解析实例名在 `wanted` 里的(按 `name_matches`),最多等 `timeout`。
/// 想要的都找到了、各有地址就提前返回。iOS 上没给本地网络权限时返回 `PermissionDenied("policy_denied")`。
pub fn browse(regtype: &str, wanted: &[String], timeout: Duration, iface: u32) -> io::Result<Vec<Found>> {
    let deadline = Instant::now() + timeout;
    let mut st = Box::new(State {
        regtype: cstr(regtype)?,
        wanted: wanted.to_vec(),
        found: Vec::new(),
        new_ops: Vec::new(),
        finish: Vec::new(),
        error: None,
        iface_filter: iface,
    });
    let stp: *mut State = &mut *st;
    let mut sd: DnsRef = ptr::null_mut();
    // SAFETY: regtype 活到函数结束(在 st 里);上下文 stp 在所有连接释放之前一直有效
    let e = unsafe { DNSServiceBrowse(&mut sd, 0, iface, st.regtype.as_ptr(), ptr::null(), on_browse, stp as *mut c_void) };
    if e != 0 || sd.is_null() {
        return Err(dns_err("browse", e));
    }
    let mut ops = vec![Op { sd, kind: Kind::Browse, _ctx: None, done: false }];
    let result = (|| -> io::Result<()> {
        loop {
            // SAFETY: 只在这个线程里改 st(回调也在这个线程里、ProcessResult 期间同步调)
            let s = unsafe { &mut *stp };
            ops.append(&mut s.new_ops);
            for sd in s.finish.drain(..) {
                if let Some(op) = ops.iter_mut().find(|o| o.sd == sd) {
                    op.done = true;
                }
            }
            if let Some(code) = s.error {
                return Err(dns_err("browse", code));
            }
            for op in ops.iter_mut().filter(|o| o.done && !o.sd.is_null()) {
                // SAFETY: 每个连接只释放一次(释放后置空)
                unsafe { DNSServiceRefDeallocate(op.sd) };
                op.sd = ptr::null_mut();
            }
            ops.retain(|o| !o.sd.is_null());
            let complete = !s.wanted.is_empty()
                && s.wanted.iter().all(|w| s.found.iter().any(|f| name_matches(&f.name, w) && !f.addrs.is_empty()))
                && !ops.iter().any(|o| matches!(o.kind, Kind::Resolve));
            let now = Instant::now();
            if complete || now >= deadline {
                return Ok(());
            }
            let wait = (deadline - now).min(Duration::from_millis(100));
            let mut fds: Vec<libc::pollfd> = ops
                .iter()
                // SAFETY: sd 有效
                .map(|o| libc::pollfd { fd: unsafe { DNSServiceRefSockFD(o.sd) }, events: libc::POLLIN, revents: 0 })
                .collect();
            // SAFETY: fds 是有效的 pollfd 数组
            let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, wait.as_millis() as c_int) };
            if n < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e);
            }
            for (i, p) in fds.iter().enumerate() {
                if p.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) == 0 {
                    continue;
                }
                // ProcessResult 每次处理一条;还有的话下一轮 poll 照样可读
                // SAFETY: sd 有效;回调在这里同步跑
                let e = unsafe { DNSServiceProcessResult(ops[i].sd) };
                if e != 0 {
                    if matches!(ops[i].kind, Kind::Browse) {
                        return Err(dns_err("browse", e));
                    }
                    ops[i].done = true;
                }
            }
        }
    })();
    for op in &ops {
        if !op.sd.is_null() {
            // SAFETY: 还没释放过的连接
            unsafe { DNSServiceRefDeallocate(op.sd) };
        }
    }
    // 回调里新开、还没交给主循环的
    // SAFETY: 同上
    for op in unsafe { &mut *stp }.new_ops.drain(..) {
        unsafe { DNSServiceRefDeallocate(op.sd) };
    }
    result?;
    let found = std::mem::take(&mut st.found);
    Ok(found.into_iter().filter(|f| f.port != 0).collect())
}
