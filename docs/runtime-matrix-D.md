# LiveMaker 原版运行时还原矩阵（D）

**目标**：还原 LiveMaker 原版引擎的运行行为，使同一版本 LiveMaker 制作的游戏能自然运行；**不是**给每款游戏加适配。

本文件是长期工作的“地图”：每一行都有证据级别、现状、缺口和工作项编号。AI 接手时先读第 0、1 节，再按工作项推进，改完更新对应行。

> 与函数矩阵 C 的关系：C 只覆盖“表达式函数返回值是否与 CrySirror 一致”。它不能证明帧顺序、等待、事件、对象生命周期与原版一致，也不能证明与原版一致（CrySirror 本身只是 D 级证据）。

## 0. 证据级别与记录规则

| 级别 | 来源 | 用途 |
|---|---|---|
| A | 原版解释器反汇编/类/函数分析。CrySirror 源码里带 `0x1xxxxx` 地址的注释即是转述（vm.rs 共约 73 处，针对 102 Processing 的 `102.exe`） | 确定语义，优先级最高 |
| B | 原版游戏在 PC 上的实际运行观察、真实脚本语料中的明确模式 | 验证真实结果 |
| C | 官方手册、官方示例工程、pylivemaker 的格式研究 | 公开定义 |
| D | CrySirror 源码行为（无地址依据）及与它的差分 | 参考实现、交叉验证 |
| E | 由脚本推断 | 待验证，不得当作结论 |

规则：1）每次改 VM 行为，在对应行写明证据级别和来源（文件:行号 或 地址）；2）D/E 级结论不得写成“已还原”；3）不加任何以游戏名/文件名/页号为条件的分支（游戏特例只允许出现在测试输入轨迹里）；4）每个改动要有可重放的 trace 测试（见 W-01）。

## 1. 引擎分层（要还原的对象）

| 层 | 内容 | 现状 |
|---|---|---|
| 1 数据层 | LPB/LSB/TpWord、变量、资源引用、流程图 | ✅ 解析完整 |
| 2 指令解释层 | 64 命令、171 函数、调用栈、局部/系统变量 | 命令见第 3 节；函数见矩阵 C |
| 3 对象与事件层 | 组件生命周期、每帧更新、事件队列、Wait/StopEvent、动画 | 🟡 只有计时器与菜单型 Wait；无通用每帧更新、无鼠标事件、PropMotion 为立即写 |
| 4 引擎服务层 | 坐标、合成、排版、转场、音频、视频、时间 | JS/宿主侧，本次快照未审查（❓） |
| 5 原生宿主层 | 窗口、输入、IME、对话框、文件 | 宿主协议已有（SaveScreen/FileDialog 等请求） |

## 2. 主循环对照（最重要的一张表）

| 阶段 | CrySirror `Machine::step`（vm.rs:1404 / run:2078） | 你的 `step()`（vm_project.rs:3099） | 状态 | 工作项 |
|---|---|---|---|---|
| 时间 | `step(now,input,budget)`：dt=now−上次；首帧记录 start | `advance_time(dt)` 虚拟时钟 | ✅ 基础已有 | - |
| 组件更新 | 每帧 `update_components()` | `advance_time()` 推进 PropMotion、Timer、Cinema 时间线、量表动画；Fire/Particle/Wave/Mes 逐字仍无 | 🟡 | W-02 W-06 W-10 |
| 鼠标事件 | 每帧 `mouse_events()`（hover/capture、命中测试，生成事件入队） | VM 内无；点击在 JS/wasm_api 层合成 | 🔴 | W-05 |
| 事件派发 | `dispatch_event()`：顶帧有 Wait 时仅当 `!stop` 才允许；否则仅当栈内无事件帧；每次只压入 1 个事件帧，`@Sender` 设为发送者；发送者已被释放仍执行 | `dispatch_due_timer`（仅 timer）+ `emit_event` + `resume_waits/sender_restore/scrap_on_return` 三个恢复栈 | 🟡 机制类似但只覆盖 timer | W-05 |
| 挂起的 Wait/Flip/Text/Time | `Pending` 四种，`tick_pending()`：Wait 每个 VM tick 重算 Calc；Flip 按 dt 计时并在完成时切屏；Text 等播放完；Time 等到 until | `PendingWait` + `PendingFlip`；Wait/Flip 可被事件回调暂挂并在返回后恢复 | 🟡 | W-03/W-04 已实现状态机，待 Termux 编译及真实轨迹验收；Text/Time 仍缺 | W-03 W-04 W-07 |
| 空栈 | 栈空但仍有对象 → 返回 `Yield::Frame`（章已返回但回调仍需更新/输入）；否则 Halt | 当前页无指令即 `Halted`；`wasm_api` 对 Halted/HaltedByExit 结束运行 | ❓ 若有“章返回后靠回调运行”的游戏会被判结束，需用语料验证 | W-05 |
| 退出 | `closing`：Terminate/关闭窗口 → 清栈清事件 → 运行 exit 页 → Halt | 已实现，见第 12、15 节 | 🟡 | W-08 |
| 预算 | 每帧最多 budget 条命令，耗尽 `Yield::Budget`；`mute` 命令跳过 | `run_steps(max_steps)` | ✅ 近似 | - |
| 宿主挂起 | `AwaitHost` 错误→日志回放（journal）后重试，同一命令不重复副作用 | `pending_save_screen/file_dialog` 请求 + Calc 恢复 | ✅ 已有（单测覆盖） | - |

