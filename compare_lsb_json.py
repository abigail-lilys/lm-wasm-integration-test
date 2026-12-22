import json
import sys
from pathlib import Path

IGNORE_KEYS = {
    "text",          # CP932 decoded display text
    "func_name",     # function enum display name, numeric ID is compared
    "sha256",
    "file_size",
    "start_offset",
    "end_offset",
}

def load_dir(path):
    result = {}
    for p in sorted(Path(path).glob("*.json")):
        try:
            data = json.loads(p.read_text(encoding="utf-8"))
        except Exception as e:
            print(f"[JSON ERROR] {p}: {e}")
            continue

        key = data.get("file")
        if not key:
            print(f"[NO FILE KEY] {p}")
            continue

        if key in result:
            print(f"[DUPLICATE FILE KEY] {key}")
        result[key] = data

    return result

def canonical(value, path="$"):
    if isinstance(value, dict):
        out = {}
        for k, v in value.items():
            if k in IGNORE_KEYS:
                continue
            out[k] = canonical(v, f"{path}.{k}")
        return out

    if isinstance(value, list):
        return [
            canonical(v, f"{path}[{i}]")
            for i, v in enumerate(value)
        ]

    return value

def first_diff(a, b, path="$"):
    if type(a) is not type(b):
        return path, f"type mismatch: {type(a).__name__} != {type(b).__name__}"

    if isinstance(a, dict):
        keys = sorted(set(a) | set(b))
        for k in keys:
            if k not in a:
                return f"{path}.{k}", "missing in Python"
            if k not in b:
                return f"{path}.{k}", "missing in Rust"
            diff = first_diff(a[k], b[k], f"{path}.{k}")
            if diff:
                return diff
        return None

    if isinstance(a, list):
        if len(a) != len(b):
            return path, f"array length mismatch: Python={len(a)} Rust={len(b)}"
        for i, (x, y) in enumerate(zip(a, b)):
            diff = first_diff(x, y, f"{path}[{i}]")
            if diff:
                return diff
        return None

    if a != b:
        return path, f"Python={a!r} Rust={b!r}"

    return None

def main():
    if len(sys.argv) != 3:
        print("Usage: python compare_lsb_json.py PYTHON_JSON_DIR RUST_JSON_DIR")
        raise SystemExit(2)

    py = load_dir(sys.argv[1])
    rs = load_dir(sys.argv[2])

    print("Python JSON files:", len(py))
    print("Rust JSON files:  ", len(rs))

    py_names = set(py)
    rs_names = set(rs)

    only_py = sorted(py_names - rs_names)
    only_rs = sorted(rs_names - py_names)

    if only_py:
        print("\n[ONLY PYTHON]")
        for name in only_py[:20]:
            print(" ", name)

    if only_rs:
        print("\n[ONLY RUST]")
        for name in only_rs[:20]:
            print(" ", name)

    common = sorted(py_names & rs_names)
    passed = 0
    failed = 0
    total_commands = 0
    differences = []

    for name in common:
        a = py[name]
        b = rs[name]

        # Compare metadata separately from command arrays.
        for key in (
            "version",
            "flags",
            "command_count",
            "command_params",
        ):
            if key not in a or key not in b:
                differences.append((name, f"$.{key}", "metadata missing"))
                failed += 1
                break

            diff = first_diff(
                canonical(a[key]),
                canonical(b[key]),
                f"$.{key}",
            )
            if diff:
                differences.append((name, diff[0], diff[1]))
                failed += 1
                break
        else:
            ac = a.get("commands", [])
            bc = b.get("commands", [])
            total_commands += len(ac)

            diff = first_diff(
                canonical(ac),
                canonical(bc),
                "$.commands",
            )

            if diff:
                differences.append((name, diff[0], diff[1]))
                failed += 1
            else:
                passed += 1

    print("\n========== DIFFERENTIAL SUMMARY ==========")
    print("Common files:       ", len(common))
    print("Files passed:       ", passed)
    print("Files with mismatch:", failed)
    print("Commands in Python: ", total_commands)
    print("Only Python:        ", len(only_py))
    print("Only Rust:          ", len(only_rs))

    if differences:
        print("\n========== FIRST DIFFERENCES ==========")
        for name, path, message in differences[:30]:
            print(f"\n[DIFF] {name}")
            print("Path:", path)
            print("Why: ", message)

    if failed or only_py or only_rs:
        raise SystemExit(1)

    print("\nALL COMPARED FILES PASSED")

if __name__ == "__main__":
    main()
