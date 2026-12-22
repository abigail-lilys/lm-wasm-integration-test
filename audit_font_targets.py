import json, struct, pathlib

m = json.load(open("testdata/lsb_manifest.json", encoding="utf-8"))
target = bytes.fromhex(m[65]["basename_cp932_hex"])
target_no_ext = target[:-4] if target.lower().endswith(b".lsb") else target

print("target basename hex:", target.hex().upper())
print("target basename without extension:", target_no_ext.hex().upper())

# Search raw extracted LSB bytes as a preliminary locator.
# This does not parse command boundaries; Rust audit below is authoritative.
for e in m:
    p = pathlib.Path("testdata/lsb") / e["extracted_filename"]
    data = p.read_bytes()
    if target in data or target_no_ext in data:
        print("RAW HIT:", e["archive_index"], e["archive_path"],
              "full=", data.count(target), "no_ext=", data.count(target_no_ext))
