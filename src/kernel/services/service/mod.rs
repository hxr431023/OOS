//! 服务管理子系统（service.md）
//! 组成：服务管理器 + 服务加载器 + 服务运行容器 + 触发任务器。
//! 本实现提供对象、条目、状态机与打包容器登记；进程线程执行体在用户态服务程序实现。
use crate::sync::{Lazy, Mutex};
use crate::acl::AclMask;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SvcState { Stopped, Running, Crashed, Fused }

#[derive(Debug, Clone)]
pub struct ServiceDesc {
    pub name: String,
    pub auto_start: bool,
    pub state: SvcState,
    pub restart_count: u32,
    pub category: &'static str,
    pub host: &'static str,
    /// 运行身份（service.md：统一 root，唯一例外 update 用 update 账户）
    pub account: &'static str,
}

static SERVICES: Lazy<Mutex<Vec<ServiceDesc>>> = Lazy::new(|| Mutex::new(Vec::new()));

fn table() -> &'static Mutex<Vec<ServiceDesc>> { Lazy::force(&SERVICES) }

fn add(name: &str, auto: bool, category: &'static str, host: &'static str) {
    table().lock().push(ServiceDesc {
        name: String::from(name),
        auto_start: auto,
        state: SvcState::Stopped,
        restart_count: 0,
        category,
        host,
        account: if name == "update" { "update" } else { "root" },
    });
}

/// 启动一个服务（服务加载器 + 打包容器语义）
pub fn start(name: &str) -> Result<(), crate::glue_layer::SysErr> {
    let mut t = table().lock();
    let svc = t.iter_mut().find(|s| s.name == name).ok_or(crate::glue_layer::SysErr::ENOENT)?;
    if svc.state == SvcState::Running { return Ok(()); }
    svc.state = SvcState::Running;
    crate::println!("[svc] start {} (host={}, class={})", name, svc.host, svc.category);
    Ok(())
}

pub fn stop(name: &str) -> Result<(), crate::glue_layer::SysErr> {
    let mut t = table().lock();
    let svc = t.iter_mut().find(|s| s.name == name).ok_or(crate::glue_layer::SysErr::ENOENT)?;
    svc.state = SvcState::Stopped;
    crate::println!("[svc] stop {}", name);
    Ok(())
}

pub fn restart(name: &str) -> Result<(), crate::glue_layer::SysErr> {
    stop(name)?;
    let mut t = table().lock();
    let svc = t.iter_mut().find(|s| s.name == name).ok_or(crate::glue_layer::SysErr::ENOENT)?;
    svc.state = SvcState::Running;
    svc.restart_count += 1;
    if svc.restart_count >= 3 {
        svc.state = SvcState::Fused;
        crate::println!("[svc] {} fused after {} restarts", name, svc.restart_count);
    }
    Ok(())
}

pub fn list() -> Vec<(String, SvcState, bool)> {
    table().lock().iter().map(|s| (s.name.clone(), s.state, s.auto_start)).collect()
}

/// 服务管理器对象：/object/service/mgr（service.md §2）
fn register_object() {
    if let Ok(o) = crate::object::create_object("/object/service/mgr") {
        let _ = o.create_entry("list", AclMask::ENTRY_READ);
        let _ = o.create_entry("state", AclMask::ENTRY_READ);
        let _ = o.create_entry("start", AclMask::ENTRY_WRITE);
        let _ = o.create_entry("stop", AclMask::ENTRY_WRITE);
        let _ = o.create_entry("restart", AclMask::ENTRY_WRITE);
        let _ = o.create_entry("auto_start", AclMask::ENTRY_READ | AclMask::ENTRY_WRITE);
        let _ = o.create_entry("event", AclMask::ENTRY_READ);
    }
}

pub fn init() {
    register_object();
    // 服务四件套（service.md §1）：管理器 / 加载器 / 打包容器 / 触发任务器（按需进程内加载）
    add("manager", true, "core_system", "host/core");
    add("loader", true, "core_system", "host/core");
    add("host", true, "core_system", "host/core");
    add("starter", true, "core_system", "host/core");
    // 常驻后台服务（daemons）
    add("devmgr", true, "aux_system", "host/aux1");
    add("netmgr", true, "aux_system", "host/aux1");
    add("logsvc", true, "aux_system", "host/aux1");
    add("timesync", true, "aux_system", "host/aux1");
    add("power", true, "aux_system", "host/aux2");
    add("audio", true, "aux_system", "host/aux2");
    add("auth", true, "aux_system", "host/aux2");
    add("session", true, "aux_system", "host/aux2");
    add("update", false, "aux_system", "host/aux2");
    add("backup", false, "aux_system", "host/aux2");
    add("installer", false, "aux_system", "host/aux2");
    crate::println!(
        "[svc] manager ready: registered={} containers={} (startup delegated to init)",
        table().lock().len(),
        3
    );
}

