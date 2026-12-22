import re, os
src = os.path.expanduser("~/pylivemaker/src/livemaker/lsb/core.py")
L = open(src, encoding="utf-8").read().split("\n")
idx = next(i for i, l in enumerate(L) if re.match(r"\s+ArrayToString\s*=\s*0x1C", l))
s = idx
while not re.match(r"class\s", L[s]):
    s -= 1
print("source class:", L[s].strip())
items = []
for l in L[s + 1:]:
    if re.match(r"class\s", l):
        break
    m = re.match(r"\s+(\w+)\s*=\s*(0x[0-9A-Fa-f]+|\d+)\s*(#.*)?$", l)
    if m:
        v = int(m.group(2), 0)
        if v < 256:
            items.append((v, m.group(1)))
items.sort()
known = {0x02,0x04,0x05,0x06,0x07,0x08,0x13,0x14,0x15,0x1C,0x32,0x42,0x51,0x7E,0x7F,0x85,0x8A}
with open("src/func_table.rs", "w") as f:
    f.write("//! 由 tools/gen_func_table.py 从 pylivemaker core.py 生成，勿手改\n")
    f.write("pub const FUNC_NAMES: &[(u8, &str)] = &[\n")
    for v, n in items:
        f.write(f'    (0x{v:02X}, "{n}"),\n')
    f.write("];\n\npub fn func_name(id: u8) -> Option<&'static str> {\n")
    f.write("    FUNC_NAMES.iter().find(|(i, _)| *i == id).map(|(_, n)| *n)\n}\n")
with open("docs/function-matrix-B.md", "w") as f:
    f.write("# 矩阵 B：FUNC_* 全表（来源 pylivemaker core.py）\n\n| id | 名称 | 状态 |\n|---|---|---|\n")
    for v, n in items:
        f.write(f"| 0x{v:02X} | {n} | {'✅' if v in known else '❌'} |\n")
print("total:", len(items), " implemented-known:", len([1 for v, _ in items if v in known]))
names = dict(items)
print("known ids missing from table:", [hex(k) for k in known if k not in names])
print("known id -> name:", {hex(k): names.get(k) for k in sorted(known)})
