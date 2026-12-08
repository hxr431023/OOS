# procmon.md 进程资源监视器规范（x86‑64）

> 前提：
> 1. **进程资源监视器**（procmon）对应 Windows 任务管理器 + 资源监视器：进程列表与操作 + CPU / 内存 / 磁盘 / 网络性能监控。
> 2. 系统组件，部署于 `/system/apps/procmon/`（`dirtree.md`）；按需启动，可常驻托盘。
> 3. 进程数据来自进程对象与 CPU / 内存 / IO / 网络统计对象，不直接读取内核私有结构。
> 4. 依赖：`process.md`、`cpu.md`、`memory.md`、`hwsched`、`storage.md`、`net.md`、`acl.md`、`ui.md`、`log.md`、`.api.md`。

## 1 定位与职责

1. **进程列表**：名称、PID、CPU、内存、磁盘 IO、网络、线程数、状态、所属用户；
2. **进程操作**：结束进程、启动应用、查看进程详情（模块 / 句柄）；
3. **性能监控**：CPU / 内存 / 磁盘 / 网络实时曲线（类 Windows 资源监视器）；
4. **资源监视**：句柄、线程、模块占用（类资源监视器）；
5. **高占用标记与告警**。
6. **服务查询**：服务可查询自身的资源占用与任务状态，经 ACL 允许时也可查询其他服务的表层统计；只读，不提供写操作。

## 2 数据来源

1. `process.md`：进程对象、状态、生命周期事件；
2. `cpu.md` 与 `hwsched`：CPU 占用、调度统计；
3. `memory.md`：内存占用、配额、压力；
4. `storage.md`：磁盘 IO；
5. `net.md`：网络吞吐与连接。

## 3 进程视图对象条目

进程视图以**只读快照对象** `/object/procmon/<pid>` 承载，条目：

1. `pid`：只读，进程标识。
2. `name`：只读，进程名 / 可执行路径。
3. `cpu`：只读，CPU 占用（百分比）。
4. `mem`：只读，内存占用（字节 / 占比）。
5. `io`：只读，磁盘读写累计与速率。
6. `net`：只读，网络吞吐。
7. `threads`：只读，线程数。
8. `state`：只读，状态（running / sleeping / stopped）。
9. `user`：只读，所属用户 / 会话。
10. `service`：只读，所属服务名（进程类型为服务时非空）。
11. `tasks`：只读，任务 / 线程列表（TID、状态、CPU 时间、所属服务），服务查询任务用。

## 4 核心操作流程

1. **启动**：拉取进程快照 → 周期刷新（间隔可配置，默认 1 秒）。
2. **结束进程**：ACL 校验 → 发送终止信号（`process.md`）→ 关键系统进程拒绝并提示。
3. **启动应用**：经应用启动器（`userland/app_launcher`）拉起。
4. **查看详情**：按 PID 展开模块 / 句柄 / 线程。
5. **导出**：进程列表可导出 / 复制。
6. **服务查询**：服务打开 `/object/procmon/<pid>` 读 `cpu`/`mem`/`io`/`tasks` 等只读条目，得到自身资源与任务状态；查询其他服务需 ACL 放行，返回的仍是表层统计。

## 5 与各子系统对接

1. **process.md**：进程对象、状态、终止信号；监控事件订阅。
2. **cpu.md / hwsched**：CPU 占用与负载采样。
3. **memory.md**：内存占用、配额、压力。
4. **storage.md**：磁盘 IO 统计。
5. **net.md**：网络吞吐与连接统计。
6. **acl.md**：结束进程 / 查看系统进程受 ACL 管控。
7. **ui.md**：窗口、图标、实时曲线绘制。
8. **log.md**：结束进程、异常高占用写入审计。
9. **boot.md**：非启动必需组件，登录后按需启动。
10. **sandbox.md**：监视器只提供表层统计，不得扩展为跨进程内存读取通道；查询他人进程仍受 ACL 管控。
11. **components.md**：服务与程序查询资源、任务统一走本对象；内核模块不参与查询，内核只提供统计对象（`cpu.md` / `memory.md`）。

## 6 设计取舍

1. 只读监控优先：采样周期可配（默认 1 秒），避免监控自身成为负载。
2. 结束进程必须 ACL 校验；内核关键进程（PID 1 等）拒绝结束。
3. 数据统一来自对象条目与统计接口，不直接访问内核私有结构，符合 `.api.md` 隔离约束。
4. 不内置 GPU 监控（留待 `ui.md` / 显卡服务扩展）。

## 7 进程资源监视器 `.api` 契约文件（procmon.api 全文）