## 3. 64 个命令 × 行为矩阵

状态：✅ 已实现并有依据 · 🟡 部分 · ⬜ 静默空操作 · 🔴 阻塞/缺失 · ❓ 未审查。统计：✅ 21，❓ 1，⬜ 12，🔴 1，🟡 29。

| ID | 命令 | CrySirror 行为与原版依据 | 你的实现 | 状态 | 缺口 / 时间·等待·事件维度 | 证据 | 工作项 |
|---|---|---|---|---|---|---|---|
| 0x00 | If | vm.rs:2253 链式分支，按缩进跳过假分支体（pylivemaker graph.py） | execute_if_chain | ✅ |  | C | - |
| 0x01 | Elseif | vm.rs:2258 end_of_chain | execute_skip_chain | ✅ |  | C | - |
| 0x02 | Else | vm.rs:2258 | execute_skip_chain | ✅ |  | C | - |
| 0x03 | Label | vm.rs:2244 空操作 | 顺序前进 | ✅ |  | C | - |
| 0x04 | Jump | vm.rs:2259 goto | execute_jump（常量快速路径+通用求值） | ✅ |  | C | - |
| 0x05 | Call | vm.rs:2264，原版 0x197EE0：参数成为 @ParamStr，结果写回 | execute_call + 调用帧/局部变量 | ✅ | 事件回调帧与 Call 帧共用栈，需 W-05 核对 event 标志 | A | W-05 |
| 0x06 | Exit | vm.rs:2276，原版 0x198144 | execute_exit | ✅ |  | A | - |
| 0x07 | Wait | `vm.rs:2282`；原版 `TComWait` begin/tick `0x1983D0/0x198428`，StopEvent `0x19849C`；每个 tick 重算 Calc，正 Time 跳过首 tick 后按 dt 倒计时 | `PendingWait` 保存 Calc/remaining/skip/last_tick/StopEvent；每个 VM tick 重算 Calc；Time=0 无限等 Calc | 🟡* | 已补非菜单 Calc、首 tick、零/负时间、StopEvent Timer 门控；**begin 后同一次 run 循环内立即 tick 一次**（`tick_pending_wait`，CrySirror `vm.rs:2109-2118/2158`），Calc 开始即为假的 Wait 不产生 Waiting；直接宿主事件在 StopEvent 时明确报错，统一排队仍属 W-05；待 Termux 编译/全量回归 | A（CrySirror `vm.rs` 地址注释转述） | W-03 |
| 0x08 | BoxNew | vm.rs:2295 create()，默认 ALPHA 255（0x198A04） | execute_component_creation：注册对象+属性 | 🟡 | 无组件更新/绘制模型 | A | W-06 |
| 0x09 | ImgNew | 同上；ORIGWIDTH/HEIGHT×zoom 至少 1（0x131B80/0x131C1C） | 同上 | 🟡 | 缩放/旋转整数视图需核对（见 0x11/0x12） | A | W-06 |
| 0x0A | MesNew | 同上；文字逐字显示循环 0x15E958 | 同上 | 🟡 | 无排版/逐字播放 | A | W-07 |
| 0x0B | Timer | 同上；Timer 事件进事件队列 | execute_component_creation + 虚拟时钟调度（schedule_timers） | ✅ | 已有测试：周期/暂停/auto-scrap；事件队列仅覆盖 timer | B | W-05 |
| 0x0C | Movie | 同上 | 注册对象 | 🟡 | 无播放状态机（Platform::movie） | D | W-11 |
| 0x0D | Flip | `vm.rs:2375/3262`；begin `0x19B124`、对象迁移 `0x19AFF0`、finish `0x19B638`；wipe 0..0x26、Time≥1；Delete 递归释放 outgoing roots，SaveCabinet 除外 | `PendingFlip`；Act/Targets 迁移根对象，虚拟时间推进，完成后切 primary，Delete 保留 cabinet；动态 PR_PARENT 反映当前 primary/back | 🟡* | 已有状态/时间/回调挂起及快照；wipe 像素不做（W-10）；Param/Reverse/Source 只保留，渲染未消费；待 Termux 编译和真实场景验证 | A（CrySirror `vm.rs` 地址注释转述） | W-04 |
| 0x0E | Calc | vm.rs:2248 | execute_calc | ✅ |  | C | - |
| 0x0F | VarNew | vm.rs:2288，原版 0x187184（变量先于脚本创建） | execute_var_new | ✅ | Scope 生命周期是推断 | A | - |
| 0x10 | VarDel | vm.rs:2289 | execute_var_del | ✅ |  | C | - |
| 0x11 | GetProp | vm.rs:2302；ZOOMX/Y=round(FLOATZOOM·256)（0x12A7A8/0x12A7F0）、ANGLE=round(·255/2π)（0x12AA10） | execute_get_prop | 🟡 | 整数/浮点属性视图是否一致待核对 | A | W-06 |
| 0x12 | SetProp | vm.rs:2296，canonical() 同上 | execute_set_prop | 🟡 | 同上；属性“立即生效还是下一帧”未建模 | A | W-06 |
| 0x13 | ObjDel | vm.rs:2319 | execute_object_delete | ✅ | 子对象/事件残留需 W-06 验证 | D | W-06 |
| 0x14 | TextIns | vm.rs:2329 + mes_layout.rs；Pending::Text（逐字播放/分页，playing 或 page+1<pages 时等待） | execute_text_ins：写文本日志、收集事件/换行/变量节点 | 🟡 | 无逐字播放、分页、点击推进、播放结束事件、等待 | A | W-07 |
| 0x15 | MovieStop | vm.rs:2334（target,time,wait,stop） | 空操作 | ⬜ |  | D | W-11 |
| 0x16 | ClrHist | vm.rs:2415 | 空操作 | ⬜ | 历史记录模型缺失 | D | W-09 |
| 0x17 | Cinema | vm.rs create；LiveCinema（lcm.rs） | 注册对象 | 🟡 | LCM 播放器缺失（GetCinemaProp/SetCinemaProp 返回 HostFunctionRequired） | A | W-10 |
| 0x18 | Caption | create | 注册对象 | 🟡 |  | D | W-06 |
| 0x19 | Menu | create；菜单项 | 注册对象 + 菜单型 Wait 复查 | 🟡 | 菜单选择→事件→回调链路在宿主侧 | D | W-05 |
| 0x1A | MenuClose | vm.rs:2309 | 空操作 | ⬜ |  | D | W-06 |
| 0x1B | Comment | vm.rs:2244 | 顺序前进 | ✅ |  | C | - |
| 0x1C | TextClr | vm.rs:2323 | 空操作（仅 scene log） | ⬜ |  | D | W-07 |
| 0x1D | CallHist | vm.rs:2388（target,index,count,cut_break,format） | 阻塞（block） | 🔴 | 需要历史 UI 模型 | D | W-09 |
| 0x1E | Button | create | 注册对象 | 🟡 | 命中测试/按下状态/点击事件在 JS 层（wasm_api），VM 侧无 mouse_events | D | W-05 |
| 0x1F | While | vm.rs:2356（图表证据：While end=136 … WhileLoop start=128） | execute_while | ✅ |  | B | - |
| 0x20 | WhileInit | vm.rs:2350 | execute_while_init | ✅ |  | B | - |
| 0x21 | WhileLoop | vm.rs:2361 | execute_while_loop | ✅ |  | B | - |
| 0x22 | Break | vm.rs:2365 | execute_break_continue | ✅ |  | B | - |
| 0x23 | Continue | vm.rs:2370 | execute_break_continue | ✅ |  | B | - |
| 0x24 | ParticleNew | create；TLiveParticle 0x133708 发射/移动（暂停时不动）；逐粒子 TLiveMotion（0x133338）CrySirror 也未绘制 | 注册对象 | 🟡 |  | A | W-10 |
| 0x25 | FireNew | create；TLiveFire 0x1314B8：缓冲尺寸变化重建，每 40ms 步进 | 注册对象（vm_project 内有 fire 相关代码，需核对） | ❓ |  | A | W-10 |
| 0x26 | GameSave | vm.rs:2416；native_save.rs | execute_game_save（自有格式，页/标签/运行变量） | 🟡 | CrySirror 自己也未采用原生 GAMESAVEDATA（SATD） | D | W-09 |
| 0x27 | GameLoad | vm.rs:2421 | execute_game_load | 🟡 | 同上 | D | W-09 |
| 0x28 | PcReset | vm.rs:2428，TComPCReset.Execute 0x19d944；AllClear 丢弃所有返回栈 | 空操作 | ⬜ | 调用栈重置语义缺失 | A | W-08 |
| 0x29 | Reset | vm.rs:2449 | 空操作 | ⬜ |  | A | W-08 |
| 0x2A | Sound | create | 注册对象 | 🟡 | 音频播放位置/结束（Platform::sound_*） | D | W-11 |
| 0x2B | EditNew | create | 注册对象 | 🟡 | IME/输入框在宿主 | D | W-06 |
| 0x2C | MemoNew | create | 注册对象 | 🟡 |  | D | W-06 |
| 0x2D | Terminate | vm.rs:2406；0x19DBA8；退出章 0x1964B8→0x195054 | `execute_terminate`，见第 12、15 节 | 🟡 | 退出后 status 变量持久化未核对 | A | W-08 |
| 0x2E | DoEvent | vm.rs:2315 | 空操作（wasm_api 有 2 处提及） | ⬜ | “让事件运行”语义需核对 | D | W-05 |
| 0x2F | ClrRead | vm.rs:2425；已读追踪 0x136d44/0x137fxx | 空操作 | ⬜ | 已读标记模型缺失 | A | W-09 |
| 0x30 | MapImgNew | create | 注册对象 | 🟡 |  | D | W-06 |
| 0x31 | WaveNew | create；TLiveWave 0x132184：未暂停时相位逐帧减 1 | 注册对象 | 🟡 |  | A | W-10 |
| 0x32 | TileNew | create；tile.rs；位置 0x12EC10 | 注册对象 | 🟡 |  | A | W-06 |
| 0x33 | SliderNew | create；range_control.rs | 注册对象 | 🟡 |  | D | W-06 |
| 0x34 | ScrollbarNew | create；range_control.rs | 注册对象 | 🟡 |  | D | W-06 |
| 0x35 | GaugeNew | create；gauge.rs | 注册对象 | 🟡 |  | D | W-10 |
| 0x36 | CgCaption | create；cgcaption.rs | 注册对象 | 🟡 |  | D | W-10 |
| 0x37 | MediaPlay | vm.rs:2330 | 空操作 | ⬜ |  | D | W-11 |
| 0x38 | PrevMenuNew | create | 注册对象 | 🟡 |  | D | W-06 |
| 0x39 | PropMotion | vm.rs:3361：Motion{prop,from,to,time,elapsed,kind}；time==0 且未暂停→立即写；否则生成 PropMotion 对象（PLAYING/PAUSED）按 dt 推进，完成时移除 | execute_prop_motion + `motion_tasks`：按虚拟时间 advance_time 推进，MoveType 0/1/2 缓动，同名任务碰撞，暂停，对象被删则结束，名字可被 Exists 查询（vm_project.rs:2442-2604、968-1070；注意 step() 里“直接写终值”的注释已过时） | 🟡 | 与 CrySirror 的差异：①取整：CS 每帧 round(from+Δ·e)，你按“起点+trunc(Δ·e)”；②time==0 且 paused：CS 生成暂停的运动，你直接 SetProp；③同名碰撞：CS make_room 删除旧运动对象，你让旧任务立即提交终值（代码标注为“推断”）；④缓动类型 1/2 双方都标注“推断”，缺原版证据；⑤CS 用 canonical() 写整数/浮点属性视图 | A→E | W-02 |
| 0x3A | FormatHist | vm.rs:2382 | 空操作 | ⬜ |  | D | W-09 |
| 0x3B | SaveCabinet | vm.rs:3329，0x19C098：按需创建 cabinet，匹配当前 back screen 根对象移入 | `execute_cabinet` + `ctx.back_screen()`；cabinet 固定挂在 Screen(0) | 🟡* | 已与 primary/back 屏模型联动；Flip 后 back=primary^1；待 Termux 编译及真实场景验证 | A（CrySirror 地址注释 + 本地状态模型） | W-04 |
| 0x3C | LoadCabinet | vm.rs:3345，0x19C268：匹配 cabinet 直接子对象回到当前 back screen | `execute_cabinet` + `ctx.back_screen()`；只迁移 cabinet 的直接子对象 | 🟡* | 已与 primary/back 屏模型联动；待 Termux 编译及真实场景验证 | A（CrySirror 地址注释 + 本地状态模型） | W-04 |
| 0x3D | IfDef | vm.rs:2247，基类 Execute 0x1933d0 只加 PC | 顺序前进 | ✅ |  | A | - |
| 0x3E | IfNDef | 同上 | 顺序前进 | ✅ |  | A | - |
| 0x3F | EndIf | 同上 | 顺序前进 | ✅ |  | A | - |

