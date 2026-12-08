# OOS 实现归属矩阵（内核 / 内核扩展模块 / 用户态服务）

> 依据：`specs/docs/kernel.md` §1「归属判据」——**能提高速度、且出错率较低** → 内核扩展模块（Ring0，`kernel/modules` 或 `kernel/aux_modules`）；性能收益不足或出错概率高 → 用户态服务（Ring3）。
> 另依据 `boot.md` 阶段划分：阶段 1–3 裸微内核，阶段 4 对象管理器（分水岭），阶段 5 内核扩展，阶段 6 init 与常驻前台程序。
> 本矩阵是本轮实现的施工依据：凡标「内核」的必须常驻 `hybrid_kernel` 主镜像；标「扩展」的走 `module::load_module` 可加载路径；标「服务」的只建对象/契约/进程骨架，不写图形界面。

## 0 一句话结论

| 层 | 放什么 | 不放什么 |
| --- | --- | --- |
| 微内核常驻（Ring0） | 调度、物理内存、页表、中断/APIC、IPC 原语、对象管理器、ACL、PCI 枚举、系统调用入口 | 文件系统实现、协议栈、驱动业务、任何用户态策略 |
| 内核扩展模块（Ring0，可加载） | 块设备、磁盘 FS、VFS 适配、`/system/dev` `/system/proc` `/system/sys` 虚拟节点后端、网络协议栈、网卡、显卡、输入、VMX（按需） | 服务编排、账户/登录策略、应用逻辑 |
| 用户态服务（Ring3） | init、服务管理器、服务运行容器、触发任务器、设备管理器、网络管理、音频、日志、电源、时间同步、账户/认证、会话、安装/更新、备份、Linux 兼容层 | GUI/合成器/桌面（本轮不写）、系统应用（本轮不做） |

## 1 启动流程归属（boot.md 阶段）

| 阶段 | 内容 | 归属 | 落地位置 | 本轮状态 |
| --- | --- | --- | --- | --- |
| 1–2 | UEFI、bootloader、内存图、GOP、跳转内核 | 引导程序（内核外） | `bootloader/` | 已有（描述符数组） |
| 3 | 临时页表、物理内存、异常/APIC、PCI 枚举、文字控制台 | **内核（常驻）** | `mm/`、`hw/`、`console.rs`、`fb.rs` | 已有 |
| 4 | 对象管理器、ACL、IPC、PCI 硬件对象批量创建、全局基础对象 | **内核（常驻）** | `object/`、`acl.rs`、`ipc.rs`、`hw/pci.rs` | 已有（需补阶段编排） |
| 5 | 块设备 / FS / VFS / 虚拟节点 / 网络栈 / 显卡 / 输入 / VMX 模块加载 | **内核扩展模块** | `module/` + 各模块注册函数 | 加载器为占位，本轮写实 |
| 6 | 创建 init 进程对象、拉起常驻前台程序 | **用户态服务** | `process/`、`service/`、`user.rs` | 仅有进程表，本轮补服务骨架 |

## 2 逐子系统归属

### 2.1 微内核常驻（不可卸载）

| 子系统 | 归属理由 | 代码 |
| --- | --- | --- |
| 物理内存 / 页表 / free ranges | 调度与分配的最底层，必须常驻 | `memory.rs`、`mm/page_table.rs` |
| 调度器 / 上下文切换 | 性能敏感，IPC 直达 | `process/`（本轮补 PCB 与就绪队列） |
| 中断 / APIC / 异常 | 硬件基础，不可延后 | `hw/apic.rs`、`user.rs` 异常门 |
| IPC 原语（mq/event/waitqueue） | 微内核核心，必须常驻 | `ipc.rs` |
| 对象管理器 / 条目 / ACL | 系统分水岭，基座 | `object/`、`acl.rs` |
| PCIe 枚举 | 阶段 3–4 硬件基础 | `hw/pci.rs` |
| 系统调用入口 | Ring3→Ring0 唯一门 | `syscall.rs`、`user.rs` |
| 内核模块加载器 | 需要 Ring0 映射与重定位 | `module/`（本轮写实） |