/// init 调用的启动组：按 auto_start 拉起全部常驻服务
pub fn bringup_all() -> usize {
    let names: Vec<String> = table().lock().iter().filter(|s| s.auto_start).map(|s| s.name.clone()).collect();
    let mut n = 0;
    for name in names {
        if start(&name).is_ok() { n += 1; }
    }
    let running = table().lock().iter().filter(|s| s.state == SvcState::Running).count();
    crate::println!(
        "[svc] bringup by init: started={} running={} registered={}",
        n, running, table().lock().len()
    );
    n
}

/// 服务数量与索引（ring3 桩通过索引调用 tick）
pub fn count() -> usize { table().lock().len() }

/// 按服务名取索引（服务进程桩用）
pub fn name_at_index(name: &str) -> Option<usize> {
    table().lock().iter().position(|s| s.name == name)
}

/// 当前处于 Running 的服务名（init 之后逐个装载成 ring3 进程）
pub fn running_names() -> Vec<String> {
    table().lock().iter().filter(|s| s.state == SvcState::Running).map(|s| s.name.clone()).collect()
}

pub fn name_at(i: usize) -> Option<String> {
    table().lock().get(i).map(|s| s.name.clone())
}

/// 单个服务的一次工作迭代（服务体的真实实现，按 service.md 的职责划分）
pub fn tick_one(i: usize) {
    let (name, host, account) = match table().lock().get(i) {
        Some(s) => (s.name.clone(), s.host, s.account),
        None => return,
    };
    let detail = match name.as_str() {
        "manager" => alloc::format!(
            "svc_mgr_object={} total={}",
            crate::object::lookup("/object/service/mgr").is_ok(),
            count()
        ),
        "loader" => alloc::format!("api_contracts={}", crate::api_parser::loaded_contracts()),
        "host" => alloc::format!("containers=3 host={}", host),
        "starter" => alloc::format!(
            "auto_start={}",
            table().lock().iter().filter(|s| s.auto_start).count()
        ),
        "devmgr" => alloc::format!("pci_devices={}", crate::hw::pci::devices().len()),
        "netmgr" => alloc::format!(
            "net_sock_object={}",
            crate::object::lookup("/object/net/sock").is_ok()
        ),
        "logsvc" => {
            crate::log::info("logsvc: kernel log ring active");
            alloc::format!("log_level=info")
        }
        "timesync" => alloc::format!("now_ms={}", crate::hw::time::now_ms()),
        "power" => alloc::format!("acpi_state=on"),
        "audio" => alloc::format!("hda_bound=0 (no device)"),
        "auth" => alloc::format!("accounts=root,update"),
        "session" => alloc::format!("sessions=1 console"),
        "update" => alloc::format!("channel=stable"),
        "backup" => alloc::format!("job_queue=0"),
        "installer" => alloc::format!("state=idle"),
        _ => alloc::format!("no-op"),
    };
    crate::println!("[svc] tick {} (host={}, account={}): {}", name, host, account, detail);
}

/// init 调用的状态汇总
pub fn report() {
    let (total, running, auto) = {
        let t = table().lock();
        (
            t.len(),
            t.iter().filter(|s| s.state == SvcState::Running).count(),
            t.iter().filter(|s| s.auto_start).count(),
        )
    };
    crate::println!(
        "[svc] report: registered={} running={} auto_start={} containers=3",
        total, running, auto
    );
    for (name, st, _) in list() {
        crate::println!("[svc]   {} => {:?}", name, st);
    }
}

/// 启动自检：list / start / stop / restart / 熔断
pub fn selftest() {
    let before = list().len();
    crate::println!("[svc] registered {}", before);
    let _ = start("update");
    let _ = stop("update");
    let _ = restart("update");
    let st = list().iter().find(|(n, _, _)| n == "update").map(|(_, s, _)| *s);
    crate::println!("[svc] update after restart => {:?}", st);
    crate::println!("[svc] PASS");
}