## 4. 等待状态矩阵（原版 TComWait 等）

| 等待类型 | 结束条件（CrySirror） | 原版依据 | 期间是否允许事件 | 你的实现 | 工作项 |
|---|---|---|---|---|---|
| Wait(Calc, Time, StopEvent) | Calc 每 tick 为假即结束；有正 Time：先跳过 1 个 tick，再按 tick 间 dt 倒计时；Time=0 无限等 Calc | 0x1983D0 begin / 0x198428 tick / 0x19849C StopEvent | StopEvent=true 阻止事件派发；到期 Timer 留在队列；直接宿主 emit_event 返回明确错误（待 W-05 统一事件队列） | 已改为所有 Calc 每 tick 重算；正 Time 跳首 tick；0/负值按 0；Wait 可在事件回调期间挂起恢复 | W-03（待 Termux 验收） |
| Flip | `elapsed >= time` 结束；incoming screen 成为 primary；Delete 清 outgoing root（cabinet 除外） | 0x19B124 / 0x19AFF0 / 0x19B638 | 由 StopEvent 决定；StopEvent=false 时 Timer/宿主回调可运行，Flip 暂挂但继续计时 | 已实现 PendingFlip、屏幕树迁移/切换、Delete/cabinet 保留、快照恢复；wipe 像素未实现 | W-04（待 Termux 验收） |
| TextIns(wait) | 目标 Mes 不再 playing 且无后续页 | 0x15E958 逐字循环 | 由 stop 决定 | 无 | W-07 |
| MovieStop(wait) / 定时 | `now >= until` | — | 由 stop 决定 | 无 | W-11 |