```text
# procmon.api 进程资源监视器对外接口契约
# API版本标识，主版本不兼容变更+1，次版本新增能力+1
version = 1.0
# 绑定目标子系统标识
target = procmon
env = native
exec = /system/apps/procmon/procmon_app
internal_loc = map + symbol + register
# 最低兼容系统内核版本
min_os_version = 1.0
# 全局默认ACL权限标签，单接口可单独覆写
global_acl = user_foreground
# 全局默认调用限流规则
global_limit = 100次/秒

# ---- 申请对外对象：object <对象目录> <对象名称>，空格分隔 ----
object /system/api/procmon procmon

# ---- 只读条目：无转换逻辑使用空大括号 {}，直接透传内部数据 ----
procmon: proc_list { } /internal/procmon/list
procmon: proc_detail { } /internal/procmon/detail
procmon: cpu_usage { } /internal/procmon/cpu
procmon: mem_usage { } /internal/procmon/mem
procmon: io_stats { } /internal/procmon/io
procmon: net_stats { } /internal/procmon/net

# ---- 可写控制条目：转换 DLLO 实现进程操作 ----
procmon: kill_process { /system/userland/runtime_libs/api/procmon_conv.dllo!kill_process } /internal/procmon/kill
procmon: start_app { /system/userland/runtime_libs/api/procmon_conv.dllo!start_app } /internal/procmon/start
procmon: set_interval { /system/userland/runtime_libs/api/procmon_conv.dllo!set_interval } /internal/procmon/interval

# ---- 对外可监听标准事件（支持程序自动化感知） ----
EVENT:
    proc_started(pid: u64, name: str) ｜ /internal/event/proc_started
    proc_exited(pid: u64, code: i32) ｜ /internal/event/proc_exited
    high_usage_alert(pid: u64, kind: str) ｜ /internal/event/high_usage

# ---- 单接口独立限流规则（覆写全局限流） ----
LIMIT_OVERRIDE:
    kill_process: 10次/秒

# ---- 单接口独立ACL权限覆写（优先级高于global_acl） ----
ACL_OVERRIDE:
    kill_process: user_foreground
```

契约要点：

1. 只读条目透传进程列表、详情与性能统计；写条目为结束进程 / 启动应用 / 采样间隔设置。
2. 结束进程独立限流 10 次/秒；关键系统进程拒绝执行（`process.md` ACL）。
3. 进程启停、高占用事件供托盘与告警提示（`ui.md`、`log.md`）。
4. 采样数据只读，不暴露句柄内容，符合 `.api.md` 隔离约束。
## 8 状态存储、报告与资源包

### 8.1 目录布局

```text
/system/apps/procmon/
├─ procmon_app/     主程序
├─ memory/          内存状态快照（*.cres）
├─ cpu/             CPU 状态快照（*.cres）
├─ reports/         监控报告（*.rpt）
├─ resources/       资源包（monitor.cres）
└─ config/          采样周期、告警阈值
```

### 8.2 memory/ 与 cpu/

1. `memory/` 保存内存监控快照与休眠前后摘要：采样时间、总量/可用/已用、进程内存排行、交换与压缩占用；文件命名 `mem-<YYYYMMDD-HHMMSS>.cres`，容器格式见 8.4。
2. `cpu/` 保存 CPU 状态快照：总占用、每核/每簇占用、频率、调度队列长度、热区与降频记录；文件命名 `cpu-<YYYYMMDD-HHMMSS>.cres`，容器格式见 8.4。
3. 两者只保存**监控采样与摘要**，不保存完整内存镜像；完整休眠镜像仍由 `power.md` 写入 `/system/suspend/data`，避免重复占用磁盘。
4. 休眠/待机前由 procmon 采集一次基线快照，唤醒后再采集一次，用于对比与报告。

### 8.3 reports/ 与 .rpt

1. 报告由 procmon 生成，存放 `/system/apps/procmon/reports/`。
2. 后缀 **`.rpt`**（report 的标准缩写）；UTF-8 文本，结构为：头部（生成时间、采样区间、系统版本、主机名）→ 指标表（CPU / 内存 / 磁盘 / 网络）→ 进程排行 → 异常项与结论。
3. 报告只追加、不改写；归档文件只读，保留数量与周期由 `config` 决定。
4. 报告生成属于只读采样，不修改进程状态；结束进程等操作仍按 `procmon.api` ACL 校验。

### 8.4 .cres 通用压缩资源容器

1. **`.cres`**（compressed resource，压缩资源容器）是**系统级统一容器**，不属于 procmon 独占；内核快照、内存 / CPU 状态快照、崩溃转储、资源包，以及后续其他需要快速解压的只读数据集合，一律使用该后缀。
2. **压缩算法固定为 Zstandard**（RFC 8878），压缩级别 **3**，按 **1 MiB 独立帧**切分：各帧可并行解压，单帧损坏不影响其余帧，支持从任意帧起点定位读取。
3. 仅当内容本身已是压缩数据（如 PNG、视频帧）时，该帧改用 **STORED** 模式原样存放，避免二次压缩——既不再省空间，又白耗 CPU。解码端必须同时支持 Zstandard 与 STORED 两种帧。
4. **选型理由**：级别 3 是 zstd 的默认平衡点——压缩比略优于 `gzip -9`，解压吞吐在 GB/s 量级，远快于 `xz` / LZMA；相对 LZ4 则压缩比明显更高，额外解压开销很小，是"体积最小"和"速度最快"之间最实用的折中。
5. 容器只读，更新时整体替换，不允许运行期修改包内文件。
6. 容器内**必须**包含 `manifest.txt` 作为备注与识别文件：包名、版本、用途、类型（快照 / 转储 / 资源包）、文件清单、校验值；系统据此识别容器类型与完整性。
7. 其余内容按 `manifest.txt` 清单存放；缺 manifest 或校验失败视为无效容器，拒绝加载。
8. procmon 自身的资源包固定命名 `monitor.cres`，存放 `resources/`，用于秒级加载图标、报告模板、阈值预设、列布局。
9. procmon 的 `memory/`、`cpu/` 快照同样按该容器落盘，即 `mem-<YYYYMMDD-HHMMSS>.cres`、`cpu-<YYYYMMDD-HHMMSS>.cres`。