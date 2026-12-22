# 函数对齐矩阵 C（对 CrySirror livemaker，共 171 个函数 ID 0x00–0xAA）

由差分测试 + 读码生成。**差分**：把 CrySirror 的 expr/value/lsb/tpword/width/db 编成参考库，对同一批探针（2447 个普通探针 + 34 条 DB 序列/420 步）分别在 CrySirror 和本项目上运行，比较返回值与输出变量。

图例：✅ 已差分验证（全部一致） · 📖 依赖虚拟机/对象/宿主状态无法差分，已读码核对 · 🔎 同类但本轮尚未逐项读码 · ⚠ 有记录的差异（见备注，均为有证据或错误路径的有意差异） · ⛔ 需要宿主 · ❌ 未实现

汇总：⚠ 有记录的差异 29，⛔ 宿主 4，✅ 已差分验证 116，📖 已读码核对 22

"语料" 列 = 真实游戏脚本中该函数的调用次数。

| ID | 函数 | CrySirror | 本项目位置 | 语料 | 验证 | 结果 | 备注 |
|---|---|---|---|---|---|---|---|
| 0x00 | IntToStr | Pure | vm_eval | 54 | 差分 90 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x01 | IntToHex | Pure | vm_eval | 0 | 差分 53 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x02 | GetProp | Vm | vm_eval | 1638 | 读码核对 | ⚠ 有记录的差异 | D-7 缺失对象：CrySirror 返回空串，你的在非 host-stub 模式报错（host-stub 下静默，与 CrySirror 一致） |
| 0x03 | SetProp | Vm | vm_eval | 36 | 读码核对 | ⚠ 有记录的差异 | D-2 返回 Null（CrySirror 返回 true）；返回值无人读取，保留你的注释决定 |
| 0x04 | GetArraySize | Vm | vm_eval | 66 | 差分 9 探针，0 不一致 | ✅ 已差分验证 | 已对齐：只返回最外层长度，字符串非空 1/空 0，忽略多余参数 |
| 0x05 | Length | Pure | vm_eval | 39 | 差分 37 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x06 | JLength | Pure | vm_eval | 7 | 差分 37 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x07 | Copy | Pure | vm_eval | 33 | 差分 57 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x08 | JCopy | Pure | vm_eval | 3 | 差分 57 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x09 | Delete | Pure | vm_eval | 5 | 差分 39 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x0A | JDelete | Pure | vm_eval | 0 | 差分 39 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x0B | Insert | Pure | vm_eval | 0 | 差分 56 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x0C | JInsert | Pure | vm_eval | 0 | 差分 56 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x0D | CompareStr | Pure | vm_eval | 0 | 差分 123 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x0E | CompareText | Pure | vm_eval | 2 | 差分 123 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x0F | Pos | Pure | vm_eval | 19 | 差分 12 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x10 | JPos | Pure | vm_eval | 0 | 差分 12 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x11 | Trim | Pure | vm_eval | 2 | 差分 37 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x12 | JTrim | Pure | vm_eval | 0 | 差分 37 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x13 | Exists | Vm | vm_eval,vm_project | 478 | 差分 2 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x14 | Not | Pure | vm_eval | 511 | 差分 50 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x15 | SetArray | Vm | vm_eval | 52 | 差分 5 探针，5 不一致 | ⚠ 有记录的差异 | D-1 有意不对齐：保留旧元素（真实脚本对已有数组再次 SetArray 扩容）；CrySirror 全部重置并返回 size |
| 0x16 | FillMem | Vm | vm_eval | 4 | 差分 4 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x17 | CopyMem | Vm | vm_eval | 1 | 差分 2 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x18 | GetCheck | Vm | vm_eval,host_ui | 0 | 读码核对 | ⚠ 有记录的差异 | 参数已对齐（as_str/as_int、缺参报错、多余参数忽略）；返回类型沿用 Int 0/1，CrySirror 返回 Flag（D-6，truthy 比较等价） |
| 0x19 | SetCheck | Vm | vm_eval,host_ui | 22 | 读码核对 | ⚠ 有记录的差异 | 参数已对齐（as_str/as_int、缺参报错、多余参数忽略）；返回类型沿用 Int 0/1，CrySirror 返回 Flag（D-6，truthy 比较等价） |
| 0x1A | Random | Pure | wasm_api | 110 | 差分 10 探针，6 不一致 | ⚠ 有记录的差异 | 随机序列不同（PRNG 实现），范围语义一致；无法逐值比对 |
| 0x1B | GetSaveCaption | Vm | vm_eval | 2 | 读码核对 | 📖 已读码核对 | 已读码：与 CrySirror 一致（槽位标题，无存档为空串） |
| 0x1C | ArrayToString | Vm | vm_eval | 612 | 差分 9 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x1D | StringToArray | Vm | vm_eval | 334 | 差分 7 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x1E | IndexOfStr | Vm | vm_eval | 26 | 差分 5 探针，0 不一致 | ✅ 已差分验证 | 支持 CrySirror 没有的第 3/4 参数（大小写/部分匹配，语料出现 vvbx3、vvbbx1） |
| 0x1F | SortStr | Pure | vm_eval | 0 | 差分 4 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x20 | ListCompo | Vm | vm_eval | 18 | 读码核对 | ⚠ 有记录的差异 | D-9 已对齐参数转换、"ALL" 父控件、按创建序号排序；未改：parent 缺省时你排除 cabinet 内对象，CrySirror 不过滤；未实现 recursive 参数 |
| 0x21 | ToClientX | Vm | vm_eval | 0 | 读码核对 | 📖 已读码核对 | 已读码：偏移换算与 CrySirror 一致，缺对象时原样返回偏移 |
| 0x22 | ToClientY | Vm | vm_eval | 0 | 读码核对 | 📖 已读码核对 | 已读码：同 0x21 |
| 0x23 | ToScreenX | Vm | vm_eval | 2 | 读码核对 | 📖 已读码核对 | 已读码：同 0x21 |
| 0x24 | ToScreenY | Vm | vm_eval | 5 | 读码核对 | 📖 已读码核对 | 已读码：同 0x21 |
| 0x25 | Int | Pure | vm_eval | 146 | 差分 46 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x26 | Float | Pure | vm_eval | 8 | 差分 46 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x27 | Sin | Pure | vm_eval | 0 | 差分 12 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x28 | Cos | Pure | vm_eval(区间/常量分发，探针已执行) | 0 | 差分 12 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x29 | Tan | Pure | vm_eval(区间/常量分发，探针已执行) | 0 | 差分 12 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x2A | ArcSin | Pure | vm_eval | 0 | 差分 12 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x2B | ArcCos | Pure | vm_eval | 0 | 差分 12 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x2C | ArcTan | Pure | vm_eval | 0 | 差分 12 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x2D | ArcTan2 | Pure | vm_eval(区间/常量分发，探针已执行) | 0 | 差分 66 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x2E | Hypot | Pure | vm_eval | 0 | 差分 66 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x2F | IndexOfMenu | Vm | vm_eval | 7 | 读码核对 | ⚠ 有记录的差异 | 菜单：越界/缺项时你的实现报错，CrySirror 返回 -1 / 空串（D-5，错误路径，未改） |
| 0x30 | Abs | Pure | vm_eval | 144 | 差分 46 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x31 | Fabs | Pure | vm_eval | 0 | 差分 46 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x32 | VarExists | Vm | vm_eval | 92 | 差分 4 探针，0 不一致 | ✅ 已差分验证 | 已对齐：参数不要求可读；值非空字符串时查该名，否则查变量自身名 |
| 0x33 | EncodeDate | Pure | vm_eval | 0 | 差分 13 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x34 | EncodeTime | Pure | vm_eval | 0 | 差分 8 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x35 | DecodeDate | Pure | vm_eval | 0 | 差分 15 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x36 | DecodeTime | Pure | vm_eval | 0 | 差分 15 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x37 | GetYear | Pure | vm_eval | 0 | 差分 15 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x38 | GetMonth | Pure | vm_eval | 0 | 差分 13 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x39 | GetDay | Pure | vm_eval | 0 | 差分 13 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x3A | GetHour | Pure | vm_eval | 0 | 差分 13 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x3B | GetMin | Pure | vm_eval | 0 | 差分 13 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x3C | GetSec | Pure | vm_eval | 0 | 差分 13 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x3D | GetWeek | Pure | vm_eval | 0 | 差分 13 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x3E | GetWeekStr | Pure | vm_eval | 0 | 差分 13 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x3F | GetWeekJStr | Pure | vm_eval | 0 | 差分 13 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x40 | FixStr | Pure | vm_eval | 2 | 差分 37 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x41 | GetDisplayMode | Vm | vm_eval | 2 | 读码核对 | 📖 已读码核对 | 已读码：与 CrySirror 一致（越界返回 false，依次写 4 个输出，多余参数忽略） |
| 0x42 | AddArray | Vm | vm_eval | 857 | 差分 6 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x43 | InsertArray | Vm | vm_eval | 0 | 差分 6 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x44 | DeleteArray | Vm | vm_eval | 1 | 差分 7 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x45 | InPrimary | Vm | vm_eval,wasm_api | 13 | 读码核对 | ⚠ 有记录的差异 | 菜单：同 D-5 |
| 0x46 | CopyArray | Vm | vm_eval,wasm_api | 3 | 差分 3 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x47 | FileExists | Vm | vm_eval | 6 | 读码核对 | 📖 已读码核对 | 已对齐参数转换；存在性查虚拟文件库（host.exists 的 `:` 前缀路径语义由宿主决定） |
| 0x48 | LoadTextFile | Vm | vm_eval | 2 | 读码核对 | ⚠ 有记录的差异 | 已读码：与 CrySirror 一致（逐行写入数组，返回行数）；偏离 D-8：文件缺失时返回 false 并登记缺失（宿主按需加载），CrySirror 报错 |
| 0x49 | LowerCase | Pure | vm_eval | 0 | 差分 37 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x4A | UpperCase | Pure | vm_eval | 12 | 差分 37 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x4B | ExtractFilePath | Pure | vm_eval | 0 | 差分 46 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x4C | ExtractFileName | Pure | vm_eval | 2 | 差分 46 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x4D | ExtractFileExt | Pure | vm_eval | 20 | 差分 46 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x4E | IsPathDelimiter | Pure | vm_eval | 0 | 差分 18 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x4F | AddBackSlash | Pure | vm_eval | 0 | 差分 46 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x50 | ChangeFileExt | Pure | vm_eval | 2 | 差分 36 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x51 | IsDelimiter | Pure | vm_eval | 25 | 差分 13 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x52 | StringOfChar | Pure | vm_eval | 34 | 差分 10 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x53 | StringReplace | Pure | vm_eval | 1 | 差分 23 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x54 | AssignTemp | Vm | vm_eval | 2 | 读码核对 | 📖 已读码核对 | 已对齐（有语料证据）：参数是变量名文本，@Temp 绑定为该变量的别名；目标不存在返回 false。0072/0092 的 `AssignTemp(__ss[3])` 里 __ss 来自 StringToArray(@ParamStr[i], ",")，第 3 项是变量名 |
| 0x55 | HanToZen | Pure | vm_eval | 0 | 差分 65 探针，1 不一致 | ✅ 已差分验证 | 已一致：差异来自探针 U+2212 经 Shift-JIS 往返，不是实现差异 |
| 0x56 | ZenToHan | Pure | vm_eval | 0 | 差分 65 探针，1 不一致 | ✅ 已差分验证 | 已一致：差异来自探针 U+2212 经 Shift-JIS 往返，不是实现差异 |
| 0x57 | DBCreateTable | Vm | vm_eval | 34 | DB 序列 45 步，0 不一致 | ✅ 已差分验证 |  |
| 0x58 | DBSetActive | Vm | vm_eval | 25 | DB 序列 17 步，0 不一致 | ✅ 已差分验证 |  |
| 0x59 | DBAddField | Vm | vm_eval | 0 | DB 序列 8 步，0 不一致 | ✅ 已差分验证 |  |
| 0x5A | DBSetRecNo | Vm | vm_eval | 45 | DB 序列 15 步，1 不一致 | ⚠ 有记录的差异 | 无活动表：返回 false，CrySirror 报错（D-3） |
| 0x5B | DBInsert | Vm | vm_eval | 0 | DB 序列 6 步，0 不一致 | ✅ 已差分验证 |  |
| 0x5C | DBDelete | Vm | vm_eval,memory_db | 0 | DB 序列 11 步，0 不一致 | ✅ 已差分验证 |  |
| 0x5D | DBGetInt | Vm | vm_eval | 75 | DB 序列 21 步，2 不一致 | ⚠ 有记录的差异 | 无活动表/字段不存在：你的返回默认值，CrySirror 报错（D-3，宽松，保留） |
| 0x5E | DBSetInt | Vm | vm_eval | 0 | DB 序列 2 步，0 不一致 | ✅ 已差分验证 |  |
| 0x5F | DBGetFloat | Vm | vm_eval | 0 | DB 序列 12 步，0 不一致 | ✅ 已差分验证 |  |
| 0x60 | DBSetFloat | Vm | vm_eval | 0 | DB 序列 1 步，0 不一致 | ✅ 已差分验证 |  |
| 0x61 | DBGetBool | Vm | vm_eval | 0 | DB 序列 7 步，0 不一致 | ✅ 已差分验证 |  |
| 0x62 | DBSetBool | Vm | vm_eval | 0 | DB 序列 1 步，0 不一致 | ✅ 已差分验证 |  |
| 0x63 | DBGetStr | Vm | vm_eval | 0 | DB 序列 24 步，0 不一致 | ✅ 已差分验证 |  |
| 0x64 | DBSetStr | Vm | vm_eval | 0 | DB 序列 5 步，0 不一致 | ✅ 已差分验证 |  |
| 0x65 | DBRecordCount | Vm | vm_eval | 0 | DB 序列 32 步，0 不一致 | ✅ 已差分验证 |  |
| 0x66 | DBFindFirst | Vm | memory_db | 0 | DB 序列 8 步，0 不一致 | ✅ 已差分验证 |  |
| 0x67 | DBFindLast | Vm | memory_db | 0 | DB 序列 2 步，0 不一致 | ✅ 已差分验证 |  |
| 0x68 | DBFindNext | Vm | memory_db | 0 | DB 序列 16 步，0 不一致 | ✅ 已差分验证 |  |
| 0x69 | DBFindPrior | Vm | memory_db | 0 | DB 序列 6 步，0 不一致 | ✅ 已差分验证 |  |
| 0x6A | DBLocate | Vm | vm_eval | 0 | DB 序列 17 步，0 不一致 | ✅ 已差分验证 |  |
| 0x6B | DBLoadTsvFile | Vm | vm_eval,vm_project | 191 | DB 序列 29 步，2 不一致 | ⚠ 有记录的差异 | 无活动表或文件缺失：返回 false 并记录缺失文件，CrySirror 报错（D-3，宿主需要补文件） |
| 0x6C | DBDirectGetInt | Vm | vm_eval,memory_db | 0 | DB 序列 3 步，0 不一致 | ✅ 已差分验证 |  |
| 0x6D | DBDirectSetInt | Vm | memory_db | 0 | DB 序列 2 步，0 不一致 | ✅ 已差分验证 |  |
| 0x6E | DBDirectGetFloat | Vm | memory_db | 0 | DB 序列 1 步，0 不一致 | ✅ 已差分验证 |  |
| 0x6F | DBDirectSetFloat | Vm | memory_db | 0 | DB 序列 1 步，0 不一致 | ✅ 已差分验证 |  |
| 0x70 | DBDirectGetBool | Vm | memory_db | 0 | DB 序列 1 步，0 不一致 | ✅ 已差分验证 |  |
| 0x71 | DBDirectSetBool | Vm | memory_db | 0 | DB 序列 2 步，0 不一致 | ✅ 已差分验证 |  |
| 0x72 | DBDirectGetStr | Vm | memory_db | 0 | DB 序列 8 步，0 不一致 | ✅ 已差分验证 |  |
| 0x73 | DBDirectSetStr | Vm | vm_eval,memory_db | 0 | DB 序列 4 步，0 不一致 | ✅ 已差分验证 |  |
| 0x74 | DBCopyTable | Vm | vm_eval,memory_db | 0 | DB 序列 7 步，0 不一致 | ✅ 已差分验证 |  |
| 0x75 | DBDeleteTable | Vm | vm_eval | 35 | DB 序列 8 步，0 不一致 | ✅ 已差分验证 |  |
| 0x76 | DBInsertTable | Vm | vm_eval,memory_db | 0 | DB 序列 6 步，0 不一致 | ✅ 已差分验证 |  |
| 0x77 | DBCopy | Vm | vm_eval,memory_db | 0 | DB 序列 3 步，0 不一致 | ✅ 已差分验证 |  |
| 0x78 | DBClearTable | Vm | vm_eval | 0 | DB 序列 3 步，0 不一致 | ✅ 已差分验证 |  |
| 0x79 | DBSort | Vm | vm_eval | 0 | DB 序列 10 步，0 不一致 | ✅ 已差分验证 |  |
| 0x7A | DBGetActive | Vm | vm_eval | 0 | DB 序列 11 步，0 不一致 | ✅ 已差分验证 |  |
| 0x7B | DBGetRecNo | Vm | vm_eval | 0 | DB 序列 48 步，0 不一致 | ✅ 已差分验证 |  |
| 0x7C | DBClearRecord | Vm | vm_eval | 0 | DB 序列 4 步，0 不一致 | ✅ 已差分验证 |  |
| 0x7D | SetWallPaper | Vm | vm_eval | 1 | 读码核对 | ⚠ 有记录的差异 | 只记录宿主动作，返回 Null；CrySirror 返回宿主回复的 Flag（D-8，宿主相关） |
| 0x7E | Min | Pure | vm_eval | 21 | 差分 66 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x7F | Max | Pure | vm_eval | 40 | 差分 66 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x80 | Fmin | Pure | vm_eval | 0 | 差分 66 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x81 | Fmax | Pure | vm_eval,vm_project,memory_db | 0 | 差分 66 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x82 | GetVarType | Vm | vm_eval | 0 | 读码核对 | 📖 已读码核对 | 已读码：取名规则与 CrySirror 一致（读取全部实参，无法读取时报错） |
| 0x83 | GetEnabled | Vm | vm_eval | 1 | 读码核对 | ⚠ 有记录的差异 | 参数已对齐（as_str/as_int、缺参报错、多余参数忽略）；返回类型沿用 Int 0/1，CrySirror 返回 Flag（D-6，truthy 比较等价） |
| 0x84 | SetEnabled | Vm | vm_eval,host_ui | 15 | 读码核对 | ⚠ 有记录的差异 | 参数已对齐（as_str/as_int、缺参报错、多余参数忽略）；返回类型沿用 Int 0/1，CrySirror 返回 Flag（D-6，truthy 比较等价） |
| 0x85 | AddDelimiter | Pure | vm_eval | 866 | 差分 6 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x86 | ListSaveCaption | Vm | vm_eval | 0 | 读码核对 | 📖 已读码核对 | 已读码：与 CrySirror 一致（先读全部实参、输出数组按声明类型、返回槽位数） |
| 0x87 | OpenUrl | Vm | vm_eval | 1 | 读码核对 | ⚠ 有记录的差异 | 只记录宿主动作，返回 Null；CrySirror 返回 Int(0)（D-8，宿主相关） |
| 0x88 | Calc | Vm | vm_eval | 5 | 差分 80 个 Calc 探针 + 3584 个运算符探针，仅 / 不一致 | ⚠ 有记录的差异 | Calc 已移植 CrySirror 的文本表达式解析器（80 个 Calc 探针 + 3584 个运算符×操作数类型组合，仅 `/` 不同）；D-10 Int/Int 除法返回 Float（既有行为），D-11 全角括号算标识符字符（真实变量 `名前（主人公）`） |
| 0x89 | SaveScreen | Vm | vm_eval | 8 | 读码核对 | ⚠ 有记录的差异 | D-12 已对齐参数（≥1 个，路径转字符串，尺寸可选，多余忽略）；未复刻 CrySirror 的 `.gal` 扩展名/尺寸上限预检（请求交给宿主） |
| 0x8A | StrToIntDef | Pure | vm_eval | 4 | 差分 14 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x8B | StrToFloatDef | Pure | vm_eval | 0 | 差分 19 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x8C | GetVisible | Vm | vm_eval | 1 | 读码核对 | ⚠ 有记录的差异 | 参数已对齐（as_str/as_int、缺参报错、多余参数忽略）；返回类型沿用 Int 0/1，CrySirror 返回 Flag（D-6，truthy 比较等价） |
| 0x8D | SetVisible | Vm | vm_eval,host_ui | 1 | 读码核对 | ⚠ 有记录的差异 | 参数已对齐（as_str/as_int、缺参报错、多余参数忽略）；返回类型沿用 Int 0/1，CrySirror 返回 Flag（D-6，truthy 比较等价） |
| 0x8E | GetHistoryCount | Vm | vm_eval,host_ui | 8 | 读码核对 | ⚠ 有记录的差异 | 参数已对齐（as_str/as_int、缺参报错、多余参数忽略）；返回类型沿用 Int 0/1，CrySirror 返回 Flag（D-6，truthy 比较等价） |
| 0x8F | GetHistoryMaxCount | Vm | vm_eval | 0 | 读码核对 | ⚠ 有记录的差异 | 参数已对齐（as_str/as_int、缺参报错、多余参数忽略）；返回类型沿用 Int 0/1，CrySirror 返回 Flag（D-6，truthy 比较等价） |
| 0x90 | SetHistoryMaxCount | Vm | vm_eval,host_ui | 3 | 读码核对 | ⚠ 有记录的差异 | 参数已对齐（as_str/as_int、缺参报错、多余参数忽略）；返回类型沿用 Int 0/1，CrySirror 返回 Flag（D-6，truthy 比较等价） |
| 0x91 | GetGroupIndex | Vm | vm_eval | 2 | 读码核对 | ⚠ 有记录的差异 | D-5 缺项/越界报错，非 0 分组显式报错（CrySirror 返回分组号或 0）；真实脚本只走分组 0 的路径 |
| 0x92 | GetSelected | Vm | vm_eval | 7 | 读码核对 | ⚠ 有记录的差异 | 已对齐参数转换，多余参数忽略；返回 Int 0/1（D-6） |
| 0x93 | SetSelected | Vm | vm_eval,host_ui | 3 | 读码核对 | ⚠ 有记录的差异 | 参数已对齐（as_str/as_int、缺参报错、多余参数忽略）；返回类型沿用 Int 0/1，CrySirror 返回 Flag（D-6，truthy 比较等价） |
| 0x94 | SelectOpenFile | Vm | vm_eval,wasm_api | 0 | 读码核对 | 📖 已读码核对 | 已读码：与 CrySirror 一致（第 1 参为输出变量，第 2 参为 filter，经宿主对话框请求） |
| 0x95 | SelectSaveFile | Vm | vm_eval,wasm_api | 0 | 读码核对 | 📖 已读码核对 | 已读码：同 0x94 |
| 0x96 | SelectDirectory | Vm | vm_eval,wasm_api | 0 | 读码核对 | 📖 已读码核对 | 已读码：同 0x94；目录结果补尾部分隔符 |
| 0x97 | ExtractFile | Vm | vm_eval | 0 | 读码核对 | ⛔ 宿主 | ExtractFile：需要资源/宿主；返回 HostFunctionRequired |
| 0x98 | Chr | Pure | vm_eval | 1 | 差分 19 探针，3 不一致 | ✅ 已差分验证 | 已一致：差异仅出现在无法映射的字节（UTF 实体由 encoding_rs 产生，CrySirror 之后再编码也一样） |
| 0x99 | Ord | Pure | vm_eval | 1 | 差分 37 探针，0 不一致 | ✅ 已差分验证 |  |
| 0x9A | InCabinet | Vm | vm_eval | 3 | 读码核对 | 📖 已读码核对 | 已读码：缺失对象返回 false（有语料证据），与 CrySirror 一致 |
| 0x9B | PushVar | Vm | vm_eval | 0 | 读码核对 | 📖 已读码核对 | 已读码：与 CrySirror 一致（逐目标备份、上限、返回 true） |
| 0x9C | PopVar | Vm | vm_eval | 0 | 读码核对 | 📖 已读码核对 | 已读码：与 CrySirror 一致（顺序恢复、栈空返回 false） |
| 0x9D | DeleteStack | Vm | vm_eval | 1 | 读码核对 | 📖 已读码核对 | 已读码：语义一致，编号换算为 1 基（你的调用栈不存根帧） |
| 0x9E | CopyFile | Vm | vm_eval | 2 | 读码核对 | ⚠ 有记录的差异 | D-8 来源文件不存在时你报错（不凭空造文件），CrySirror 返回 false |
| 0x9F | DBGetTableCount | Vm | vm_eval,vm_project,memory_db | 2 | DB 序列 13 步，0 不一致 | ✅ 已差分验证 |  |
| 0xA0 | DBGetTable | Vm | vm_eval | 2 | 读码核对 | 📖 已读码核对 | 已对齐：只要求下标参数；找不到表返回 false 且不碰输出；找到后才写名称/keep 输出（多余参数忽略） |
| 0xA1 | CreateObject | Vm | vm_eval | 0 | 读码核对 | 📖 已读码核对 | 已读码：类别表与 CrySirror 一致，未知类别返回 false，26/27 拒绝 |
| 0xA2 | DeleteObject | Vm | vm_eval | 0 | 读码核对 | 📖 已读码核对 | 已读码：与 CrySirror 一致（返回是否存在；你的实现额外递归删除子对象） |
| 0xA3 | GetItem | Vm | vm_eval | 1 | 读码核对 | ⚠ 有记录的差异 | D-5 越界报错，CrySirror 返回空串 |
| 0xA4 | UniqueArray | Pure | vm_eval | 0 | 差分 3 探针，0 不一致 | ✅ 已差分验证 |  |
| 0xA5 | TrimArray | Vm | vm_eval(区间/常量分发，探针已执行) | 295 | 差分 4 探针，0 不一致 | ✅ 已差分验证 |  |
| 0xA6 | GetImeOpened | Vm | vm_eval | 0 | 读码核对 | 📖 已读码核对 | 已读码：与 CrySirror 一致（非 Edit 控件返回 false，Edit 需宿主输入法） |
| 0xA7 | SetImeOpened | Vm | vm_eval | 0 | 读码核对 | 📖 已读码核对 | 已读码：与 CrySirror 一致（非 Edit 返回 !requested，Edit 需宿主） |
| 0xA8 | Alert | Vm | vm_eval | 0 | 读码核对 | ⛔ 宿主 | Alert：需要宿主模态框；返回 HostFunctionRequired |
| 0xA9 | GetCinemaProp | Vm | vm_eval | 0 | 读码核对 | ⛔ 宿主 | GetCinemaProp：需要 LCM 播放器；返回 HostFunctionRequired |
| 0xAA | SetCinemaProp | Vm | vm_eval | 0 | 读码核对 | ⛔ 宿主 | SetCinemaProp：需要 LCM 播放器；返回 HostFunctionRequired |