### 2.2 内核扩展模块（Ring0，可加载）

| 模块 | 目录（规范） | 归属理由 | 本轮落地 |
| --- | --- | --- | --- |
| 块设备服务 | `kernel/modules/block` | 中断/ DMA 密集，用户态往返代价高 | 注册为内置模块（`block`），模块表可见 |
| 磁盘文件系统 | `kernel/aux_modules/fs` | 与块设备同层，缓存命中要求高 | 内置模块 `fs` |
| VFS 适配层 | `kernel/aux_modules/vfs` | 路径解析高频，放用户态收益低 | 内置模块 `vfs` |
| `/system/dev` `/system/proc` `/system/sys` 虚拟节点后端 | `kernel/aux_modules/vfs` | 与 VFS 同层，直接读内核计数 | 绑定到 VFS 挂载 |
| 网络协议栈 | `kernel/aux_modules/net` | 收包路径性能敏感 | 内置模块 `net` |
| 网卡硬件服务 | `kernel/modules/net` | 中断/DMA | 内置模块 `nic` |
| 显卡服务 | `kernel/modules/gpu` | 帧缓冲直写 | 内置模块 `gpu` |
| 输入服务 | `kernel/modules/input` | 中断驱动 | 内置模块 `input` |
| VMX 虚拟化 | `kernel/modules/vmx` | 仅 CPU 支持时加载 | 条件模块（按 CPUID 判定） |
| 时间/RTC 底层 | `kernel/modules/rtc` | 端口 IO，极轻 | 内置模块 `rtc` |

> 上述模块本轮以「内置模块 + 统一模块表 + 可加载接口」实现：`module::load_module` 走真实 ELF 头解析与段映射，`module::register_builtin` 走静态注册；两条路径都进同一张模块表，`kernel.api` 的 `modules` 条目可读。

### 2.3 用户态服务（Ring3）

| 服务 | 目录（规范） | 归属理由 | 本轮落地 |
| --- | --- | --- | --- |
| init（PID=1） | `userland/init` | 用户空间总编排，崩溃可重启 | 进程对象 + 启动组编排 |
| 服务管理器 SCM | `userland/services/manager` | 策略多、易出错 | 对象 `/object/service/mgr` + 契约 |
| 服务加载器 | `userland/services/loader` | 解析 `.service`、校验 | 服务描述解析（内存表） |
| 服务运行容器 | `userland/services/host` | 打包多服务、线程隔离 | 容器对象 + 服务线程登记 |
| 触发任务器 | `userland/services/trigger` | 计划/条件触发，策略复杂 | 触发器对象 + 定时/事件规则 |
| 设备管理器 | `userland/devmgr` | 设备发现与匹配编排 | 对象 + 契约骨架 |
| 网络管理 | `userland/netmgr` | 策略与配置 | 对象 + 契约骨架 |
| 日志服务 | `userland/log` | 落盘与轮转 | 对象 + 契约骨架 |
| 电源管理 | `userland/power` | 策略、休眠 | 对象 + 契约骨架 |
| 音频服务 | `userland/audio` | 混音策略 | 对象 + 契约骨架 |
| 账户/认证 | `userland/auth` | 凭据、策略 | 对象 + 契约骨架 |
| 会话 | `userland/session` | 登录会话 | 对象 + 契约骨架 |
| 安装/更新/备份 | `userland/install|update|backup` | 流程编排 | 对象 + 契约骨架 |
| Linux 兼容层 | `userland/linux_compat` | 系统调用翻译 | 现有 `linux_compat/` 保留 |
| **GUI / 合成器 / 桌面 / 系统应用** | — | — | **本轮不实现**（用户明确排除） |

## 3 判据落地规则（写代码时的硬约束）