## 5. 事件系统矩阵

| 项 | 原版/CrySirror 语义 | 你的实现 | 工作项 |
|---|---|---|---|
| 事件入队 | 组件事件（Mes 播放结束、Timer、按钮、Idle…）生成 `Event{sender,handler,params}` 入队 | 仅 timer_fire_queue；其余由宿主 `emit_event` 注入 | W-05 |
| 派发条件 | 顶帧 Wait 且 stop=false，或栈内没有事件帧 | `dispatch_due_timer(gated)` | W-05 |
| 事件帧 | `push_frame(..., event=true)`，`@Sender`=发送者，返回后恢复 | `sender_restore` 栈 | ✅ 已有，需配事件队列 |
| 一次性对象 | auto-scrap：回调返回后释放 | `scrap_on_return` | ✅ |
| Idle 事件 | 每帧再生，未送达的不堆积（drop_stale_idle） | 无 | W-05 |
| 关闭 | closing 流程 | 无 | W-08 |

## 6. 组件生命周期矩阵（按每帧更新行为）

| 组件 | 每帧更新（CrySirror，原版地址） | 你的状态 | 工作项 |
|---|---|---|---|
| 通用 | 创建默认值（ALPHA 255，0x198A04）；属性规范化（zoom/angle 视图）；父子屏幕位置（0x12AB9C/0x12EC10/0x17451C）；PARENT 解析（0x178820）；命中矩形（0x1729B0） | 注册+属性；父子位置/命中在 JS 层（❓） | W-06 |
| PropMotion | 见 0x39 | 任务模型已有，需核对差异 | W-02 |
| Fire | 缓冲尺寸变化重建，每 40ms 步进（0x1314B8） | ❓ | W-10 |
| Particle | 发射+移动，暂停时不动（0x133708） | 无 | W-10 |
| Wave | 未暂停时相位每帧 −1（0x132184） | 无 | W-10 |
| Mes | 逐字显示循环（0x15E958）、分页、点击推进 | 文本日志 | W-07 |
| Timer | 到期入事件队列 | ✅ | W-05 |
| Flip 转场 | 39 种 wipe（工厂 0x165450） | VM 只保留 wipe/time/reverse/params/source 状态；无像素绘制 | W-10 |

