#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""tools/galx.py 回归测试。  python3 tools/test_galx.py [地图样本目录]
样本：raw_gal/**/*.gal（仓库内）+ 可选地图目录（含 外MAP*.gal）。缺文件的项会 SKIP，不会失败。
哈希 = 合成后 RGBA 的 sha256 前 16 位，在人工目视确认过的输出上固定（JPEG 样本不固定哈希，libjpeg 版本不同会变）。"""
import hashlib, sys, unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import galx
from PIL import Image

ROOT = HERE.parent
MAPDIR = Path(sys.argv.pop(1)) if len(sys.argv) > 1 and Path(sys.argv[1]).is_dir() else None

# 名称: (帧数, 总图层数, 每帧合成哈希的 [首帧, 末帧])
PINS = {
    'スカロトール（第三形態）（特殊攻撃）.gal': (7, 16, ['442348d59a56365f', '18a2f78f04a33f1c', '153612bef7bf0ad7', '314ac9b15ee63447', '153612bef7bf0ad7', '18a2f78f04a33f1c', '442348d59a56365f']),
    'サンドワーム.gal': (4, 4, ['bdc3c2c61c76bddc', '4b52f9ed9d9fe7d7', 'bdc3c2c61c76bddc', '099ab4c30ba02704']),
    '文字（レベルアップ）.gal': (8, 8, ['218738c1d6723cac', 'aa52de983961dab1', '7aacb8320c73314f', 'e363c5581c881cdb', '3cca04a7731aa9ea', 'b03fc6ad5928de06', '9f1eb68d3c1a4d96', '6c2017d8491be958']),
    '外MAP.gal': (2, 2, ['af3102f06358490d', 'b68715a15c2b3884']),
    '外MAP01.gal': (2, 12, ['bf19e9b422689e75', '36b8bf8ebde05c5f']),
    '外MAP02.gal': (2, 10, ['fb207a61b4d47751', '1d575f82a3ecaeb9']),
    'menu_bg.gal': (4, 4, '885f25f5d812b465'),
    'メッセージ次のページ.gal': (8, 8, '37cfdb1aa6face1f'),
    'メッセージ続き.gal': (8, 8, '2bc772f981e7a6d9'),
}
JPEG = {"グロス8000.gal": (4, 4), "電光部分.gal": (9, 9), "ロゴ.gal": (21, 21)}


def find(name):
    for base in [ROOT / "raw_gal"] + ([MAPDIR] if MAPDIR else []):
        for p in base.rglob(name):
            return p
    return None


def h16(img):
    return hashlib.sha256(img.tobytes()).hexdigest()[:16]


class GalxTest(unittest.TestCase):
    def test_pinned(self):
        for name, (nf, nl, _first_last) in PINS.items():
            p = find(name)
            if p is None:
                print("SKIP", name)
                continue
            with self.subTest(name):
                g = galx.decode_file(p)
                self.assertEqual(g.n_frames, nf)
                self.assertEqual(sum(len(f.layers) for f in g.frames), nl)

    def test_hashes(self):
        for name, (nf, nl, hs) in PINS.items():
            p = find(name)
            if p is None:
                continue
            g = galx.decode_file(p)
            with self.subTest(name):
                self.assertEqual(h16(g.compose(0)), hs[0] if isinstance(hs, list) else hs)

    def test_jpeg_structure(self):
        for name, (nf, nl) in JPEG.items():
            p = find(name)
            if p is None:
                print("SKIP", name)
                continue
            with self.subTest(name):
                g = galx.decode_file(p)
                self.assertEqual((g.n_frames, sum(len(f.layers) for f in g.frames)), (nf, nl))
                self.assertEqual(g.comp, galx.COMP_JPEG)
                self.assertEqual(g.compose(0).getchannel("A").getextrema(), (255, 255))

    def test_cross_frame_blocks(self):
        # レベルアップ: 8 色の枠違い。全帧が別画像で、形(alpha)は共有されていること。
        p = find("文字（レベルアップ）.gal")
        if p is None:
            self.skipTest("no sample")
        g = galx.decode(p.read_bytes())
        shapes = {g.compose(i).getchannel("A").tobytes() for i in range(g.n_frames)}
        self.assertEqual(len(shapes), 1, "alpha shape must be identical (block refs to frame 0)")
        self.assertEqual(len({h16(g.compose(i)) for i in range(g.n_frames)}), g.n_frames)

    def test_map_layers(self):
        p = find("外MAP01.gal")
        if p is None:
            self.skipTest("no sample")
        g = galx.decode(p.read_bytes())
        self.assertEqual([l.name for l in g.frames[0].layers], ["海A", "崖", "草原", "木", "家", "家2"])
        self.assertEqual([l.visible for l in g.frames[0].layers], [1, 1, 1, 1, 0, 1])
        self.assertNotEqual(h16(g.compose(0)), h16(g.compose(1)))     # 海 A/B 动画帧

    def test_legacy_gale(self):
        # Gale105/106: 每帧图层后有 [i32][n][n*16] 尾部；帧头 colorkey 抠绿底
        p = find("メッセージ続き.gal")
        if p is None:
            self.skipTest("no sample")
        g = galx.decode(p.read_bytes())
        self.assertEqual((g.fmt, g.version, g.n_frames), ("gale", "105", 8))
        self.assertEqual(g.compose(0).getchannel("A").getextrema(), (0, 255))
        px = list(g.compose(0).convert("RGBA").get_flattened_data()) if hasattr(Image.Image, "get_flattened_data") else list(g.compose(0).convert("RGBA").getdata())
        self.assertFalse(any(v[:3] == (0, 255, 0) and v[3] for v in px), "green colorkey must be transparent")

    def test_legacy_trailer_and_alpha(self):
        # Gale106 单帧 JPEG + 独立 alpha 块；帧尾部是两组矩形，必须正好解析到 EOF
        p = find("つづきから.gal")
        if p is None:
            self.skipTest("no sample")
        g = galx.decode(p.read_bytes())
        self.assertEqual((g.fmt, g.version, g.n_frames, g.comp), ("gale", "106", 1, galx.COMP_JPEG))
        self.assertEqual([len(r) for r in g.frames[0].rects], [4, 2])
        lo, hi = g.compose(0).getchannel("A").getextrema()
        self.assertEqual((lo, hi), (0, 255))

    def test_all_legacy_samples_decode(self):
        n = 0
        for name in ("ロゴ.gal", "menu_bg.gal", "メニューチェック.gal", "はじめから.gal", "オプション.gal",
                     "ゲーム終了.gal", "シーンセレクト.gal", "つづきからON.gal"):
            p = find(name)
            if p is not None:
                galx.decode(p.read_bytes())
                n += 1
        if n == 0:
            self.skipTest("no samples")

    def test_bad_input(self):
        for bad in (b"", b"PNG\x00", b"GaleX200\x10\x00\x00\x00zzzz"):
            with self.assertRaises(galx.GalError):
                galx.decode(bad)


if __name__ == "__main__":
    unittest.main(verbosity=1)
