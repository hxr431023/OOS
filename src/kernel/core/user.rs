//! 用户态 (ring3) 基础设施骨架：GDT + TSS + IDT(int 0x80 门) + 进 ring3 切换
use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, Ordering};

unsafe extern "C" { fn user_return_point(); }

#[unsafe(no_mangle)]
pub static mut KERNEL_RET: u64 = 0;
#[unsafe(no_mangle)]
pub static mut KERNEL_RSP: u64 = 0;
#[unsafe(no_mangle)]
pub static USER_EXIT_REQUESTED: AtomicBool = AtomicBool::new(false);
/// 最近一次用户程序 exit 的返回码
pub static EXIT_CODE: AtomicI64 = AtomicI64::new(0);
/// 最近一次 int 0x80 被打断时的代码段选择子（0x1B 表示来自 ring3）
#[unsafe(no_mangle)]
pub static mut USER_CS_SEEN: u64 = 0;

// ---- GDT 布局（64 位）----
const KCODE: u16 = 0x08;
const KDATA: u16 = 0x10;
const UCODE: u16 = 0x18;
const UDATA: u16 = 0x20;
const TSS_SEL: u16 = 0x28;

static mut GDT: [u64; 7] = [
    0x0000000000000000,
    0x00AF9A000000FFFF, // kernel code, DPL0, L=1
    0x00AF92000000FFFF, // kernel data, DPL0
    0x00AFFA000000FFFF, // user code, DPL3, L=1
    0x00AFF2000000FFFF, // user data, DPL3
    0, // TSS low
    0, // TSS high
];

// 64 位 TSS 的真实布局：RSP0 在偏移 0x04（前面只有 4 字节保留），
// 因此必须按 4 字节打包，否则 Rust 会插入 4 字节对齐填充，
// CPU 读到的 rsp0/ist 全是错位的值 —— 这正是 ring3 中断静默三重故障的根因。
#[repr(C, packed(4))]
struct TaskStateSegment {
    _res0: u32,
    rsp0: u64,
    rsp1: u64,
    rsp2: u64,
    _res1: u64,
    ist1: u64,
    ist2: u64,
    ist3: u64,
    ist4: u64,
    ist5: u64,
    ist6: u64,
    ist7: u64,
    _res2: u64,
    _res3: u16,
    iomap_base: u16,
}

static mut TSS: TaskStateSegment = TaskStateSegment {
    _res0: 0,
    rsp0: 0,
    rsp1: 0,
    rsp2: 0,
    _res1: 0,
    ist1: 0,
    ist2: 0,
    ist3: 0,
    ist4: 0,
    ist5: 0,
    ist6: 0,
    ist7: 0,
    _res2: 0,
    _res3: 0,
    iomap_base: 0xFFFF,
};