1. 中断上下文里只做「内核」层的事：收包、置位、唤醒；协议解析若在扩展模块也必须短路径。
2. 任何需要「策略、配置、重试、用户可见状态」的逻辑，一律进服务层，内核只提供对象与 IPC。
3. 扩展模块失败必须可降级：`module::load_module` 返回错误、打日志、不影响已加载模块与基座。
4. 服务崩溃由服务管理器按「重启 + 熔断」处理，内核不参与业务重启策略。
5. 新增对外接口一律先写 `.api` 片段（`/system/api/<target>`），再实现对象与条目。

## 4 本轮实现清单（对应代码）

| 编号 | 内容 | 文件 |
| --- | --- | --- |
| I1 | 启动阶段机（阶段 3→6 推进、阶段事件、`/system/api/boot` 契约） | `boot.rs`（新增） |
| I2 | 模块加载器写实（ELF64 头/段校验、内置模块表、按需 VMX） | `module/mod.rs` |
| I3 | 服务子系统（管理器/加载器/容器/触发器 + `/object/service/mgr` + 契约） | `service/mod.rs`（新增） |
| I4 | 进程层补 PCB 状态机、init 启动组、服务进程登记 | `process/mod.rs` |
| I5 | 系统调用入口从占位 `'E'` 改为真实分发 | `user.rs` |
| I6 | 启动编排接入 `main.rs`，串口输出阶段证据 | `main.rs` |
| I7 | 契约文件 `/system/api/boot.api`、`service.api`、`kernel.api` | `system/api/` |

---

## §6 本轮落地状态（2026-09-10）

| 编号 | 内容 | 落点 | 状态 |
|---|---|---|---|
| I1 | 启动阶段机（3→5→6→7→8） | `src/kernel/boot.rs` | 已实现，串口验证 phase 3→5→6→7 |
| I2 | 内核扩展模块装载（ELF 准入 + 内置表 + VMX 条件） | `src/kernel/module/mod.rs` | 已实现，10 个内置模块装载，VMX 按 CPUID 跳过 |
| I3 | 服务管理子系统（管理器/加载器/容器/触发任务器语义） | `src/kernel/service/mod.rs` | 已实现，15 注册 / 12 自启运行 / 3 容器 + selftest PASS |
| I4 | 启动编排接入 | `src/kernel/main.rs` | 已实现，模块阶段前移到进程阶段之前 |
| I5 | int80 真实系统调用分发 | `src/kernel/user.rs` | 已实现，寄存器按 SysV 映射后 `call syscall_dispatch` |
| I6 | 运行期查询命令 | `src/kernel/shell.rs` | 已实现 `boot` / `svc` / `module` |
| I7 | 片段契约 | `system/api/{boot,service,kernel}.api` | 已写入，待接入 `api_parser` 加载列表 |

**边界（按用户口径）**：系统应用与图形界面本轮不做；用户态服务当前落在"对象 + 条目 + 状态机 + 打包容器 + 进程对象"层，真实 Ring3 服务二进制与调度执行体为下一步。

## §7 三项补齐状态

| 项 | 实现 | 验证 |
|---|---|---|
| `system/api/*.api` 接入 `api_parser` | `CONTRACTS` 扩到 7 项（4 JSON + 3 DSL 片段），DSL 走 `parse_dsl` → 建对象/条目 | 串口 `[api] loaded 7 contract(s), 7 object(s), 63 entry(s); dsl=3 json=4 failed=0` |
| 模块段映射 + 重定位 | `ModuleManager::elf_load`：节头表解析、ALLOC 节拷贝到堆映像、SHT_RELA 处理 `R_X86_64_64/PC32/PLT32/32`、按符号表取址；`load_module` 改走该路径 | 代码编译通过；仓库内暂无真实 .ko 样本，未做加载实测 |
| 真实 Ring3 服务执行体 | `switch_to_user` 改 naked（精确保存返回栈）、`run_user`、`user_demo` 执行 `int 0x80`（eax=99）、int80 入口置 `USER_EXIT_REQUESTED` 后回内核、用户页权限支持 1G/2M/4K 三级 | 开机路径不进入 ring3（保留 `ring3` 命令）。VBox 触发实测仍卡死，未达到可用验收，先不阻塞开机 |