## 7. 工作项（按优先级）

每个工作项的验收都以“同输入轨迹下 trace 一致”为准。

| 编号 | 优先级 | 内容 | 依赖 | 验收 |
|---|---|---|---|---|
| W-01 | P0 | **可重放 Trace**：统一 JSON Lines（帧号、虚拟时间、PC、调用栈深度、pending 类型、事件队列、对象摘要、变量哈希）；输入轨迹文件（时间+鼠标/键盘/选择）；同一输入重放两次逐行一致 | 无 | 两次重放一致；CrySirror 参考轨迹可对比（见 W-12） |
| W-02 | P0 | **PropMotion 对齐核对**（任务模型已有）：取整方式、time==0 且 paused、同名碰撞策略、MoveType 1/2 的原版证据（TLivePropMotion 反汇编，W-16）、完成通知；把推断项标 E 并找 A/B 级依据 | W-01 W-16 | 中间帧与完成时机的单测；真实语料 417 处不回归 |
| W-03 | P0 | **Wait 全语义**：每个 VM tick 重算 Calc、正 Time 跳过首 tick、StopEvent 控制事件放行 | W-01 | 新增非菜单 Calc/Time=0/负值/首 tick/Timer 队列/begin 立即 tick 测试；容器内全量 `cargo test --release`：463 通过 / 0 失败 |
| W-04 | P0 | **Flip 与 primary/back 屏**：Pending::Flip、finish_flip（来屏变 primary、Delete 释放非 cabinet）、cabinet 语义；先做时间/状态，不做像素 | W-01 W-03 | Act0/Act1、时长/零 wipe、Delete/cabinet、StopEvent 与回调期间继续计时测试；待 Termux 全量回归 |
| W-05 | P1 | **统一事件队列 + mouse_events + 空栈 Frame 保活 + DoEvent**：把 timer 之外的事件源纳入同一队列；命中测试放 VM 侧可测 | W-01 W-03 | 派发条件表（第 5 节）逐条单测 |
| W-06 | P1 | **对象生命周期**：创建默认值、属性规范化、立即/下一帧生效、父子删除、残留事件清理 | W-01 | 属性视图往返测试；ObjDel 后无残留回调 |
| W-07 | P1 | **TextIns/Mes 播放**：逐字、分页、点击推进、播放结束事件、Pending::Text | W-05 | 文本节点→播放轨迹测试 |
| W-08 | P1 | **Terminate/closing/exit 页、PcReset/Reset** | W-03 | exit 页被运行后 Halt |
| W-09 | P2 | **历史/已读/存档**：ClrHist/CallHist/FormatHist/ClrRead、GameSave 原生格式评估 | W-01 | 历史 API 测试 |
| W-10 | P2 | **Fire/Particle/Wave/Gauge/CgCaption/Cinema(LCM)/wipe 像素** | W-02 | 分项视觉对照 |
| W-11 | P2 | **音视频状态机**（Sound/Movie/MediaPlay/MovieStop） | W-03 | 播放位置/结束事件 |
| W-12 | P0 调研 | **CrySirror 作参考轨迹源**：把 `crysirror-livemaker` 的 `Machine` 用桩 `Platform` 编成无头参考（需桩掉 `crysirror_core::service::WallpaperPlacement` 等少数类型），在同一 LSB+同一输入轨迹下输出 trace，与你的 VM 对比。注意它是 D 级证据 | W-01 | 同一章前 N 帧 trace 逐行对比 |
| W-13 | P1 | **自动场景探索器**：从 VM 状态（当前等待类型、可见对象及命中框、菜单项、输入框、事件处理器）自动产生操作；状态去重+深度上限；通用，不含游戏专用逻辑 | W-01 W-05 | 在语料中能走通标题→新游戏→首个选择支 |
| W-14 | P1 | **控制流图工具**：从全部 LSB 自动生成页面/Call/Jump/Label/If/菜单回调图，输出“未覆盖命令×组件”的清单 | 无 | 生成图并标出尚未执行过的节点 |
| W-15 | P2 | **代表性游戏回归集**：文字冒险/地图移动/多分支/复杂 UI/动画转场/存档读档/特殊控件各 1–2 款，保存输入轨迹和参考 trace | W-01 W-12 | 长期回归 |
| W-16 | 调研 | **原版解释器逆向笔记**：沿 `TCommand` 派生类、`createTcomFromType`、`TLiveParser`、`TComTextIns`、`TpWd` 补齐 A 级证据；官方 LiveMaker 1/2/3 程序和示例工程做基准 | 无 | 每个结论写入第 3–6 节并标 A |

