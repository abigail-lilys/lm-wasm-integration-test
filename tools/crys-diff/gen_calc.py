import json
S=lambda v:{"t":"s","v":v}; I=lambda v:{"t":"i","v":v}; F=lambda v:{"t":"f","v":v}
A=lambda *xs:{"t":"a","v":list(xs)}
V={"X":I(5),"Y":I(2),"S":S("ab"),"T":S("12"),"A":A(I(10),I(20),I(30)),"F":F(1.5),"@Result":I(0)}
ex=["1+2","1 + 2 * 3","(1+2)*3","10 / 4","10 / 5","7 % 3","-X","- 3","X + Y","X - Y * 2","X * Y","X / Y","X == 5","X == 6","X != 5","X <> 5","X < Y","X > Y","X <= 5","X >= 6","X && Y","0 && Y","X || 0","0 || 0","!X","!0","S","S ++ \"c\"","\"a\" ++ \"b\"","S == \"ab\"","S + \"c\"","T + 1","T * 2","A[1]","A[X-4]","A[0] + A[2]","A[9]","X = 7","Y = X + 1","S = \"zz\"","A[1] = 99","@Result = X * 2","@Result == 0","F * 2","F + X","1.5 + 2.5","3 / 2","1e2","$1F","0x10","X and Y","X or 0","X xor 1","not X","X & 3","X | 8","X ^ 1","X << 2","X >> 1","Foo","Foo = 1","","  ","1 +","(1","X = ","1 == 1.0","\"a\" < \"b\"","\"B\" == \"b\"","S[0]","X[0]","1 ? 2 : 3","Int(F)","Length(S)","Copy(S,1,1)","X=5","X ==5","X= =5","Y=Y+1","Y = Y + 1 ++ \"\""]
P=[{"id":f"c{i:03d}","func":0x88,"args":[S(e)],"vars":V,"tag":""} for i,e in enumerate(ex)]
json.dump(P,open('calc_probes.json','w'),ensure_ascii=False)
print(len(P))
