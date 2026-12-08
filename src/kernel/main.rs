#![no_std]
#![no_main]
#![feature(alloc_error_handler)]
#![feature(naked_functions)]
#![allow(unsafe_op_in_unsafe_fn)]

extern crate alloc;

use core::panic::PanicInfo;

// ===== 三层结构：core（微内核）/ aux_modules（内核扩展）/ services（服务）=====

// core：微内核常驻
#[path = "core/sync.rs"] mod sync;
#[path = "core/memory.rs"] mod memory;
#[path = "core/console.rs"] mod console;
#[path = "core/vga.rs"] mod vga;
#[path = "core/font8x8.rs"] mod font8x8;
#[path = "core/fb.rs"] mod fb;
#[path = "core/keyboard.rs"] mod keyboard;
#[path = "core/shell.rs"] mod shell;
#[path = "core/font_loader.rs"] mod font_loader;
#[path = "core/font_resmap.rs"] mod font_resmap;
#[path = "core/char_mapper.rs"] mod char_mapper;
#[path = "core/font/mod.rs"] mod font;
#[path = "core/cjk_render.rs"] mod cjk_render;

// core：对象与系统调用
#[path = "core/object/mod.rs"] mod object;
#[path = "core/acl.rs"] mod acl;
#[path = "core/ipc.rs"] mod ipc;
#[path = "core/glue_layer.rs"] mod glue_layer;
#[path = "core/api_parser.rs"] mod api_parser;
#[path = "core/syscall.rs"] mod syscall;

// core：内存 / 进程 / 硬件 / 日志 / 驱动
#[path = "core/mm/mod.rs"] mod mm;
#[path = "core/process/mod.rs"] mod process;
#[path = "core/process/scheduler.rs"] mod scheduler;
#[path = "core/user.rs"] mod user;
#[path = "core/hw/mod.rs"] mod hw;
#[path = "core/log/mod.rs"] mod log;
#[path = "core/driver/mod.rs"] mod driver_mgr;

// core：启动阶段机
#[path = "core/boot.rs"] mod boot;

// aux_modules：内核扩展模块
#[path = "aux_modules/module/mod.rs"] mod module_mgr;
#[path = "aux_modules/fs/mod.rs"] mod fs;
#[path = "aux_modules/net/mod.rs"] mod net;
#[path = "aux_modules/vfs/mod.rs"] mod vfs;
#[path = "aux_modules/vm/mod.rs"] mod vm;
#[path = "aux_modules/ui/mod.rs"] mod gfx;
#[path = "aux_modules/linux_compat/mod.rs"] mod linux_compat;
#[path = "aux_modules/subsys/mod.rs"] mod subsys;


// services：用户态服务（内核侧服务管理骨架）
#[path = "services/service/mod.rs"] mod service;
#[path = "services/api/mod.rs"] mod api_bridge;
#[path = "services/user/mod.rs"] mod svc_user;

// 启动入口与 syscall 入口的全局汇编（替代 src/asm/*.s，避免依赖独立 nasm）
core::arch::global_asm!(
    r#"

    .section .boot
    .global _boot_rust_entry
    _boot_rust_entry:
        mov rsp, offset kernel_stack_top
        movabs rax, 0x800000
        mov rbx, qword ptr [rax]
        mov rbp, qword ptr [rax+8]
        mov r12, qword ptr [rax+16]
        mov r13, qword ptr [rax+24]
        mov r14, qword ptr [rax+32]
        mov r15, qword ptr [rax+40]
        mov qword ptr [rip + FB_BASE], rbx
        mov qword ptr [rip + FB_W], rbp
        mov qword ptr [rip + FB_H], r12
        mov qword ptr [rip + FB_STRIDE], r13
        mov qword ptr [rip + FB_BPP], r14
        mov qword ptr [rip + FB_FORMAT], r15
        movabs rax, offset _kmain
        jmp rax

    .section .boot
    .hang:
        hlt
        jmp .hang

    .section .bss
    .align 16
    kernel_stack:
        .space 1048576
    .global kernel_stack_top
    kernel_stack_top:

    "#
);