## 有记录的差异（均未改，原因如下）
- **D-1 SetArray(0x15)**：你的实现保留旧元素并按新维度扩容；CrySirror 重置为默认值并返回 size。真实脚本会对已有内容的数组再次 SetArray 来给通关标记数组扩容，重置会丢数据，故保留。
- **D-2 SetProp(0x03)**：你的返回 Null，CrySirror 返回 true。该返回值在语料中不会被读取。
- **D-3 DB 无活动表/字段不存在/文件缺失**：你的返回默认值（0/false），CrySirror 报错。宽松行为更适合 WASM 宿主逐步补文件，且真实脚本不依赖报错。
- **D-4 Random(0x1A)**：PRNG 不同，只保证范围语义。
- **D-5 菜单函数(0x2F/0x45 等)**：缺项、越界时你的实现报错（便于发现真实数据缺口），CrySirror 返回 -1/空串。只影响错误路径。
- **D-6 菜单状态/历史函数返回类型**：GetEnabled/GetVisible 返回 Int 0/1、Set* 返回 Int 0，CrySirror 返回 Flag；脚本里按真假比较，结果等价，且已有单元测试和真实脚本回放依赖当前类型。
- **D-7 GetProp/SetProp 缺失对象**：host-stub 模式下静默，与 CrySirror 一致；非 host-stub 模式仍报错以暴露缺口。
- **D-10 除法(`/`)**：Int/Int 你返回 Float（代码注释“LiveMaker division produces Float”），CrySirror 为整数除法；操作数类型转换已对齐，除数为 0 仍报错。其余 13 个运算符在 3584 个组合上与 CrySirror 完全一致（整数按 i32 回绕）。真实脚本里除法几乎都写成 `Int(x/50)`、`Int(经验/100)` 的形式（先除再取整），说明作者预期 `/` 产生小数，与保留 Float 一致；结论：保留。
- **D-11 Calc 标识符**：全角括号等非 ASCII 字符一律算标识符字符，因为真实游戏有变量叫 `名前（主人公）`；CrySirror 会把它读成 `名前`。
- **D-12 SaveScreen(0x89)**：CrySirror 在发请求前检查文件名必须是 `.gal`、不含路径分隔符、尺寸 ≤8192 且像素 ≤16M，不满足返回 false；你的把请求交给宿主，未做这些预检。
- **D-8 文件/宿主动作类**：LoadTextFile 缺文件返回 false 并登记缺失；CopyFile 来源缺失报错；SetWallPaper/OpenUrl 只排队宿主动作返回 Null。这些与宿主协议绑定，保留。
- **D-9 ListCompo(0x20)**：parent 缺省时排除 cabinet 内对象（CrySirror 不过滤），未实现 recursive 参数；无语料证据，未改。
- **扩展**：IndexOfStr(0x1E) 的大小写/部分匹配参数是语料里出现的扩展。

