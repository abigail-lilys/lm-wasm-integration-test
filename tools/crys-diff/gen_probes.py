import json, itertools
S=lambda v:{"t":"s","v":v}; I=lambda v:{"t":"i","v":v}; F=lambda v:{"t":"f","v":v}; B=lambda v:{"t":"b","v":v}; V=lambda v:{"t":"v","v":v}
A=lambda *xs:{"t":"a","v":list(xs)}
P=[]
def add(func,args,vars=None,tag=""):
    P.append({"id":f"p{len(P):05d}","func":func,"args":args,"vars":vars or {},"tag":tag})
strs=["","abc","  abc  ","ABCdef","あいう","ＡＢＣ１２３","ｱｲｳ ｶﾞ","ソース","表示 x","a,b,,c","12","-7","$1F","3.9","1e2","abc12","TRUE","0"]
ints=[0,1,2,3,-1,5,100,255,-255,70000]
fl=[0.0,1.5,-2.5,0.5,100.0,3.14159]
# unary-string
for f in (0x05,0x06,0x11,0x12,0x40,0x49,0x4A,0x4B,0x4C,0x4D,0x4F,0x55,0x56,0x99,0x25,0x26,0x30,0x31,0x14,0x00):
    for s in strs: add(f,[S(s)])
    for i in ints: add(f,[I(i)])
    for x in fl: add(f,[F(x)])
    add(f,[B(True)]); add(f,[B(False)]); add(f,[])
# trig & friends
for f in (0x27,0x28,0x29,0x2A,0x2B,0x2C):
    for x in fl+[1.0,-1.0,2.0]: add(f,[F(x)])
    add(f,[I(1)]); add(f,[S("0.5")]); add(f,[])
for f in (0x2D,0x2E,0x7E,0x7F,0x80,0x81):
    for a,b in itertools.product([I(0),I(3),I(-4),F(1.5),F(-2.5),S("7"),S("x"),B(True)],repeat=2): add(f,[a,b])
    add(f,[I(1)]); add(f,[])
# IntToStr / IntToHex
for f in (0x00,0x01):
    for i in ints: add(f,[I(i)]); add(f,[I(i),I(4)]); add(f,[I(i),I(0)]); add(f,[I(i),I(-2)]); add(f,[I(i),I(20)])
    add(f,[F(3.7)]); add(f,[S("12")]); add(f,[S("abc")])
# copy / delete / insert / pos families (strings are by-value except Delete/Insert by ref var)
for f in (0x07,0x08):
    for s in ["abcdef","あいうえお","ＡＢＣ１２","ソース表示","aあb","" ]:
        for i,c in [(1,2),(0,2),(-1,3),(2,100),(3,0),(3,-1),(7,1),(2,2),(1,1000)]: add(f,[S(s),I(i),I(c)])
    add(f,[S("abc"),I(1)]); add(f,[S("abc")]); add(f,[I(12345),I(2),I(2)])
for f in (0x09,0x0A):
    for s in ["abcdef","あいうえお","ソース表示","aあb"]:
        for i,c in [(1,2),(0,2),(-1,3),(2,100),(3,0),(3,-1),(9,1),(2,2),(4,1)]: add(f,[V("T"),I(i),I(c)],{"T":S(s)})
    add(f,[S("abc"),I(1),I(1)]); add(f,[V("T"),I(1)],{"T":S("abc")}); add(f,[V("T"),I(1),I(1)],{"T":I(12345)})
for f in (0x0B,0x0C):
    for s in ["abcdef","あいうえお","ソース"]:
        for sub in ["X","ＸＹ",""]:
            for i in (1,0,-1,3,99,7): add(f,[S(sub),V("T"),I(i)],{"T":S(s)})
    add(f,[S("x"),I(1),I(1)]); add(f,[V("T")],{"T":S("a")})
for f in (0x0D,0x0E):
    for a,b in itertools.product(["","a","A","abc","ABC","abd","あ","ア","a b","10","9"],repeat=2): add(f,[S(a),S(b)])
    add(f,[I(1),I(2)]); add(f,[S("a")])
for f in (0x0F,0x10):
    for sub,s in [("b","abc"),("c","abcabc"),("","abc"),("abc","ab"),("い","あいう"),("ー","ソース"),("\\","ソ\\x"),("ｳ","ｱｲｳ"),("B","abc"),("1","1231")]: add(f,[S(sub),S(s)])
    add(f,[S("a")]); add(f,[I(2),I(123)])
# IndexOfStr / arrays
arrs={"A":A(S("x"),S("y"),S("z")),"E":A(),"N":A(I(1),I(2),I(3)),"M":A(S("x"),S(""),S("y"),S(""))}
for f,args in [(0x04,[V("A")]),(0x04,[V("E")]),(0x04,[V("N")]),(0x04,[V("S")]),(0x04,[V("A"),I(0)]),(0x04,[V("A"),I(1)]),(0x04,[S("")]),(0x04,[S("abc")]),(0x04,[I(5)])]:
    add(f,args,{**arrs,"S":S("hello")})
