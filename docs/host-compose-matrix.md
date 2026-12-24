# 宿主合成层对照（CrySirror ↔ 本项目）

级别同 runtime-matrix-D：A=CrySirror 注释带原版地址；D=仅 CrySirror；E=推断。
CrySirror 为 GPL-3.0-or-later；`src/gauge.rs` 移植自其 MPL-2.0 文件。

| 编号 | 规则 | 级别 | 状态 |
|---|---|---|---|
| H-01 | 只画 primary 屏的对象树 | D | ✅ `render_list()` |
| H-02 | 可见性沿父链继承；SaveCabinet 子树不画 | D | ✅ |
| H-03 | ALPHA 沿父链相乘 | D | ✅ |
| H-04 | 树先序；兄弟按 (PRIORITY, serial) | E | ✅ 按此实现 |
| H-05/06 | 父子坐标、OFFSET/PLUS/FLIP/POSZOOMED | A | ✅ |
| H-07 | 缩放、旋转的绘制尺寸与轴心 | A | 🟡 Img/Button 已做；旋转方向、点击命中未核对 |
| H-08 | CLIP* 裁切、BRIGHTNESS | A | 🟡 亮度已做；裁切未做（本游戏未用） |
| H-09 | 画法按创建类型 | D | 🟡 量表、BoxNew 已做；CgCaption 仍按属性，Tile/Slider 等未核对 |
| H-10 | 不按对象名/文件名决定画法 | — | 🟡 见下方剩余项 |
| H-11 | 多帧 GAL 轮播 | E | 🟡 受 ANIPAUSED/PAUSED 控制；帧延迟单位仍是假设；导出须带 `--frame-files` |
| H-12 | `mem:`/`save:` 图片可读 | — | ✅ `virtual_file()` |
| H-13 | 动画时间线：60 帧/秒、REPEAT、播完置 PLAYING=false、AUTOSCRAP 当场删除 | D | 🟡 有 ONPLAYEND 回调时，删除仍排在派发之后 |
| H-14 | 量表扣减/回涨（DURATION 停顿、DELAY 速度） | A | ✅ ONIDLE 未做 |
| H-15 | 图片菜单按 `.lpm` 绘制 | D | 🟡 只支持 XML 版 |
| H-16 | 文字菜单外框/字号/颜色取对象属性 | — | 🟡 几何沿用原版实测值 |
| H-17 | 剧情文字=带 MESEND 的批次；框体取目标消息组件 | E | 仅一款游戏语料验证；负宽高按“父尺寸内缩”处理 |

## 剩余的写死内容
- “閉じる”取消菜单
- 音量滑块对象名（`スライダー（…）`）
- 按路径猜语音/音效通道
- 战斗对象名的日志过滤（只影响日志）

## 已知缺口
- 浏览器画面没有自动化测试，目前靠真机走查。
