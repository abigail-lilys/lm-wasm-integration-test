import json,itertools
S=lambda v:{"t":"s","v":v}; I=lambda v:{"t":"i","v":v}; F=lambda v:{"t":"f","v":v}; B=lambda v:{"t":"b","v":v}
A=lambda *xs:{"t":"a","v":list(xs)}
V={"I":I(5),"J":I(2),"Z":I(0),"N":I(-3),"F":F(1.5),"G":F(-2.25),"S":S("ab"),"T":S("12"),"U":S("3.5"),"E":S(""),"B":B(True),"C":B(False),"K":S("あ"),"L":S("ab"),"A":A(I(1),I(2)),"BIG":I(2147483647)}
ops=["+","-","*","/","%","|","&","==","!=",">=","<=",">","<","++"]
P=[]
for a,b in itertools.product(V.keys(),repeat=2):
    for op in ops:
        P.append({"id":f"o{len(P):05d}","func":0x88,"args":[S(f"{a} {op} {b}")],"vars":V,"tag":""})
json.dump(P,open('ops_probes.json','w'),ensure_ascii=False); print(len(P))