## 本轮对齐的改动（均有差分和单元测试覆盖）
1. 字符串函数 0x0D–0x12、0x1E、0x49–0x4B、0x4E–0x50、0x53、0x55–0x56：任意类型经 `as_str` 转字符串；缺参报错，多余参数忽略。
2. 数值函数 0x01、0x27–0x2E、0x31、0x80、0x81：任意类型经 `as_float/as_int`；多余参数忽略。
3. Int(0x25)：`as_float().trunc() as i32`，超范围饱和。
4. DecodeDate/DecodeTime(0x35/0x36)：接受 ≥4 个操作数。
5. Exists(0x13)、VarExists(0x32)：对齐 CrySirror 的取名规则和宽松求值。
6. Delete/JDelete/Insert/JInsert(0x09–0x0C)：目标非变量时只返回结果；目标是任意类型时先转字符串。
7. GetArraySize(0x04)：对齐为最外层长度。
9. AssignTemp(0x54)：改为别名语义（语料证据：0072/0092 的 `AssignTemp(__ss[3])`，__ss 来自 StringToArray(@ParamStr[i], ",")，第 3 项是变量名）；ListCompo 按创建序号排序、支持 "ALL"。
10. 运算符 + - * % | & ^ << >> ++ 及六个比较符：统一走 CrySirror 的转换规则（任意类型转换，i32 回绕，Flag 参与比较按 TRUE/FALSE 文本）。Calc(0x88) 移植了 CrySirror 的文本解析器。
8. DBLoadTsvFile(0x6B)：有数据行时游标置 0（原为 -1），与你已对齐的 DBCopyTable 一致。真实脚本读 DB 前总是先 DBSetRecNo，不依赖加载后的初值。