**W-01 实施记录（待 Termux 编译/运行验收）**：已加入 opt-in `RuntimeTraceFrame`、VM 单步 JSONL、WASM 宿主输入 JSONL，以及 `tests/w01_trace_replay.rs` 的双次重放比较；具体 schema 与已知限制见 `docs/W01_TRACE.md`。当前只记录语义鼠标动作（对话推进/按钮点击），坐标命中仍归 W-05。Trace 已包含 primary/back、Flip/Wait 活动与回调暂挂状态。

## 8. 比较四类证据（对照报告格式）

| 证据 | 比较内容 | 重要性 |
|---|---|---|
| VM 状态 | PC、调用栈、变量、对象状态 | 极高 |
| 事件轨迹 | 事件顺序、Wait、回调、时间 | 极高 |
| 画面 | 坐标、图层、文字、转场 | 高 |
| 音视频 | 播放位置、时长、通道 | 高 |

检查点报告示例（数值仅为格式示意）：`CHECKPOINT map_enter | PC | 玩家坐标 | 对象数 | 动作状态 | 事件队列 | 画面 SSIM`。关键：原版与 Rust VM 必须使用**同一逻辑时间和同一输入轨迹**，不要比较不同时间拍的截图。

## 9. 注意事项

- **CrySirror 不是原版**：其技术债务记录列出了未还原项（存档格式非原生 GAMESAVEDATA、排版细节、转场边界帧、字体、部分动画几何为推断）。与它一致只说明与参考实现一致。
- **版本号不要混用**：VF v102、LiveMaker 引擎版本、LSB 文件版本是三个概念；CrySirror 的地址依据来自 102 Processing 的解释器，不能假定所有游戏同一二进制。
- **许可证**：CrySirror 的 `crysirror-livemaker` 声明 `GPL-3.0-or-later`（其格式部分译自同为 GPL 的 pylivemaker）。本项目已经按它移植了表达式函数、运算符与 Calc 解析器的行为；若你的项目对外分发，请确认自己的许可证与此兼容，并在文件头注明来源。
- **快照范围**：本矩阵基于上传的 `lm-vm-current2` 与 CrySirror 源码阅读，没有审查 JS/渲染层（第 4 层），那一列标 ❓ 的行需要你提供对应文件后再核对。

