# LiveMaker Rust/WASM 项目交接文档

日期：2026-12-01
环境：Android / Termux
仓库：~/lm-wasm-integration-test

## 一、项目目标

将真实 LiveMaker 游戏转换为可在浏览器和 Android WebView 中运行的游戏。

完整运行链路：

真实 LSB
→ Rust 解析器
→ Rust VM
→ WASM
→ session_objects
→ 资源加载
→ Canvas 场景绘制
→ 输入反馈
→ 下一轮 VM 推进

最终验收标准：真实游戏能够沿实际剧情路径持续运行，关键变量、页面跳转、场景对象、画面和交互行为符合原始引擎预期。

## 二、架构原则

1. Rust 是正式运行时实现。
2. pylivemaker 作为参考实现和测试对照，不替代 Rust VM。
3. 不整体移植 LiveMaker 引擎。
4. 优先实现真实游戏当前路径需要的功能。
5. 未实现功能必须明确诊断，不得伪造成功。
6. 区分源码证据、测试结果、推测和未验证事项。
7. 修改后尽可能增加真实页面回归测试。

## 三、已完成或已验证工作

### 1. Rust VM 数组访问

已完成并通过真实页面测试：

- DimTo 数组右值访问。
- DimTo 数组左值访问。
- 不同代理对象之间的数组读取和写入。
- 嵌套数组写入。
- 防止不同 Calc 之间引用泄漏。
- 真实 Page 57、PC 34 的 @Result[i]=S 写入路径。

曾验证数组长度为 30，索引 7 写入结果为 DIMTO_WRITE_OK。

### 2. SetArray 调查

已确认：

- 函数 ID 为 0x15。
- 真实 Page 57、PC 18 对应 SetArray(@Result,30)。
- PC 18 后接 PC 34。
- 参考实现存在多维数组参数形式。

尚未完成 Rust 实际数组修改、长度调整、默认值、返回值和多维行为验证。

### 3. 真实页面审计

已持续调查：

- 页面命令和 PC。
- 页面入口与调用关系。
- 函数分派表。
- 表达式与操作数。
- 页面变量和字段。
- 真实运行路径宿主函数依赖。

工作方法：真实页面定位 → 提取命令和操作数 → Rust 分派追踪 → 对照参考实现 → 编写回归测试。

### 4. 真实地图推进测试

已有 tests/wasm_api_map_advance.rs。

最近一次测试结果：

EXIT_CODE=0
test result: ok. 1 passed; 0 failed; 0 ignored;
0 measured; 3 filtered out

已能从真实 VM 取得场景对象快照。曾有 39 对象和 42 对象的不同场景快照。

### 5. 资源转换和 manifest

已有 manifest v2、GAL 图片转换、音频导出、路径别名映射。

曾确认资源数量：

- 图片 184
- 音频 8
- 合计 192

resolveAsset() 负责资源路径解析，buildAliasMap() 负责 manifest v2 路径别名展开。

### 6. 路线资源审计

曾审计 37 个路线资源：

resolved=33
missing=4

当时缺少：

- 图形/接口/文本框/コントロール.lpm
- 横移動/01→02.lcm
- 横移動/02→03.lcm
- 横移動/03→02.lcm

这是历史审计结果，后续需要重新检查。

## 四、HTML / JavaScript 当前状态

### 1. 场景渲染

index.html 已有第一版 Canvas 场景渲染：

- 获取 vm.session_objects()
- 查找地图背景对象
- 绘制地图背景
- 查找并绘制主人公

当前渲染器只绘制地图和主人公，不具备 NPC、HUD、通用 UI 对象绘制能力。

### 2. 图片异步加载

getSceneImage() 已有：

- sceneImageCache 图片缓存
- Image.onload
- Image.onerror
- 加载完成后调用 renderScene()

曾出现地图图片尚未就绪的日志，之后图片又出现。

用户提出 Termux 本地服务器到 Chrome/WebView 的资源请求链路可能影响异步加载时序。该方向尚未证实。

### 3. NPC 不显示

园长（正面）.gal 曾经确认存在于 manifest。

但当前 renderScene() 只寻找主人公对象，因此即使 VM 提供老人对象，当前渲染器也不会绘制。

需要在老人实际出现时取得新的 session_objects 快照，确认对象是否存在、可见性、资源、坐标、优先级和父对象。

### 4. 输入速度

pump() 当前调用：

vm.step_session(6000, true)

keydown 会调用 pressKey()，pressKey() 会立即调用 pump()。

浏览器重复 keydown 可能导致 VM 反复推进，是移动过快的优先嫌疑，但尚未证明是唯一原因。

可以临时使用 e.repeat 过滤进行诊断。最终需要受控的持续输入机制。

### 5. 日志复制

当前 log() 使用：

elLog.textContent = newLine + elLog.textContent.slice(0, 800)

因此历史日志被截断，copyLogs() 又只读取面板内容。

根因已经确认。建议用独立 logHistory 保存完整日志，面板只显示最近 80 条，复制时读取完整数组。

该修复方案尚未确认应用。

## 五、下一步优先级

### P0：真实 VM 执行