## §8 三层物理拆分（已落地）

| 层 | 目录 | 内容 |
|---|---|---|
| 内核（微内核常驻） | `src/kernel/core/` | `memory mm object acl ipc syscall process scheduler user hw log driver boot console vga fb keyboard font* shell glue_layer api_parser sync` |
| 内核扩展模块 | `src/kernel/aux_modules/` | `module fs vfs net ui gfx vm linux_compat subsys`（netstack 为 Go 参考实现，不入 Rust 构建） |
| 服务 | `src/kernel/services/` | `service`（服务管理子系统）、`api`（契约桥接）、`user`（用户态服务程序登记） |

`main.rs` 用 `#[path]` 显式指向三层，crate 根不变，`crate::` 引用无需改动；`include_str!/include_bytes!` 已按新目录修正。

### 用户态服务程序登记（services/user）

`services/user/mod.rs` 登记 14 个服务程序的运行计划（名称 / 入口路径 / 栈大小），启动打印：

```
[svc-user] 14 user service program(s) registered
```

`spawn(name)` 目前返回“计划 + 未实现”（ring3 装载器待落地），不伪装为已启动。

串口实测（拆分后）：`[boot] phase 3 → [api] 7 契约 → [boot] phase 5 → [svc-user] 14 登记 → [svc] manager ready(15/12/3) → [boot] phase 6 → phase 7`。


## §9 规范对照纠偏（本轮，逐条对 boot.md / kernel.md / service.md / .api.md）

以 `specs/docs` 原文为唯一事实源，逐项比对后改写代码，偏差与处置如下。

| 项 | 规范要求 | 原实现 | 处置 |
|---|---|---|---|
| 契约头部 | `env = native` | `env = rust` | 三份 `.api` 直接从文档代码块逐字提取覆盖（843/1444/1257 字节） |
| 可写条目 | `<对象>: <条目> { <DLLO>!<符号> } <内部目录>` | 伪代码 `self.start(name)` | 改为文档原文的 `boot_conv.dllo!get_phase`、`service_conv.dllo!start/stop/restart/set_auto`、`kernel_conv.dllo!load_module/unload_module` |
| boot.api 条目 | `phase / hw_enum / state / get_phase`，事件 `boot_phase_changed(phase: str)` | 顺序 phase/state/hw_enum/get_phase，事件 `(phase: u8)` | 按原文重排、事件签名对齐 |
| 阶段编号 | 仅 3 微内核 / 4 内核基座 / 5 内核扩展 / 6 用户态主程序 | 额外 P_CMD=7 / P_READY=8，且从未进入 4 | `boot.rs` 只保留 3–6，新增 `P_BASE=4` 并实际推进；命令行与就绪不再占阶段号 |
| 阶段 4 内容 | 对象管理器+ACL+IPC 后批量建 PCI 硬件对象与全局基础对象 | PCI 只枚举打印不入对象；基础对象散落各子系统 | 新增 `boot::create_hw_objects()`（9 个对象，条目 state=idle/mmio/irq/vendor/device/class）与 `create_base_objects()`（service_mgr/vm/ipc/mq/ipc/event/proc/window/net/sock） |
| PCI 对象路径 | `/object/hw/pci/<DevID>` | `/object/pci/BB:DD.F` | `PciDevice::object_path` 改前缀 |
| 阶段顺序 | 阶段 3 枚举 PCIe；阶段 5 先装模块再挂根 FS 与 /system 虚拟节点 | VFS 在模块之前，PCI 在 VFS 之后 | `main.rs` 重排：PCI 枚举入阶段 3；vfs::init 移到模块加载之后；aux_modules 自身 init 归阶段 5 |
| 服务命名 | manager / loader / host / starter + daemons | service_mgr / service_loader / service_host / trigger_task | 服务表改为规范四件套 + 11 个 daemon，登记 15 项、3 容器；`update` 账号字段为 `update`，其余 `root` |
| 条目 ACL | 片段无显式读写标记 | 按大括号内代码含 set_/write 判定（DLLO 路径几乎不命中） | `infer_acl` 改为按条目名动作前缀判定，状态类默认只读 |

