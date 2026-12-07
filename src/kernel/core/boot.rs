//! 启动阶段机（boot.md）
//! 阶段编号严格按 boot.md：3 微内核 / 4 内核基座 / 5 内核扩展 / 6 用户态主程序。
//! 阶段 1-2 由固件与 bootloader 完成，内核不重复编号；图形环境与系统应用本轮不进入。
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use crate::acl::AclMask;
use alloc::format;

static PHASE: AtomicU8 = AtomicU8::new(0);
/// 对象管理器是否已就绪（阶段 3 的 phase 提示早于对象子系统，不能写条目）
static OBJ_READY: AtomicBool = AtomicBool::new(false);

pub const P_MICRO: u8 = 3;
pub const P_BASE: u8 = 4;
pub const P_MODULE: u8 = 5;
pub const P_USER: u8 = 6;

pub fn current() -> u8 { PHASE.load(Ordering::SeqCst) }

pub fn phase_name(p: u8) -> &'static str {
    match p {
        1 => "firmware",
        2 => "bootloader",
        3 => "microkernel",
        4 => "kernel-base",
        5 => "kernel-ext",
        6 => "user-init",
        _ => "unknown",
    }
}

/// 推进启动阶段：文字控制台 + 串口同步提示（boot.md「显卡文字模式」）
pub fn advance(p: u8) {
    PHASE.store(p, Ordering::SeqCst);
    crate::println!("[boot] phase {} {}", p, phase_name(p));
    write_phase(p);
}

/// 只把当前阶段写进对象条目，不重复打印（阶段提示只由 advance 打一次）
fn write_phase(p: u8) {
    if OBJ_READY.load(Ordering::SeqCst) {
        if let Ok(obj) = crate::object::lookup("/object/boot") {
            let _ = obj.write_entry("phase", &[p], AclMask::default_system());
        }
    }
}

/// 阶段 4：创建启动对象（/system/api/boot 契约的提供方）
pub fn init_object() {
    if let Ok(o) = crate::object::create_object("/object/boot") {
        let _ = o.create_entry("phase", AclMask::ENTRY_READ);
        let _ = o.create_entry("hw_enum", AclMask::ENTRY_READ);
        let _ = o.create_entry("state", AclMask::ENTRY_READ);
        let _ = o.create_entry("get_phase", AclMask::ENTRY_READ);
        let _ = o.write_entry("state", b"booting", AclMask::default_system());
    }
    // /system/api/boot 契约声明对象
    let _ = crate::object::create_object("/system/api/boot");
    OBJ_READY.store(true, Ordering::SeqCst);
    write_phase(current());
}

/// 阶段 4：按 PCI 枚举结果批量创建硬件对象（boot.md 阶段 4 第 4 条）
/// 状态标记为空闲，填入 MMIO、中断信息。
pub fn create_hw_objects() -> usize {
    let devices = crate::hw::pci::devices();
    let mut n = 0;
    for dev in devices.iter() {
        let path = dev.object_path();
        if let Ok(o) = crate::object::create_object(&path) {
            let _ = o.create_entry("state", AclMask::ENTRY_READ);
            let _ = o.create_entry("mmio", AclMask::ENTRY_READ);
            let _ = o.create_entry("irq", AclMask::ENTRY_READ);
            let _ = o.create_entry("vendor", AclMask::ENTRY_READ);
            let _ = o.create_entry("device", AclMask::ENTRY_READ);
            let _ = o.create_entry("class", AclMask::ENTRY_READ);
            let _ = o.write_entry("state", b"idle", AclMask::default_system());
            let _ = o.write_entry("mmio", format!("{:#x}", dev.bar[0]).as_bytes(), AclMask::default_system());
            let _ = o.write_entry("irq", format!("{}", dev.irq).as_bytes(), AclMask::default_system());
            let _ = o.write_entry("vendor", format!("{:04x}", dev.vendor_id).as_bytes(), AclMask::default_system());
            let _ = o.write_entry("device", format!("{:04x}", dev.device_id).as_bytes(), AclMask::default_system());
            let _ = o.write_entry("class", format!("{:02x}/{:02x}", dev.class, dev.subclass).as_bytes(), AclMask::default_system());
            n += 1;
        }
    }
    n
}

/// 阶段 4：创建系统全局基础纯控制对象（boot.md 阶段 4 第 5 条）
pub fn create_base_objects() {
    const BASE: [&str; 7] = [
        "/object/service_mgr",
        "/object/vm",
        "/object/ipc/mq",
        "/object/ipc/event",
        "/object/proc",
        "/object/window",
        "/object/net/sock",
    ];
    for path in BASE {
        let _ = crate::object::create_object(path);
    }
    // /object/service_mgr 默认 ACL：允许 CREATE_ENTRY，拒绝 DELETE_ENTRY（boot.md 阶段 4 第 6 条）
    if let Ok(o) = crate::object::lookup("/object/service_mgr") {
        let _ = o.create_entry("create", AclMask::ENTRY_WRITE);
    }
    crate::println!("[boot] base objects ready: service_mgr/vm/ipc/proc/window/net");
}

/// 阶段 4 收尾：对象管理器就绪并完成基线对象创建后推进
pub fn base_ready() {
    advance(P_BASE);
}

/// 阶段 5 收尾打印（挂载由 vfs 完成，此处只报阶段）
pub fn modules_ready(n: usize) {
    crate::println!("[boot] kernel extensions loaded: {}", n);
    advance(P_MODULE);
}

/// 阶段 6 收尾
pub fn user_ready(n: usize) {
    crate::println!("[boot] user-init up, services registered: {}", n);
    advance(P_USER);
}

/// 启动收尾：用户态服务已具备；图形环境与系统应用本轮不实现（不占阶段号）
pub fn finish() {
    crate::println!("[boot] boot sequence complete at phase 6: user services up, GUI/apps not built");
}