1. 完成 SetArray。
2. 验证 Page 57 PC 18 到 PC 34。
3. 沿真实游戏路线继续推进。
4. 记录未实现命令和函数。

### P1：场景渲染

1. 获取老人出现时的 session_objects。
2. 实现通用场景对象绘制。
3. 处理 PR_PRIORITY 绘制顺序。
4. 处理可见性、坐标、透明度、翻转和父子关系。
5. 检查图片异步加载和场景切换竞争。

### P1：输入控制

1. 验证 keydown 自动重复。
2. 检查 handleStepReport() 对 max_steps 的处理。
3. 检查 VM 键盘状态语义。
4. 实现受控持续输入。

### P2：宿主层

1. 重新审计缺失资源。
2. 调查 Termux 本地服务器和 Chrome/WebView 的图片加载链路。
3. 完成完整日志复制。
4. 继续完善音频、对话、选择和输入。

## 六、接手时的检查命令

cd ~/lm-wasm-integration-test

git status --short
git log -5 --oneline

检查关键代码：

grep -nE 'function log|function getSceneImage|function renderScene|function handleStepReport|function pump|function pressKey|copyLogs|keydown|sceneMode' index.html

## 七、状态总表

| 模块 | 状态 |
|---|---|
| LSB v117 解析 | 已有基础，持续补齐 |
| Rust VM | 已有基础，持续补齐 |
| DimTo 数组读写 | 已完成并通过真实页面测试 |
| SetArray | 调查完成，实现待补 |
| 真实页面调用审计 | 持续进行 |
| 地图推进测试 | 已有测试且曾通过 |
| GAL / 音频转换 | 已有实现 |
| manifest v2 | 已有实现 |
| WASM 宿主接口 | 已有基础实现 |
| Canvas 地图绘制 | 第一版完成 |
| 主人公绘制 | 第一版完成 |
| NPC 通用绘制 | 未完成 |
| HUD / 通用 UI | 未完成 |
| 图片异步加载 | 有缓存和 onload 重绘，仍需验证 |
| 键盘输入 | 基础实现，速度问题待解决 |
| 完整日志复制 | 根因确认，修复待应用 |
| Termux/Chrome 图片时序 | 调查方向，尚未证实 |

## 八、长期原则

每轮工作必须保留：

1. 主项目是什么
2. 已完成哪些工作
3. 已排除哪些错误
4. 下一步要做什么
5. 还需要什么

不得把推测写成事实，不得覆盖未提交工作。每项重要功能尽量保留真实游戏回归测试。

## 当前阶段的重要说明：无头测试与函数实现优先

本项目当前处于 Headless（无头）测试阶段。

当前最重要的工作不是浏览器 UI、美术显示或输入事件调优，而是补齐 Rust VM 对 LiveMaker 函数的实现。

### 核心判断

目前测试中遇到的许多问题，主要与函数未实现或实现不完整有关。

函数实现是当前项目最重要的工作之一。后续不能在缺少 VM 函数语义验证的情况下，把问题优先归因于 HTML、Canvas、浏览器输入或图片渲染。

### 函数实现要求

每个重要函数都需要调查：

1. 函数 ID 和分派位置。
2. 参数数量、参数类型和参数求值顺序。
3. 读取和修改哪些变量或场景对象。
4. 返回值及错误处理。
5. 是否影响 VM 执行状态或页面推进。
6. 是否存在时间、等待、动画或输入相关语义。
7. 与 pylivemaker 或原始 LiveMaker 行为的差异。
8. 真实游戏调用位置和回归测试。

不能仅仅让函数不报错就认为实现完成。必须实现其实际语义。

### 人物移动问题

人物移动速度异常应优先调查真实脚本调用的 VM 函数，特别是移动、动画、等待及属性修改相关函数。

PropMotion 的实际时间渐变语义需要调查；Wait 的阻塞行为也需要补齐。

不能把人物移动问题简单归因于浏览器重复 keydown，也不能通过调整 step_session() 的预算来代替函数实现。

### 按键测试协议

现有 tests/wasm_api_map_advance.rs 中已经有按键测试实现，可以作为参考：

- set_key_state(key, true, true) 设置按键状态。
- 分段调用 step_session() 推进 VM。
- 根据执行结果调用 clear_key_pushes()。
- 最后调用 set_key_state(key, false, false) 释放按键。

测试中存在 9000 步预算推进方式，也存在 press_once() 中每次 200 步、最多 25 次的分段推进方式。

这些实现应优先作为无头测试的依据，而不是直接用浏览器事件重复频率推断 VM 行为。

### 背景异步加载

背景加载异常与 Android Termux 运行环境受到的限制有关，这是当前调查时应保留的方向。

不要在缺少证据时优先认定是 Chrome/WebView 图片加载机制的问题。

### 工作优先顺序

1. 补齐真实游戏路径需要的 Rust VM 函数。
2. 对照参考实现和原始脚本确认函数语义。
3. 为函数建立最小测试及真实页面回归测试。
4. 完成无头阶段的真实游戏推进。
5. 再验证 Canvas、图片、NPC、HUD 和浏览器宿主层。
6. 最后处理图形运行阶段的性能和表现问题。
