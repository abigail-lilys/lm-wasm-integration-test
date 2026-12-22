# crys-diff：与 CrySirror 的差分测试
ref/ 是把 CrySirror 中不依赖宿主的模块（expr/value/lsb/tpword/width/db）编成的参考库。
probe / probe_db 读 JSON 探针并输出结果；本项目 examples/diff_probe.rs、diff_db.rs 对同一批探针输出同格式结果；compare*.py / cmp_ops.py 比对。
探针：普通函数 2447、DB 序列 34 条（420 步）、Calc 80、运算符×类型 3584。