core::arch::global_asm!(
    r#"
    .section .text
    .global _syscall_entry
    _syscall_entry:
        swapgs
        mov qword ptr gs:[0x8], rsp
        mov rsp, qword ptr gs:[0x0]
        push qword ptr gs:[0x8]
        push rcx
        push r11
        push rdi
        push rsi
        push rdx
        push r10
        push r8
        push r9
        mov rdi, rax
        movabs rax, offset syscall_dispatch
        call rax
        pop r9
        pop r8
        pop r10
        pop rdx
        pop rsi
        pop rdi
        pop r11
        pop rcx
        pop rsp
        swapgs
        sysretq
    "#
);

fn sio_putc(c: u8) {
    unsafe {
        core::arch::asm!("out dx, al", in("dx") 0x3F8u16, in("al") c, options(nomem, nostack));
    }
}
fn sio_str(s: &str) {
    for b in s.bytes() {
        sio_putc(b);
    }
}
const SIO_HEX: &[u8; 16] = b"0123456789abcdef";

/// 开机是否演示一次进入 ring3（若该演示导致卡死，先置 false 以恢复正常开机）
const RING3_BOOT_DEMO: bool = true;
fn sio_hex64(v: u64) {
    for i in 0..16 {
        let n = ((v >> (60 - i * 4)) & 0xF) as usize;
        sio_putc(SIO_HEX[n]);
    }
}

#[unsafe(no_mangle)]
static mut FB_BASE: u64 = 0;
#[unsafe(no_mangle)]
static mut FB_W: u64 = 0;
#[unsafe(no_mangle)]
static mut FB_H: u64 = 0;
#[unsafe(no_mangle)]
static mut FB_STRIDE: u64 = 0;
#[unsafe(no_mangle)]
static mut FB_BPP: u64 = 0;
#[unsafe(no_mangle)]
static mut FB_FORMAT: u64 = 0;