## 10. W-03/W-04 容器验收记录（2026-12-21）

在 Ubuntu 容器用 `rustc-1.91/cargo-1.91`（apt）完成编译与全量测试：463 通过 / 0 失败。

**旧模型的错误**：`Calc=真, Time=0` 被当作“立即完成”，`Calc 为空` 被当作“不等待”。CrySirror 的语义是 Time=0 无限等 Calc，空 Calc 视为真（`truthy_or(calc, true)`，`vm.rs:2158`，0x198428）。修正后，下列 headless 测试暴露出此前被掩盖的真实等待，已按正确语义更新期望（均为测试侧，不是 VM 特例）：

| 位置 | 真实等待 | 处理 |
|---|---|---|
| `■オプションメニュー.lsb@38`（Calc=オプション実行中）、`■開始.lsb@103`（シーン回想，Calc 含 @RClick/シーン回想終了） | Time=0 无限 Wait，等对应界面清除条件；宿主未呈现这些界面 | `l4_title_menu` 期望改为停在这些 Wait（W-05 事件队列 / 宿主 UI 之后再接通） |
| `■選択実行.lsb@69` Flip | W-04 后 Flip 真实占用虚拟时间 | `l4_clock` 以到达地图时的时钟为基准，不再写死 6000 |
| `0000012E.lsb@1092`：`Wait Calc=Exists(移動ムービー) Time=0` | 一次性 Cinema；真实宿主播完后 `remove_object`（`index.html:402`） | `wasm_api_map_advance` 的 headless 宿主在 `waiting_time` 时模拟播放结束；播放器状态机属 W-10/W-11 |

**宿主契约提醒**：`wasm_api` 的 `waiting_time` 同时覆盖“有限 Time 的等待”和“Time=0 的无限 Calc 等待”（后者 `deadline_ms == u64::MAX`）。JS 宿主在 `waiting_time` 上推进时钟是对的（让 Timer 事件有机会触发），但**无限等待不会因时钟推进而结束**，需要事件或对象/变量变化。W-05 应把这两类在状态里区分开。

## 11. W-05 事件派发门控审计（2026-12-21，只审计未改代码）

对照 CrySirror `dispatch_event`（`vm.rs`，A 级）：

| 规则 | CrySirror | 本项目 | 状态 |
|---|---|---|---|
| 栈顶有 Pending 时 | 仅当 `!stop` 才允许，**即使栈里已有事件帧** | `dispatch_due_timer` 要求 `active_timer_depth == 0 && !stop`：回调自己在 Wait 时会多拦一次 | 🟡 已知差异，**未观测到影响** |
| 栈顶无 Pending 时 | 仅当栈内无事件帧 | `active_timer_depth == 0` | ✅ 等价（仅 timer 回调；宿主 `emit_event` 的点击回调不入该门控） |
| 每次只压 1 个事件帧 | `pop_front` 一个 | timer 每次出队 1 个 | ✅ |
| 发送者已释放仍执行 | 是（`@Sender` 为其名） | `emit_event` 要求对象仍有 PR_ONNOTIFY 属性，已释放对象走 `Ok(false)`/auto_scrap 分支 | ❓ 需用语料验证 |
| 统一事件队列 | 鼠标/定时器/回调共用 `events` | timer 有 `timer_fire_queue`，点击由宿主同步 `emit_event` | 🔴 |

