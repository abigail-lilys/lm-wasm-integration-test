import sys, re
p = "/storage/emulated/0/0loli/Fairyland Hunter Legend/妖精ハンター伝説.exe"
d = open(p, "rb").read()
names = [b"AddDelimiter", b"IsDelimiter", b"StrToIntDef", b"ArrayToString", b"GetArraySize", b"VarExists"]
for n in names:
    for m in re.finditer(re.escape(n), d, re.I):
        o = m.start()
        chunk = d[max(0, o-300):o+500]
        parts = [x.decode("cp932", "replace") for x in chunk.split(b"\x00") if x]
        print(f"== {n.decode()} @ {o:#x}")
        print(" | ".join(parts)[:900])
        break
