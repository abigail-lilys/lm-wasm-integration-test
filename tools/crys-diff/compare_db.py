import json,sys
Q={q['id']:q for q in json.load(open('db_seqs.json'))}
R={r['id']:r for r in json.load(open('ref_db.json'))}
U={r['id']:r for r in json.load(open('usr_db.json'))}
def norm(v):
    t=v['t']
    if t=='a': return ('a',tuple(norm(x) for x in v['v']))
    if t=='f': return ('f',round(v['v'],9))
    if t=='err': return ('err',)
    return (t,v['v'])
def show(v):
    t=v['t']
    if t=='err': return 'ERR('+str(v['v'])[:60]+')'
    if t=='a': return '['+','.join(show(x) for x in v['v'])+']'
    return f"{t}:{v['v']!r}" if t!='null' else 'null'
def fa(a):
    t=a['t']
    return {'s':'S','i':'I','f':'F','b':'B','a':'A'}[t]+repr(a['v'] if t!='a' else [x['v'] for x in a['v']])
nd=0; tot=0; per={}
for qid,q in Q.items():
    r,u=R[qid]['res'],U[qid]['res']
    for i,(a,b) in enumerate(zip(r,u)):
        tot+=1
        if norm(a['r'])!=norm(b['r']):
            nd+=1
            st=q['steps'][i]
            per.setdefault(qid,[]).append((i,st,a['r'],b['r']))
print(f"steps={tot} diffs={nd} sequences-with-diffs={len(per)}/{len(Q)}")
lim=int(sys.argv[1]) if len(sys.argv)>1 else 6
for qid,items in per.items():
    print(f"\n== {qid}: {len(items)} diffs")
    for i,st,a,b in items[:lim]:
        print(f"  step{i} 0x{st['func']:02X}({', '.join(fa(x) for x in st['args'])})  ref={show(a)}  usr={show(b)}")