for f,args in [(0x1C,[V("A")]),(0x1C,[V("A"),S(",")]),(0x1C,[V("A"),S("")]),(0x1C,[V("N"),S("-")]),(0x1C,[V("E")]),(0x1C,[V("S")]),(0x1C,[S("q"),S(",")]),(0x1C,[V("A"),I(1)]),(0x1C,[]),
              (0x1E,[V("A"),S("y")]),(0x1E,[V("A"),S("q")]),(0x1E,[V("N"),I(2)]),(0x1E,[V("E"),S("a")]),(0x1E,[V("A")]),
              (0x42,[V("A"),S("w")]),(0x42,[V("A"),V("N")]),(0x42,[V("E"),S("w")]),(0x42,[V("S"),S("w")]),(0x42,[V("A")]),(0x42,[V("U"),S("w")]),
              (0x43,[V("A"),I(1),S("w")]),(0x43,[V("A"),I(0),S("w")]),(0x43,[V("A"),I(9),S("w")]),(0x43,[V("A"),I(-1),S("w")]),(0x43,[V("A"),I(1)]),(0x43,[V("E"),I(0),S("w")]),
              (0x44,[V("A"),I(1)]),(0x44,[V("A"),I(1),I(5)]),(0x44,[V("A"),I(0),I(2)]),(0x44,[V("A"),I(9)]),(0x44,[V("A"),I(1),I(-1)]),(0x44,[V("A"),I(-1),I(1)]),(0x44,[V("E"),I(0)]),
              (0xA5,[V("M")]),(0xA5,[V("A")]),(0xA5,[V("E")]),(0xA5,[V("S")]),
              (0x15,[V("U"),I(3)]),(0x15,[V("A"),I(2)]),(0x15,[V("A"),I(0)]),(0x15,[V("A"),I(-1)]),(0x15,[V("A")]),
              (0x16,[V("A"),S("k")]),(0x16,[V("E"),S("k")]),(0x16,[V("S"),I(3)]),(0x16,[V("A")]),
              (0x17,[V("U"),V("A")]),(0x17,[V("A"),S("s")]),(0x46,[V("U"),V("A")]),(0x46,[V("A"),V("N")]),(0x46,[V("A")]),
              (0x1D,[S("a,b,c"),V("U"),S(",")]),(0x1D,[S("a\r\nb"),V("U")]),(0x1D,[S(""),V("U"),S(",")]),(0x1D,[S("a,,b"),V("U"),S(",")]),(0x1D,[S("a,b"),V("U"),S("")]),(0x1D,[S("a"),V("A"),S(",")]),(0x1D,[S("a::b"),V("U"),S("::")]),
              (0x1F,[V("A")]),(0xA4,[V("A")]),(0x1F,[V("L")]),(0xA4,[V("L")]),(0x1F,[V("M")]),(0xA4,[V("M")]),(0x1F,[V("N")]),
              (0x85,[S("a"),S(",")]),(0x85,[S(""),S(",")]),(0x85,[S("a,"),S(",")]),(0x85,[S("a"),S("")]),(0x85,[S("a")]),(0x85,[S("a\\"),S("\\")]),
              ]:
    add(f,args,{**arrs,"S":S("hello"),"L":A(S("b"),S("a"),S("b"),S("C"),S("a"),S("c"))})
for f in (0x4E,):
    for s in ["a\\","a/","a","","a:","\\"]: add(f,[S(s)]); add(f,[S(s),I(1)]); add(f,[S(s),I(2)])
for f in (0x4E,):
    pass
for s in ["C:\\a\\b.txt","a/b.txt","b.txt","","dir\\","a.b.c","C:b","あ\\い.png","\\\\srv\\x"]:
    for f in (0x4B,0x4C,0x4D,0x4F): add(f,[S(s)])
    for ext in ["gal",".gal","","x.y"]: add(0x50,[S(s),S(ext)])
for d,s,i in [(",",  "a,b",2),(",","a,b",1),(",","a,b",3),(",","a,b",0),(",","a,b",-1),("、","あ、い",3),("、","あ、い",2),("ソ","ソx",2),("\\","ソx",2),("ab","abc",1),("","abc",1)]: add(0x51,[S(d),S(s),I(i)])
add(0x51,[S("a")]); add(0x51,[S("a"),S("b")])
for n,c in [("a",3),("ab",2),("あ",2),("",3),("a",0),("a",-1),("a",70000),("ａ",2)]: add(0x52,[S(n),I(c)])
add(0x52,[S("a")]); add(0x52,[I(5),I(3)])
for t,o,n,fl in [("abcabc","b","X",(False,False)),("abcabc","b","X",(True,False)),("abcABC","b","X",(True,True)),("abcABC","B","X",(False,True)),("あいあい","あ","か",(True,False)),("abc","","X",(True,False)),("aaa","aa","b",(True,False)),("ＡＢＣ","ａ","X",(True,True)),("abc","b","",(True,False)),("ABC","b","x",(True,True))]:
    add(0x53,[S(t),S(o),S(n),B(fl[0]),B(fl[1])]); add(0x53,[S(t),S(o),S(n),I(int(fl[0])+2*int(fl[1]))])
