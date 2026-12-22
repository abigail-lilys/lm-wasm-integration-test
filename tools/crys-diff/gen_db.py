import json
S=lambda v:{"t":"s","v":v}; I=lambda v:{"t":"i","v":v}; F=lambda v:{"t":"f","v":v}; B=lambda v:{"t":"b","v":v}
A=lambda *xs:{"t":"a","v":list(xs)}
def st(func,*args,tsv=None):
    d={"func":func,"args":list(args)}
    if tsv is not None: d["tsv"]=tsv
    return d
TSV="ID int\tname cha 20\tscore float\tok bool\n1\tあ\t1.5\t1\n2\tい\t2.5\t0\n3\tう\t0.25\tTRUE\n10\tAbc\t-1\tfalse\n"
TSV2="id\tgrp\tv\n1\tEast\told\n2\tEast\told\n3\tWest\told\n"
def base(name="t"): return [st(0x57,S(name),B(False)),st(0x6B,S("x.tsv"),tsv=TSV)]
Q=[]
def seq(tag,steps): Q.append({"id":f"d{len(Q):03d}_{tag}","steps":steps})
# basics
seq("create",[st(0x57,S("a")),st(0x7A),st(0x9F),st(0x57,S("a"),B(True)),st(0x9F),st(0x58,S("zz")),st(0x58,S("a")),st(0x7A)])
seq("create_keep",[st(0x57,S("a"),B(True)),st(0x57,S("b")),st(0x9F),st(0x75),st(0x9F),st(0x7A),st(0x75,S("a")),st(0x9F),st(0x75,S("a")),st(0x75)])
seq("addfield",[st(0x57,S("a")),st(0x59,S("f1"),I(1)),st(0x59,S("f1"),I(1)),st(0x59,S("f2"),I(4),I(30)),st(0x59,S("f3"),I(9)),st(0x59,S("f4"),I(2)),st(0x59,S("f5"),I(3)),st(0x5B,I(1),S("x"),F(1.5),B(True)),st(0x5D,S("f1")),st(0x63,S("f2")),st(0x5F,S("f4")),st(0x61,S("f5")),st(0x65),st(0x7B)])
seq("noactive",[st(0x65),st(0x7B),st(0x7A),st(0x5D,S("f")),st(0x5A,I(0)),st(0x66),st(0x5B,I(1)),st(0x5C),st(0x6A,S("a"),I(1)),st(0x79,A(S("a"))),st(0x78),st(0x7C),st(0x9F),st(0x74,S("a")),st(0x75),st(0x6B,S("x.tsv"),tsv=TSV)])
seq("tsv_read",base()+[st(0x65),st(0x7B),st(0x5D,S("ID")),st(0x63,S("name")),st(0x5F,S("score")),st(0x61,S("ok")),st(0x5D,S("name")),st(0x5D,S("nope")),st(0x66),st(0x68),st(0x68),st(0x68),st(0x68),st(0x7B),st(0x69),st(0x67),st(0x7B),st(0x69),st(0x69),st(0x69),st(0x69),st(0x7B)])
seq("tsv_crlf",[st(0x57,S("t")),st(0x6B,S("x.tsv"),tsv="ID\t名前 cha 20\r\n1\tあ\r\n2\tい\r\n\r\n"),st(0x65),st(0x63,S("名前")),st(0x68),st(0x63,S("名前")),st(0x7B)])
seq("tsv_empty",[st(0x57,S("t")),st(0x6B,S("x.tsv"),tsv="a\tb\n"),st(0x65),st(0x7B),st(0x63,S("a")),st(0x66),st(0x5A,I(0))])
seq("tsv_short_rows",[st(0x57,S("t")),st(0x6B,S("x.tsv"),tsv="a\tb\tc\n1\n2\t3\n4\t5\t6\t7\n"),st(0x65),st(0x63,S("c")),st(0x68),st(0x63,S("b")),st(0x68),st(0x63,S("c"))])
seq("tsv_missing_file",[st(0x57,S("t")),st(0x6B,S("nofile.tsv")),st(0x65)])
seq("setrecno",base()+[st(0x5A,I(2)),st(0x7B),st(0x5A,I(9)),st(0x7B),st(0x5A,I(-1)),st(0x7B),st(0x5A,S("1")),st(0x7B),st(0x5A,F(2.9)),st(0x7B),st(0x5A,B(True)),st(0x7B),st(0x5A,S("abc")),st(0x7B)])
seq("set_values",base()+[st(0x64,S("name"),S("XX")),st(0x63,S("name")),st(0x5E,S("ID"),I(99)),st(0x5D,S("ID")),st(0x60,S("score"),F(7.25)),st(0x5F,S("score")),st(0x62,S("ok"),B(True)),st(0x61,S("ok")),st(0x64,S("nope"),S("x")),st(0x5E,S("ID"),F(3.7)),st(0x63,S("ID")),st(0x64,S("name")),st(0x64)])
seq("set_no_record",[st(0x57,S("t")),st(0x59,S("f"),I(4)),st(0x64,S("f"),S("x")),st(0x63,S("f")),st(0x5D,S("f")),st(0x5A,I(0))])
seq("insert_delete",base()+[st(0x5B,I(7),S("zz"),F(9.5),B(True)),st(0x65),st(0x7B),st(0x5D,S("ID")),st(0x5B),st(0x65),st(0x63,S("name")),st(0x5D,S("ID")),st(0x5B,S("x"),S("y"),S("z"),S("w"),S("extra")),st(0x5D,S("ID")),st(0x63,S("ok")),st(0x5C),st(0x65),st(0x7B),st(0x5C),st(0x5C),st(0x5C),st(0x5C),st(0x5C),st(0x5C),st(0x65),st(0x7B),st(0x5C)])
seq("delete_middle",base()+[st(0x5A,I(1)),st(0x5C),st(0x7B),st(0x5D,S("ID")),st(0x5A,I(0)),st(0x5C),st(0x7B),st(0x5D,S("ID"))])
seq("locate",base()+[st(0x6A,S("ID"),I(3)),st(0x7B),st(0x6A,S("ID"),I(77)),st(0x7B),st(0x6A,S("name"),S("abc")),st(0x6A,S("name"),S("abc"),B(True)),st(0x7B),st(0x6A,S("name"),S("Ab"),B(False),B(True)),st(0x6A,S("name"),S("Ab"),B(True),B(True)),st(0x7B),st(0x6A,A(S("ID"),S("name")),A(I(2),S("い"))),st(0x7B),st(0x6A,A(S("ID"),S("name")),A(I(2),S("う"))),st(0x6A,A(S("ID")),A(I(1),I(2))),st(0x6A,S("zz"),I(1)),st(0x6A),st(0x6A,S("ID")),st(0x6A,S("ok"),S("1")),st(0x7B),st(0x6A,S("ID"),I(1),B(False),B(True)),st(0x7B)])
seq("locate_partial_prefix",base()+[st(0x6A,S("ID"),S("1"),B(False),B(True)),st(0x7B),st(0x6A,S("ID"),I(1),B(False),B(False)),st(0x7B)])
seq("sort_str",base()+[st(0x79,A(S("name"))),st(0x63,S("name")),st(0x68),st(0x63,S("name")),st(0x68),st(0x63,S("name")),st(0x68),st(0x63,S("name")),st(0x7B)])
seq("sort_int_rev",base()+[st(0x79,A(S("ID")),A(B(True))),st(0x5D,S("ID")),st(0x7B),st(0x66),st(0x5D,S("ID")),st(0x68),st(0x5D,S("ID"))])
seq("sort_scalar",base()+[st(0x79,S("ID")),st(0x5D,S("ID")),st(0x79,S("ID"),B(True)),st(0x66),st(0x5D,S("ID")),st(0x79,S("score"),B(True)),st(0x66),st(0x5F,S("score")),st(0x79,S("ok")),st(0x66),st(0x61,S("ok"))])
seq("sort_compound",[st(0x57,S("s")),st(0x6B,S("x.tsv"),tsv="hp int\tmp float\n10\t2.5\n2\t1.25\n2\t3.5\n"),st(0x79,A(S("hp"),S("mp")),A(B(False),B(True))),st(0x5F,S("mp")),st(0x68),st(0x5F,S("mp")),st(0x68),st(0x5F,S("mp"))])
seq("sort_bad",base()+[st(0x79,A(S("nofield"))),st(0x79),st(0x7B)])
seq("direct_get",[st(0x57,S("t")),st(0x6B,S("x.tsv"),tsv=TSV),st(0x57,S("u")),st(0x6B,S("x.tsv"),tsv=TSV2),
    st(0x6C,S("t"),S("name"),S("い"),B(False),B(False),S("ID"),I(-1)),st(0x72,S("t"),S("ID"),I(3),B(False),B(False),S("name"),S("none")),
    st(0x72,S("t"),S("ID"),I(77),B(False),B(False),S("name"),S("none")),st(0x6C,S("t"),S("ID"),I(77),B(False),B(False),S("ID"),I(-5)),
    st(0x6E,S("t"),S("ID"),I(2),B(False),B(False),S("score"),F(9.0)),st(0x70,S("t"),S("ID"),I(1),B(False),B(False),S("ok"),B(False)),
    st(0x72,S("zz"),S("ID"),I(3),B(False),B(False),S("name"),S("dflt")),st(0x72,S("t"),S("ID"),I(3),B(False),B(False),S("nofield"),S("dflt")),
    st(0x72,S("t"),S("name"),S("abc"),B(True),B(False),S("ID"),S("")),st(0x6C,S("t"),S("name"),S("Ab"),B(True),B(True),S("ID"),I(0)),
    st(0x72,S("t"),A(S("ID"),S("name")),A(I(2),S("い")),B(False),B(False),S("score"),S("")),
    st(0x72,S("t"),S("ID"),I(3),B(False),B(False),S("name")),st(0x72,S("t"),S("ID"),I(3)),st(0x7A),st(0x7B)])