**量化**：在 `cargo test --release` 全量（463 项）里给 `dispatch_due_timer` 临时加探针：“有排队 timer、`active_timer_depth != 0`、栈顶有 Wait/Flip 且未 StopEvent”的情形出现 **0 次**。所以不为它重构（`suspended_wait` / `active_timer_sender` / `active_timer_depth` 都是单槽，嵌套派发需要先改成栈）。出现第一个真实用例时再做。

**更值得做的 W-05 子项**：§10 的三个无限 Wait（オプション / シーン回想 / プログラム終了）都在等宿主界面的点击或右键（`@RClick`）事件。要让它们能被无头路线推进，需要先有“宿主点击 → 事件队列 → 门控派发”的统一入口，而不是每个界面各写一段宿主合成。

## 12. Terminate（0x2D）（2026-12-21）

`プログラム終了` 的真实路径：`0000003A@73 Call ■終了.lsb`（页内只有 `Terminate`）→ `@74 Wait Calc=1 Time=0`（“永远等”，等引擎关闭）。旧实现把 Terminate 当空操作，脚本才会一路走到那个无限 Wait。

- 对照 CrySirror `vm.rs:2406`（A 级）：Terminate 调 `close()`；若已在退出图中则清空帧结束。引擎析构随后运行 LPB 退出图（0x1964B8 → 0x195054）。
- 本项目：`execute_terminate` 置 `terminated = true`、清 pending Wait/Flip、`status = Halted`；`step_session` 返回 `terminated: true`（同时 `status="halted"`）。
- ⚠ 未实现：**LPB 退出图**（Terminate 后应先跑退出图再停机）。需要工程里 exit page 的来源证据后再做，当前记为 🟡。
- `§10` 表里 `プログラム終了` 一行已移除（它不再停在无限 Wait）；`l4_title_menu` 期望改为 `halted @ ■終了.lsb:0`。

## 13. 宿主右键入口（2026-12-21）

- `LmVm::right_click(target)`：置 `@RClick` 一帧（`step_session` 结束时清回假），并向 `target` 派发 `ONRBTNDOWN`（本项目属性号 38）。
- 属性号对照（脚本 `SetProp` 实证）：38=`ONRBTNDOWN`、73=`RCLICKSCRAP`、144=`ONKEYDOWN`，即本项目编号 = CrySirror 枚举值 − 1。
- `tests/l4_right_click.rs`：オプション（右键菜单对象）与 シーン回想（右键读 `@RClick`）都能回到标题菜单。
- 仍缺（W-05）：`ONKEYDOWN`/ESC 派发、`RCLICKSCRAP` 菜单右键自动关闭、指针命中测试、统一事件队列；`index.html` 已接 `right_click`（见第 14 节）。

## 14. 右键销毁菜单 RCLICKSCRAP（2026-12-21）

- `right_click`：等待中的菜单 `PR_RCLICKSCRAP`(73) 为真时，触发 `PR_ONCLOSING`(76) 后销毁（CrySirror `vm.rs:1796-1815`，A 级）；为假时不销毁。
- 语料实测：`ロードメニュー`=true，标题 `選択メニュー`=false。测试见 `tests/l4_right_click.rs`。
- `index.html`：右键/长按先走 `right_click`；带「閉じる」的菜单仍退回旧的 `cancel_menu`。
- 仍缺：`cancel_menu`（✕ 按钮/ESC）不检查 RCLICKSCRAP（宿主便利功能，非原版语义）；指针命中测试；ONKEYDOWN。

## 15. LPB 退出图（2026-12-22）

- 实测 `live.lpb`：`init=ノベルシステム\START.lsb`，`exit=ノベルシステム\■終了時.lsb`（页内一条 Calc：`ステータスフルスクリーン = @FullScr`）。
- `Terminate`：清帧/定时器队列 → 跑退出页 → 停机；退出图内不派发事件，图内再 `Terminate` 直接结束（CrySirror `vm.rs:2082-2100`，A 级）。
- 退出页由宿主 `set_exit_page` 配置（须在 `start_session` 前），VM 不写死游戏页名；`index.html` 按本游戏清单传入。
- `tools/prepare.py` 已从 `.lpb` 读取启动页与退出页。仍缺：退出后 status 变量持久化到磁盘的行为未核对。

## 16. 宿主合成层（2026-12）
第 9 节所说“未审查 JS/渲染层”已部分补上，逐条状态见 `docs/host-compose-matrix.md`。