add(0x53,[S("abc"),S("b"),S("X")]); add(0x53,[S("abc"),S("b")]); add(0x53,[S("abc"),S("b"),S("X"),B(True)])
for s in strs+["ｱﾞ","ｶﾞｷﾞ","ｶﾞ","ｳﾞ","ﾊﾟ","～","−","￥","ｰ","ｧ"]:
    for f in (0x55,0x56): add(f,[S(s)])
for s,d in [("12","5"),("x","5"),("","7"),("-3","0"),("$ff","0"),("1e3","0"),("3.9","0"),(" 12 ","0"),("0x10","0"),("99999999999","0"),("12abc","0"),("+5","0")]:
    add(0x8A,[S(s),I(int(d))]); add(0x8B,[S(s),F(float(d)+0.5)])
add(0x8A,[S("12")]); add(0x8A,[I(12),I(3)]); add(0x8B,[S("2.5")]); add(0x8B,[S("1e2"),F(0)]); add(0x8B,[S(" 2.5 "),F(0)]); add(0x8B,[S(",5"),F(1)]); add(0x8B,[S("5."),F(1)]); add(0x8B,[S(".5"),F(1)]); add(0x8B,[S("inf"),F(1)])
for c in [0,1,65,97,255,256,0x82a0,0x8140,0x3042,-1,0x10000,128,0xA1,0xDF,0xFFFF,300]: add(0x98,[I(c)])
add(0x98,[S("65")]); add(0x98,[F(66.9)]); add(0x98,[])
# date family
for x in [0.0,1.0,36526.0,43000.5,43000.99999,-1.5,25569.25,2958465.0,0.99999,59000.123456,3999999.0,4000000.0,-700000.0]:
    for f in range(0x35,0x40): add(f,[F(x)])
for f in (0x35,0x36): add(f,[F(43000.5),V("a"),V("b"),V("c")],{"a":I(0),"b":I(0),"c":I(0)}); add(f,[F(43000.5),V("a"),V("b"),V("c"),V("d")],{"a":I(0),"b":I(0),"c":I(0),"d":I(0)})
for y,m,d in [(2020,2,29),(2021,2,29),(1899,12,30),(1900,1,1),(2000,13,1),(2000,0,1),(0,1,1),(9999,12,31),(1,1,1),(1899,12,29),(-1,1,1)]: add(0x33,[I(y),I(m),I(d)])
for h,m,s in [(0,0,0),(12,0,0),(23,59,59),(24,0,0),(1,60,0),(0,0,60),(-1,0,0)]: add(0x34,[I(h),I(m),I(s)])
add(0x33,[I(2000),I(1)]); add(0x34,[I(1)]); add(0x33,[S("2000"),S("1"),S("2")]); add(0x37,[S("43000")]); add(0x37,[]);
# Random
for n in (None,0,1,10,-5,100): add(0x1A,[] if n is None else [I(n)])
add(0x1A,[F(10.9)]); add(0x1A,[S("10")]); add(0x1A,[B(True)]); add(0x1A,[I(10),I(3)])
# Exists/VarExists/Not on vars
add(0x32,[V("A")],arrs); add(0x32,[S("A")],arrs); add(0x32,[S("zz")],arrs); add(0x32,[V("zz")],arrs)
add(0x13,[S("A")],arrs); add(0x13,[V("A")],arrs)
add(0x14,[I(0)]); add(0x14,[I(5)]); add(0x14,[B(True)]); add(0x14,[S("")]); add(0x14,[S("a")]); add(0x14,[S("0")]); add(0x14,[S("false")]); add(0x14,[F(0.0)]); add(0x14,[F(0.5)]); add(0x14,[V("A")],arrs); add(0x14,[V("E")],arrs); add(0x14,[I(-2147483648)]); add(0x14,[I(2147483647)])
for x in [I(-2147483648),I(2147483647),F(2147483648.0),F(-3.9),F(1e20),F(float('nan')) if False else F(0.0),S("-2147483648"),S("2147483648"),S("9999999999")]:
    for f in (0x25,0x30,0x31,0x26): add(f,[x])
json.dump(P,open('/home/claude/diff/probes.json','w'),ensure_ascii=False)
print(len(P),"probes; funcs:",len({p['func'] for p in P}))