#[unsafe(no_mangle)]
unsafe extern "C" fn _kmain(_uefi_mem_info: *const memory::UefiMemoryMap) {
    // D2：真实 ram 区间由 bootloader 在 exit_boot_services 前读 UEFI memory map 得到，
    // 写到固定物理地址 0x800030/0x800038（exit 后保留）；fb 信息仍在 0x800000。
    // 本机 bootloader 用 jmp 进入、不按 C ABI 传参，因此以固定地址为准。
    let ram_start = unsafe { core::ptr::read_volatile(0x800030 as *const u64) };
    let ram_end = unsafe { core::ptr::read_volatile(0x800038 as *const u64) };
    if ram_start < 0x100000 || ram_end <= ram_start {
        sio_str("[mem] FATAL: invalid UEFI ram range (bootloader did not publish memory map)\n");
        loop {
            unsafe { core::arch::asm!("hlt", options(nomem, nostack)); }
        }
    }
    // framebuffer：保留 0x800000 机制，但先校验宽高/stride 是否合理，不合理回退文本 0xB8000
    let fb_base_raw = unsafe { core::ptr::read_volatile(0x800000 as *const u64) };
    let fb_w = unsafe { core::ptr::read_volatile(0x800008 as *const u64) } as u32;
    let fb_h = unsafe { core::ptr::read_volatile(0x800010 as *const u64) } as u32;
    let fb_stride = unsafe { core::ptr::read_volatile(0x800018 as *const u64) } as u32;
    let fb_bpp = unsafe { core::ptr::read_volatile(0x800020 as *const u64) } as u32;
    let fb_fmt = unsafe { core::ptr::read_volatile(0x800028 as *const u64) } as u32;
    let fb_ok = fb_base_raw != 0
        && fb_w > 0 && fb_w <= 8192
        && fb_h > 0 && fb_h <= 8192
        && fb_bpp > 0
        && fb_stride >= fb_w.saturating_mul(fb_bpp);
    let mem = memory::UefiMemoryMap {
        ram_start,
        ram_end,
        fb_base: if fb_ok { fb_base_raw } else { 0 },
        fb_width: if fb_ok { fb_w } else { 0 },
        fb_height: if fb_ok { fb_h } else { 0 },
        fb_stride: if fb_ok { fb_stride } else { 0 },
        fb_bpp: if fb_ok { fb_bpp } else { 0 },
        fb_format: if fb_ok { fb_fmt } else { 0 },
    };
    // 结构化一行日志（替代原 [K800=][K900=][PTR=][MEM=][MM start=] 裸十六进制转储）
    sio_str("[mem] uefi ram=0x");
    sio_hex64(mem.ram_start);
    sio_str("-0x");
    sio_hex64(mem.ram_end);
    sio_str(" fb=");
    sio_hex64(mem.fb_width as u64);
    sio_str("x");
    sio_hex64(mem.fb_height as u64);
    sio_str("x");
    sio_hex64(mem.fb_bpp as u64);
    sio_str("bpp stride=");
    sio_hex64(mem.fb_stride as u64);
    sio_str(" fmt=");
    sio_hex64(mem.fb_format as u64);
    sio_str("\n");
    // D2 修订：读取 bootloader 交出的 (base,len,type) 描述符数组
    let mut descs = [(0u64, 0u64, 0u32); 64];
    let ndesc = unsafe { core::ptr::read_volatile(0x800040 as *const u64) as usize };
    let n = core::cmp::min(ndesc, 64);
    for i in 0..n {
        let p = 0x800048 + i * 24;
        let b = unsafe { core::ptr::read_volatile(p as *const u64) };
        let l = unsafe { core::ptr::read_volatile((p + 8) as *const u64) };
        let ty = unsafe { core::ptr::read_volatile((p + 16) as *const u32) };
        descs[i] = (b, l, ty);
    }
    for &(b, l, ty) in &descs[..n] {
        if ty == 7 && l > 0 {
            sio_str("[mem] free range base=0x");
            sio_hex64(b);
            sio_str(" len=0x");
            sio_hex64(l);
            sio_str("\n");
        }
    }
    memory::init(&mem, &descs[..n]);
    // D1：内核镜像区间与页分配器区间核对（串口证据）
    {
        let (pstart, pend) = memory::phys_range();
        sio_str("[mem] kernel_end=0x");
        sio_hex64(memory::kernel_end_addr() as u64);
        sio_str(" phys_start=0x");
        sio_hex64(pstart as u64);
        sio_str(" phys_end=0x");
        sio_hex64(pend as u64);
        sio_str("\n");
        if pstart >= pend {
            sio_str("[mem] FATAL: no allocatable physical memory after kernel image\n");
            loop {
                unsafe { core::arch::asm!("hlt", options(nomem, nostack)); }
            }
        }
    }
    // 必须在 memory::init 之后初始化显示层，否则 FB_INFO 仍为 0，vga 会误判无 GOP 走 0xB8000
    console::init();
    vga::init();
    println!("=== Hybrid kernel starting ===");
    println!("heap allocator ready");

    // ---- 阶段 3：微内核（临时页表 / 物理内存 / 异常+APIC / PCIe 枚举 / 文字控制台）----
    boot::advance(boot::P_MICRO);
    hw::time::init();
    keyboard::init();
    log::init();
    hw::apic::init();

    mm::page_table::init();
    mm::iommu::init();

    // PCIe 枚举在微内核阶段完成，阶段 4 才把设备变成硬件对象
    hw::pci::init();

    // ---- 阶段 4：内核基座（对象管理器 / ACL / IPC / 硬件对象 / 全局基础对象）----
    object::init();
    acl::init();
    ipc::init();
    boot::init_object();
    println!("kobject subsystem ready");
    let nhw = boot::create_hw_objects();
    boot::create_base_objects();
    println!("[boot] pci hardware objects: {}", nhw);
    boot::base_ready();

    // ---- 阶段 5：内核扩展（模块加载）→ 挂载根文件系统与 /system 虚拟节点 ----
    module_mgr::init();
    let nmod = module_mgr::manager().load_builtins();
    println!("[module] built-ins loaded: {}", nmod);
    glue_layer::init();
    syscall::init();
    vfs::init();
    println!("syscall + vfs ready");
    // 内核扩展模块自身初始化（aux_modules 层）
    api_bridge::init();
    driver_mgr::init();
    net::init();
    gfx::init();
    vm::init();
    linux_compat::init();
    subsys::init();
    boot::modules_ready(nmod);

    // ---- 阶段 6：用户态主程序（init PID=1 拉起服务管理机/容器/触发任务器）----
    process::init();
    scheduler::init();
    user::init();
    unsafe { user::prepare_user(); }
    svc_user::init();
    service::init();
    boot::user_ready(service::list().len());

    // init：内核只建进程对象，业务由 ring3 的 init 通过系统调用驱动
    unsafe { user::run_init(); }
    // 服务：每个已启动的服务装载成 ring3 进程，运行一次服务体
    for i in 0..service::count() {
        let running = service::list().iter().any(|(n, st, _)| {
            Some(n.as_str()) == service::name_at(i).as_deref() && *st == service::SvcState::Running
        });
        if running {
            let _ = svc_user::spawn_index(i);
        }
    }
    service::report();

    println!("=== ALL SUBSYSTEMS INITIALIZED ===");
    boot::finish();
    service::selftest();

    // D3 启动自检：ACL 判定（不依赖键盘交互，串口/屏幕留证）
    {
        use acl::AclMask;
        let obj = crate::object::create_object("/object/acltest")
            .unwrap_or_else(|_| crate::object::lookup("/object/acltest").unwrap());
        let _ = obj.create_entry("probe", AclMask::default_system());
        let _ = obj.write_entry("probe", b"seed", AclMask::default_system());
        let r_empty = obj.read_entry("probe", AclMask::empty());
        let r_rd = obj.read_entry("probe", AclMask::ENTRY_READ);
        let r_wr = obj.write_entry("probe", b"x", AclMask::ENTRY_READ);
        println!("[acltest] empty read => {}", if r_empty.is_err() { "EACCES(deny) OK" } else { "ALLOWED BAD" });
        println!("[acltest] read-only read => {}", if r_rd.is_ok() { "OK" } else { "DENIED BAD" });
        println!("[acltest] read-only write => {}", if r_wr.is_err() { "EACCES(deny) OK" } else { "ALLOWED BAD" });
        let pass = r_empty.is_err() && r_rd.is_ok() && r_wr.is_err();
        println!("[acltest] {}", if pass { "PASS" } else { "FAIL" });
    }

    println!("[user] ring3 ready (init and services ran in CPL3; `ring3` in shell re-enters)");

    // 进入交互式串口 shell（真正的操作系统：可敲命令、看响应）
    // 显示层就绪后重新清屏白底，覆盖 VirtualBox 早期残留的洋红背景
    crate::fb::clear();
    shell::run();
}

#[panic_handler]
fn panic_handler(info: &PanicInfo) -> ! {
    println!("\nKERNEL PANIC! {:?}", info);
    loop {
        unsafe { core::arch::asm!("hlt") };
    }
}

#[global_allocator]
static GLOBAL_ALLOC: memory::KernelHeap = memory::KernelHeap::new();

#[alloc_error_handler]
fn alloc_error_handler(layout: core::alloc::Layout) -> ! {
    println!("Alloc OOM! layout {:?}", layout);
    loop {
        unsafe { core::arch::asm!("hlt") };
    }
}