seq("direct_set",[st(0x57,S("t")),st(0x6B,S("x.tsv"),tsv=TSV),
    st(0x6D,S("t"),S("ID"),I(2),B(False),B(False),S("score"),I(5)),st(0x5A,I(1)),st(0x5F,S("score")),
    st(0x6F,S("t"),S("ID"),I(2),B(False),B(False),S("score"),F(2.75)),st(0x5F,S("score")),
    st(0x73,S("t"),S("ID"),I(2),B(False),B(False),S("name"),S("ZZ")),st(0x63,S("name")),
    st(0x71,S("t"),S("ID"),I(2),B(False),B(False),S("ok"),B(True)),st(0x63,S("ok")),
    st(0x71,S("t"),S("ID"),I(2),B(False),B(False),S("ok"),S("false")),st(0x63,S("ok")),
    st(0x6D,S("t"),S("ID"),I(2),B(False),B(False),S("ID"),S("77")),st(0x63,S("ID")),
    st(0x73,S("t"),S("ID"),I(99),B(False),B(False),S("name"),S("q")),st(0x73,S("zz"),S("ID"),I(1),B(False),B(False),S("name"),S("q")),
    st(0x73,S("t"),S("ID"),I(1),B(False),B(False),S("name")),st(0x7B)])
seq("copytable",[st(0x57,S("src")),st(0x6B,S("x.tsv"),tsv=TSV),st(0x57,S("dst")),st(0x74,S("src")),st(0x7A),st(0x65),st(0x7B),st(0x58,S("src")),st(0x74,S("dst")),st(0x58,S("dst")),st(0x65),st(0x63,S("name")),st(0x74,S("nope")),st(0x74),
    st(0x58,S("src")),st(0x74,S("dst"),S("ID"),I(2)),st(0x58,S("dst")),st(0x65),st(0x7B),st(0x63,S("name")),st(0x58,S("src")),st(0x74,S("dst"),S("ID"),I(99)),st(0x58,S("dst")),st(0x65),st(0x7B)])