#[repr(C, packed)]
struct DescriptorPointer {
    limit: u16,
    base: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct IdtEntry {
    base_lo: u16,
    sel: u16,
    ist: u8,
    flags: u8,
    base_mid: u16,
    base_hi: u32,
    _zero: u32,
}

#[repr(align(16))]
struct ExcStack([u8; 8192]);
static mut EXC_STACK: ExcStack = ExcStack([0u8; 8192]);

static mut IDT: [IdtEntry; 256] = [IdtEntry {
    base_lo: 0,
    sel: 0,
    ist: 0,
    flags: 0,
    base_mid: 0,
    base_hi: 0,
    _zero: 0,
}; 256];

unsafe extern "C" {
    fn _int80_entry();
    fn _exc_ud();
    fn _exc_gp();
    fn _exc_pf();
    fn _exc_df();
    fn _exc_np();
    fn _exc_ss();
    fn _exc_ac();
    fn _exc_cp();
}

/// 异常转储（打印异常号/错误码/RIP/CR2，然后停）
#[unsafe(no_mangle)]
pub extern "C" fn exc_dump(frame: *const u64) {
    unsafe {
        let num = *frame.add(9);
        let err = *frame.add(10);
        let rip = *frame.add(11);
        let cr2: u64;
        core::arch::asm!("mov rax, cr2", out("rax") cr2, options(nomem, nostack));
        crate::println!(
            "\n!!! EXCEPTION #{} err=0x{:x} RIP=0x{:x} CR2=0x{:x}",
            num,
            err,
            rip,
            cr2
        );
    }
}

fn set_idt_gate_ist(vec: usize, offset: u64, sel: u16, flags: u8, ist: u8) {
    unsafe {
        set_idt_gate(vec, offset, sel, flags);
        IDT[vec].ist = ist;
    }
}

fn set_idt_gate(vec: usize, offset: u64, sel: u16, flags: u8) {
    unsafe {
        let e = &mut IDT[vec];
        e.base_lo = (offset & 0xFFFF) as u16;
        e.base_mid = ((offset >> 16) & 0xFFFF) as u16;
        e.base_hi = ((offset >> 32) & 0xFFFFFFFF) as u32;
        e.sel = sel;
        e.ist = 0;
        e.flags = flags;
        e._zero = 0;
    }
}

fn load_gdt() {
    unsafe {
        let base = core::ptr::addr_of!(GDT) as u64;
        let gdtr = DescriptorPointer { limit: 55u16, base };
        asm!("lgdt [{}]", in(reg) &gdtr, options(nostack));
        asm!(
            "lea rax, [rip + 2f]",
            "push 0x08",
            "push rax",
            "retfq",
            "2:",
            "mov ax, 0x10",
            "mov ds, ax",
            "mov es, ax",
            "mov ss, ax",
            options(nostack)
        );
    }
}

fn setup_tss() {
    unsafe {
        unsafe extern "C" {
            static kernel_stack_top: u8;
        }
        TSS.rsp0 = &raw const kernel_stack_top as u64;
        TSS.ist1 = (&raw const EXC_STACK as *const u8 as u64) + 8192 - 16;
        TSS.iomap_base = 0xFFFF;

        let base = &raw const TSS as u64;
        let limit: u64 = 0x67;
        let low = (limit & 0xFFFF)
            | ((base & 0xFFFF) << 16)
            | (((base >> 16) & 0xFF) << 32)
            | (0x09 << 40)
            | (1 << 47)
            | (((limit >> 16) & 0xF) << 48)
            | (((base >> 24) & 0xFF) << 56);
        let high = base >> 32;
        GDT[5] = low;
        GDT[6] = high;

        asm!("ltr ax", in("ax") TSS_SEL, options(nostack));
    }
}

fn load_idt() {
    unsafe {
        set_idt_gate(0x80, _int80_entry as u64, KCODE, 0xEE);
        // 异常门（DPL=0，供 ring3 出错时定位，避免 triple fault 无声冻结）
        set_idt_gate(0x06, _exc_ud as u64, KCODE, 0x8E); // #UD
        set_idt_gate_ist(0x0D, _exc_gp as u64, KCODE, 0x8E, 1); // #GP
        set_idt_gate_ist(0x0E, _exc_pf as u64, KCODE, 0x8E, 1); // #PF
        set_idt_gate_ist(0x08, _exc_df as u64, KCODE, 0x8E, 1); // #DF
        set_idt_gate(0x0B, _exc_np as u64, KCODE, 0x8E); // #NP
        set_idt_gate(0x0C, _exc_ss as u64, KCODE, 0x8E); // #SS
        set_idt_gate(0x11, _exc_ac as u64, KCODE, 0x8E); // #AC
        set_idt_gate(0x15, _exc_cp as u64, KCODE, 0x8E); // #CP
        let base = core::ptr::addr_of!(IDT) as u64;
        let limit = (core::mem::size_of::<IdtEntry>() * 256 - 1) as u16;
        let idtr = DescriptorPointer { limit, base };
        asm!("lidt [{}]", in(reg) &idtr, options(nostack));
    }
}

/// 初始化用户态基础设施（加载 GDT/TSS/IDT，不进 ring3）
pub fn init() {
    load_gdt();
    setup_tss();
    load_idt();
    // 诊断：打印 IDT 门 offset，确认门设置正确（不触发任何中断）
    let (off80, off6) = unsafe {
        (
            ((IDT[0x80].base_hi as u64) << 32)
                | ((IDT[0x80].base_mid as u64) << 16)
                | (IDT[0x80].base_lo as u64),
            ((IDT[0x06].base_hi as u64) << 32)
                | ((IDT[0x06].base_mid as u64) << 16)
                | (IDT[0x06].base_lo as u64),
        )
    };
    crate::println!(
        "IDT diag: 0x80->{:#x} (_int80={:#x})  0x06->{:#x} (_exc_ud={:#x})",
        off80,
        _int80_entry as u64,
        off6,
        _exc_ud as u64
    );
    // 读回 GDTR/IDTR/TR，确认加载真的生效（而非只写了内存里的表）
    unsafe {
        let mut ib = [0u8; 10];
        asm!("sidt [{}]", in(reg) ib.as_mut_ptr(), options(nostack));
        let mut gb = [0u8; 10];
        asm!("sgdt [{}]", in(reg) gb.as_mut_ptr(), options(nostack));
        let il = u16::from_le_bytes([ib[0], ib[1]]);
        let iba = u64::from_le_bytes([ib[2], ib[3], ib[4], ib[5], ib[6], ib[7], ib[8], ib[9]]);
        let gl = u16::from_le_bytes([gb[0], gb[1]]);
        let gba = u64::from_le_bytes([gb[2], gb[3], gb[4], gb[5], gb[6], gb[7], gb[8], gb[9]]);
        let tr: u16;
        asm!("str {0:x}", out(reg) tr, options(nostack));
        crate::println!(
            "IDTR base={:#x} limit={} (want {:#x}/4095) | GDTR base={:#x} limit={} (want {:#x}/55) | TR={:#x} | GDT[5]={:#x} GDT[6]={:#x}",
            iba, il, &raw const IDT as u64,
            gba, gl, &raw const GDT as u64,
            tr, GDT[5], GDT[6]
        );
    }
    crate::println!(
        "user-mode infra: GDT + TSS + IDT ready (TSS.rsp0={:#x}, IST1={:#x})",
        unsafe { TSS.rsp0 },
        unsafe { TSS.ist1 }
    );
}

/// 打印用户态基础设施关键地址（shell `diag` 命令触发，便于连接后捕获）
pub unsafe fn dump_user_diag() {
    unsafe extern "C" {
        static kernel_stack_top: u8;
        static user_stack_top: u8;
    }
    let rsp0 = TSS.rsp0;
    let kstack = &raw const kernel_stack_top as u64;
    let ustack = &raw const user_stack_top as u64;
    crate::println!(
        "TSS.rsp0={:#x}  kernel_stack_top={:#x}  user_stack_top={:#x}",
        rsp0,
        kstack,
        ustack
    );
    crate::println!(
        "user_code={:#x}  _int80_entry={:#x}",
        &raw const USER_CODE as u64,
        _int80_entry as u64
    );
    crate::println!(
        "GDT[3](UCODE)={:#x}  GDT[4](UDATA)={:#x}  GDT[5](TSSlo)={:#x}",
        GDT[3],
        GDT[4],
        GDT[5]
    );
    // sidt 读回 IDTR，确认 lidt 是否设置正确
    let mut buf: [u8; 10] = [0; 10];
    asm!("sidt [{}]", in(reg) buf.as_mut_ptr(), options(nostack));
    let idt_limit = u16::from_le_bytes([buf[0], buf[1]]);
    let idt_base = u64::from_le_bytes([
        buf[2], buf[3], buf[4], buf[5], buf[6], buf[7], buf[8], buf[9],
    ]);
    crate::println!(
        "IDTR: base={:#x} limit={}  (IDT addr={:#x})",
        idt_base,
        idt_limit,
        &raw const IDT as u64
    );
}

// ---- int 0x80 系统调用入口（ring3 -> ring0）----
core::arch::global_asm!(
    r#"
    .section .text
    .global user_return_point
user_return_point:
    ret

    .macro PUSHALL
        push rax
        push rcx
        push rdx
        push rdi
        push rsi
        push r8
        push r9
        push r10
        push r11
    .endm
    .section .text
    .extern syscall_dispatch
    .global _int80_entry
    _int80_entry:
        push rcx
        push r11
        push rdi
        push rsi
        push rdx
        push r10
        push r8
        push r9
        push rax
        mov rax, [rsp + 80]    // 8 个 push + RIP 之后是 CS；再算上本次 push 共 80
        mov [rip + USER_CS_SEEN], rax
        pop rax
        mov r9, r8
        mov r8, r10
        mov rcx, rdx
        mov rdx, rsi
        mov rsi, rdi
        mov rdi, rax
        call syscall_dispatch
        pop r9
        pop r8
        pop r10
        pop rdx
        pop rsi
        pop rdi
        cmp byte ptr [rip + USER_EXIT_REQUESTED], 0
        jne 1f
        pop r11
        pop rcx
        iretq
    1:
        mov rsp, [rip + KERNEL_RSP]
        jmp qword ptr [rip + KERNEL_RET]

    .global _exc_ud
    _exc_ud:
        cli
        mov dx, 0x3F8
        mov al, 'U'
        out dx, al
        push 0
        push 6
        jmp exc_common
    .global _exc_gp
    _exc_gp:
        cli
        mov dx, 0x3F8
        mov al, 'G'
        out dx, al
        push 13
        jmp exc_common
    .global _exc_pf
    _exc_pf:
        cli
        mov dx, 0x3F8
        mov al, 'P'
        out dx, al
        push 14
        jmp exc_common
    .global _exc_df
    _exc_df:
        cli
        mov dx, 0x3F8
        mov al, 'D'
        out dx, al
        push 8
        jmp exc_common
    .global _exc_np
    _exc_np:
        cli
        mov dx, 0x3F8
        mov al, 'N'
        out dx, al
        push 11
        jmp exc_common
    .global _exc_ss
    _exc_ss:
        cli
        mov dx, 0x3F8
        mov al, 'S'
        out dx, al
        push 12
        jmp exc_common
    .global _exc_ac
    _exc_ac:
        cli
        mov dx, 0x3F8
        mov al, 'A'
        out dx, al
        push 17
        jmp exc_common
    .global _exc_cp
    _exc_cp:
        cli
        mov dx, 0x3F8
        mov al, 'C'
        out dx, al
        push 21
        jmp exc_common

    exc_common:
        PUSHALL
        mov rdi, rsp
        mov dx, 0x3F8
        mov al, 'X'
        out dx, al
        hlt
        jmp exc_common
    "#
);

/// 独立用户代码页（4K 对齐，避免与内核代码共用页）
#[repr(align(4096))]
struct UserCodePage([u8; 4096]);
static mut USER_CODE: UserCodePage = UserCodePage([0u8; 4096]);

/// 独立用户栈页（4K 对齐）
#[repr(align(4096))]
struct UserStackPage([u8; 4096]);
static mut USER_STACK: UserStackPage = UserStackPage([0u8; 4096]);

/// 用户态程序字节码（手写机器码，运行在 ring3）：
///   mov eax, 99  / int 0x80 / jmp $
const USER_PROG: [u8; 9] = [
    0xB8, 0x63, 0x00, 0x00, 0x00, // mov eax, 99
    0xCD, 0x80,                   // int 0x80
    0xEB, 0xFE,                   // jmp $
];

/// 把某地址所在页（含上级表项）置 U/S+RW，兼容 1GB/2MB/4KB 映射
pub unsafe fn make_user_page(addr: u64) {
    let cr3: u64;
    asm!("mov rax, cr3", out("rax") cr3, options(nomem, nostack));
    let pml4 = (cr3 & !0xFFF) as *mut u64;
    let i4 = ((addr >> 39) & 0x1FF) as usize;
    let e4 = *pml4.add(i4);
    *pml4.add(i4) = e4 | 0x6;

    let pdpt = (e4 & 0x000F_FFFF_FFFF_F000) as *mut u64;
    let i3 = ((addr >> 30) & 0x1FF) as usize;
    let e3 = *pdpt.add(i3);
    if e3 & 0x80 != 0 { // 1GB page
        *pdpt.add(i3) = e3 | 0x6;
        asm!("invlpg [{}]", in(reg) addr & !0xFFF, options(nostack));
        return;
    }
    *pdpt.add(i3) = e3 | 0x6;

    let pd = (e3 & 0x000F_FFFF_FFFF_F000) as *mut u64;
    let i2 = ((addr >> 21) & 0x1FF) as usize;
    let e2 = *pd.add(i2);
    if e2 & 0x80 != 0 { // 2MB page
        *pd.add(i2) = e2 | 0x6;
    } else {
        *pd.add(i2) = e2 | 0x6;
        let pt = (e2 & 0x000F_FFFF_FFFF_F000) as *mut u64;
        let i1 = ((addr >> 12) & 0x1FF) as usize;
        let e1 = *pt.add(i1);
        *pt.add(i1) = e1 | 0x6;
    }
    asm!("invlpg [{}]", in(reg) addr & !0xFFF, options(nostack));
}

/// 准备用户态：给用户代码页和用户栈页设 U/S
pub unsafe fn prepare_user() {
    let code = &raw const USER_CODE as *mut u8;
    let stack = &raw const USER_STACK as *mut u8;
    core::ptr::copy_nonoverlapping(USER_PROG.as_ptr(), code, USER_PROG.len());
    make_user_page(code as u64);
    make_user_page(stack as u64);
    crate::println!(
        "user pages set to U/S: code={:#x} stack={:#x} bytes={}",
        code as u64,
        stack as u64,
        USER_PROG.len()
    );
}

/// 用户程序映像池：每次 exec 占用一页，进程之间互不覆盖
const MAX_IMG: usize = 32;
#[repr(align(4096))]
struct ImgPool([u8; 4096 * MAX_IMG]);
static mut IMG_POOL: ImgPool = ImgPool([0u8; 4096 * MAX_IMG]);
static mut IMG_SLOT: usize = 0;

/// 装载并运行一段用户映像（ring3），跑完（exit 系统调用）后返回退出码。
/// 映像最大 4KiB，装载到独立代码页；栈使用独立 4KiB 页。
pub unsafe fn exec(code: &[u8]) -> i64 {
    if code.is_empty() || code.len() > 4096 {
        return -1;
    }
    let slot = IMG_SLOT % MAX_IMG;
    IMG_SLOT = IMG_SLOT.wrapping_add(1);
    let base = (&raw mut IMG_POOL as *mut u8).add(slot * 4096);
    core::ptr::write_bytes(base, 0x90, 4096); // NOP 填充
    core::ptr::copy_nonoverlapping(code.as_ptr(), base, code.len());

    let stack = &raw const USER_STACK as *mut u8;
    core::ptr::write_bytes(stack, 0, 4096);

    make_user_page(base as u64);
    make_user_page(stack as u64);

    USER_EXIT_REQUESTED.store(false, Ordering::SeqCst);
    EXIT_CODE.store(0, Ordering::SeqCst);
    switch_to_user(stack as u64 + 4096 - 16, base as u64);
    EXIT_CODE.load(Ordering::SeqCst)
}

/// init（PID=1）的 ring3 映像：bringup(90) -> report(92) -> exit(99)
pub fn init_image() -> [u8; 25] {
    [
        0xB8, 0x5A, 0x00, 0x00, 0x00, 0xCD, 0x80, // mov eax,90 / int 0x80
        0xB8, 0x5C, 0x00, 0x00, 0x00, 0xCD, 0x80, // mov eax,92 / int 0x80
        0x31, 0xFF,                               // xor edi,edi (exit code 0)
        0xB8, 0x63, 0x00, 0x00, 0x00, 0xCD, 0x80, // mov eax,99 / int 0x80
        0xEB, 0xFE,                                // jmp $
    ]
}

/// 服务程序（ring3 桩）：tick(id) -> exit(0)
pub fn service_image(id: u32) -> [u8; 23] {
    let b = id.to_le_bytes();
    [
        0xB8, 0x5B, 0x00, 0x00, 0x00, // mov eax,91 (tick)
        0xBF, b[0], b[1], b[2], b[3], // mov edi,id
        0xCD, 0x80,                   // int 0x80
        0x31, 0xFF,                   // xor edi,edi
        0xB8, 0x63, 0x00, 0x00, 0x00, // mov eax,99 (exit)
        0xCD, 0x80,                   // int 0x80
        0xEB, 0xFE,                   // jmp $
    ]
}

/// 创建 init 进程对象（PID=1）并进入 ring3 跑启动组
pub unsafe fn run_init() -> i64 {
    let p = crate::process::create_process("init", crate::process::ProcCategory::SystemCore);
    *p.state.lock() = crate::process::ProcState::Running;
    crate::println!("[init] PID=1 process object created, entering ring3");
    let img = init_image();
    let rc = exec(&img);
    crate::println!("[init] ring3 init returned rc={}", rc);
    rc
}

/// 从内核切到 ring3（naked：入口 rsp 即返回地址，桩 ret 可精确回落）
#[unsafe(naked)]
pub unsafe extern "C" fn switch_to_user(stack: u64, rip: u64) {
    core::arch::naked_asm!(
        "mov [rip + KERNEL_RSP], rsp",
        "lea rax, [rip + {ret}]",
        "mov [rip + KERNEL_RET], rax",
        "push 0x23",
        "push rdi",
        "push 0x202",
        "push 0x1B",
        "push rsi",
        "iretq",
        ret = sym user_return_point,
    )
}

/// 进入 ring3 执行一次演示程序
pub unsafe fn run_user() {
    USER_EXIT_REQUESTED.store(false, Ordering::SeqCst);
    let code = (&raw const USER_CODE as *const u8) as u64;
    let stack_top = (&raw const USER_STACK as *const u8) as u64 + 4096 - 16;
    crate::println!("[user] enter ring3: rip={:#x} rsp={:#x}", code, stack_top);
    switch_to_user(stack_top, code);
    crate::println!("[user] back to ring0 (ring3 exited via int 0x80)");
}

// 用户栈（ring3）
core::arch::global_asm!(
    r#"
    .section .bss
    .align 16
    user_stack:
        .space 8192
    .global user_stack_top
    user_stack_top:
    "#
);