### 复测（VBox，verify/serial120.log）

```
[boot] phase 3 microkernel
[boot] base objects ready: service_mgr/vm/ipc/proc/window/net
[boot] pci hardware objects: 9
[boot] phase 4 kernel-base
[api] loaded 7 contract(s), 7 object(s), 63 entry(s); dsl=3 json=4 failed=0
[boot] kernel extensions loaded: 10
[boot] phase 5 kernel-ext
[svc] manager ready: registered=15 auto_started=12 running=12 containers=3
[boot] user-init up, services registered: 15
[boot] phase 6 user-init
[boot] boot sequence complete at phase 6: user services up, GUI/apps not built
```

ACL 复验（屏幕 `verify/h120a.png`）：`contract register acl read=false write=true`、`contract driver_name acl read=true write=false`、`acltest PASS`。

未实现且已如实标注：图形环境、系统应用；用户态服务仍为登记 + 容器 + 状态机，Ring3 执行体未打通。


## §10 用户态（ring3）打通：根因与实现

### 根因（已定位并修复）

`TaskStateSegment` 原用 `#[repr(C)]`：`_res0: u32` 之后接 `rsp0: u64`，Rust 自动插入 4 字节对齐填充，使 `rsp0` 落在偏移 0x08。
64 位 TSS 的真实布局是 `RSP0` 在 **0x04**（前面只有 4 字节保留），于是 CPU 读到的 `rsp0` / `ist1` 全是错位拼接的垃圾值。
结果：用户态执行 `int 0x80` 时 CPU 按坏的 `rsp0` 压中断帧 → 压栈即失败 → 连 #DF 都送不出去 → 静默三重故障（VBox 报 `VMENTRY/TRIPLE_FAULT`，RIP 正好停在 `int` 指令上）。

处置：改为 `#[repr(C, packed(4))]`，字段偏移与 SDM 一致（rsp0=0x04、ist1=0x24、iomap_base=0x66），并补了 IST1 专用异常栈给 #DF/#GP/#PF。

### 实现要点

| 项 | 做法 |
|---|---|
| 用户映像 | `#[repr(align(4096))]` 独立代码页 + 独立栈页，不再借用内核 `.text`/`.bss` |
| 用户程序 | 9 字节机器码 `mov eax,99 / int 0x80 / jmp $`，不依赖 Rust 代码生成 |
| 特权切换 | `switch_to_user` naked：保存内核 rsp 与返回桩，压 `SS/RSP/RFLAGS/CS/RIP` 后 `iretq` |
| 回内核 | `int 0x80` 入口按 SysV 重排参数调 `syscall_dispatch`；`USER_EXIT_REQUESTED` 置位时恢复 `KERNEL_RSP` 并跳回 |
| 证据 | `_int80_entry` 把打断时的 CS 存入 `USER_CS_SEEN`，`CS=0x1b`、RPL=3 即证明来自 ring3 |
| 门 | 0x80 用 0xEE（DPL=3 中断门，走 TSS.rsp0）；#DF/#GP/#PF 用 IST1 专用栈 |

### 实测（verify/serial121.log）

```
[boot] phase 3 microkernel
[boot] phase 4 kernel-base
[boot] phase 5 kernel-ext
[boot] phase 6 user-init
[user] ring3 ready (run `ring3` in shell to enter ring3)
[user] enter ring3: rip=0x6f6000 rsp=0x6f2ff0
[user] USER SYSCALL OK: syscall#99 handled in ring0, interrupted CS=0x1b (RPL=3)
[user] back to ring0 (ring3 exited via int 0x80)
```