seq("inserttable",[st(0x57,S("src")),st(0x6B,S("x.tsv"),tsv=TSV),st(0x57,S("dst")),st(0x76,S("src")),st(0x65),st(0x7B),st(0x76,S("src")),st(0x65),st(0x58,S("src")),st(0x57,S("o")),st(0x6B,S("x.tsv"),tsv=TSV2),st(0x58,S("dst")),st(0x76,S("o")),st(0x65),st(0x76,S("src"),S("ID"),I(1)),st(0x65),st(0x76,S("nope")),st(0x76,S("dst")),st(0x65)])
seq("copyrecord",[st(0x57,S("src")),st(0x6B,S("x.tsv"),tsv=TSV),st(0x57,S("dst")),st(0x58,S("src")),st(0x5A,I(2)),st(0x77,S("dst")),st(0x58,S("dst")),st(0x65),st(0x5D,S("ID")),st(0x58,S("src")),st(0x5A,I(0)),st(0x77,S("dst")),st(0x58,S("dst")),st(0x65),st(0x7B),st(0x58,S("src")),st(0x78),st(0x9F),st(0x77,S("dst"))])
seq("cleartable",base()+[st(0x57,S("b")),st(0x9F),st(0x78),st(0x9F),st(0x7A),st(0x65),st(0x7B)])
seq("clearrecord",base()+[st(0x57,S("b")),st(0x7C,S("t")),st(0x65,S("t")),st(0x65,S("b")),st(0x7B,S("t")),st(0x7C),st(0x7C,S("zz")),st(0x65,S("zz")),st(0x7B,S("zz")),st(0x7B)])
seq("recordcount_named",base()+[st(0x57,S("b")),st(0x65,S("t")),st(0x65,S("b")),st(0x65,S("zz")),st(0x7B,S("t")),st(0x7B,S("zz")),st(0x65),st(0x7B)])
seq("deletetable_active",[st(0x57,S("a")),st(0x57,S("b")),st(0x57,S("c")),st(0x58,S("b")),st(0x75),st(0x7A),st(0x9F),st(0x58,S("c")),st(0x75,S("a")),st(0x7A),st(0x75,S("c")),st(0x7A),st(0x9F)])
seq("getactive_empty",[st(0x7A),st(0x9F)])
seq("recreate_table",base()+[st(0x57,S("t")),st(0x65),st(0x9F),st(0x7B),st(0x59,S("n"),I(1)),st(0x65)])
seq("find_empty",[st(0x57,S("t")),st(0x66),st(0x67),st(0x68),st(0x69),st(0x7B)])
seq("tsv_types",[st(0x57,S("t")),st(0x6B,S("x.tsv"),tsv="a int\tb float\tc bool\td\te text 5\n 12 \t 1.5\tyes\tx\ty\n$1F\t2e2\t0\t\t\n3.9\tabc\tTRUE\t\t\n"),
    st(0x5D,S("a")),st(0x5F,S("b")),st(0x61,S("c")),st(0x63,S("a")),st(0x68),st(0x5D,S("a")),st(0x5F,S("b")),st(0x61,S("c")),st(0x68),st(0x5D,S("a")),st(0x5F,S("b")),st(0x61,S("c")),st(0x5B,S("1.9"),S("x"),I(5),I(2),I(3))])
json.dump(Q,open('db_seqs.json','w'),ensure_ascii=False)
print(len(Q),"sequences")