`CS=0x1b` 的低两位为 3，说明确实是从 CPL3 触发的中断；返回后内核继续正常跑完启动流程并进 shell。
开机自测由 `main.rs` 的 `RING3_BOOT_DEMO` 控制（默认 true），shell 仍保留 `ring3` 命令可随时再进一次。

### 仍未做

- 服务仍是内核侧对象/状态/容器/登记，尚未把 `services/user` 的 14 个程序真正以 ring3 进程方式装载执行（下一个自然步骤：`spawn()` 复用本节的用户页 + iretq 通路）。
- 用户态尚无独立页表（当前复用内核页表并置 U/S），进程隔离要等 per-process PML4。

## 11. init（PID=1）与 15 个服务对象的 ring3 化（第五轮）

### 调用号分配（关键修正）
用户态新增的四个调用号最初占用 1/2/3/4，与既有对象调用 `CloseObject=1`、`ReadEntry=2`、`WriteEntry=3`、`CreateEntry=4` 直接冲突，导致 syscall 自检在 CreateEntry 与 WriteEntry 之间被执行成"拉起服务 + 打印空报告"。现全部后移至：

| 编号 | 语义 | 调用者 |
|---|---|---|
| 90 | bringup：按 auto_start 拉起启动组 | init |
| 91 | tick：执行第 arg1 个服务的服务体 | 服务桩 |
| 92 | report：打印服务状态总表 | init |
| 93 | yield（运行到退出模型下为空操作） | 预留 |
| 99 | exit：写 EXIT_CODE 并切回内核 | init / 服务桩 |

对象调用 0–6 保持原样，两者不再重叠。

### init 主程序
`user::run_init()` 用 `process::create_process("init", SystemCore)` 建 PID=1 的进程对象，状态置 Running，打印
`[init] PID=1 process object created, entering ring3`，随后执行 25 字节用户映像：
`bringup(90) -> report(92) -> xor edi,edi -> exit(99)`。串口实测 `[init] bringup request served: 12 service(s) started`、
`[init] ring3 init returned rc=0`。

### 服务进程
`svc_user::spawn_index(si)` 直接按服务索引取 `service::name_at(si)` 与服务桩映像 `user::service_image(si)`，不再经过
`services/user` 的程序名表（该表用的是 `service_loader/service_host/trigger_task/auth_svc` 等旧名，按名字查会 ENOENT，
正是 manager/loader/host/starter/auth 五个服务此前没有进程的原因）。每个桩为 23 字节：
`tick(91, edi=si) -> xor edi,edi -> exit(99)`，退出码恒为 0。

### 实测（serial122.log / h122a.png）
12 个 auto_start 服务逐个在 CPL3 执行服务体并正常退出：

- manager `svc_mgr_object=true total=15`
- loader `api_contracts=4`
- host `containers=3 host=host/core`
- starter `auto_start=12`
- devmgr `pci_devices=9`、netmgr `net_sock_object=true`、logsvc `log_level=info`
- timesync `now_ms=0`（TSC 未校准）、power `acpi_state=on`、audio `hda_bound=0`
- auth `accounts=root,update`、session `sessions=1 console`

`[syscall]` 自检恢复为 CreateObject/OpenObject/CreateEntry/WriteEntry/ReadEntry/CloseObject 六步，串口不再出现
`registered=0` 的空报告。VM 状态 `running`，无 panic。

### 仍与规范有差距（未做）
- 服务是"运行一次服务体即退出"，不是 service.md 的"常驻进程 + 每服务线程 + 容器内多服务"。
- 服务进程没有独立 PID 与页表，共用内核页表 + U/S 位，无地址空间隔离。
- `now_ms=0`：`hw::time::calibrate_tsc()` 未在启动路径调用。
- 图形环境、系统应用、桌面按用户要求本轮不做。
