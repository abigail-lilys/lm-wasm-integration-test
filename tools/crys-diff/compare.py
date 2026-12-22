import json,sys,collections,math
P={p['id']:p for p in json.load(open('probes.json'))}
R={r['id']:r for r in json.load(open('ref_out.json'))}
U={r['id']:r for r in json.load(open('usr_out.json'))}
def norm(v):
    t=v['t']
    if t=='a': return ('a',tuple(norm(x) for x in v['v']))
    if t=='f':
        x=v['v']
        return ('f',None if x is None else round(x,9))
    if t=='err': return ('err',)
    if t=='null': return ('null',)
    return (t,v['v'])
def show(v):
    t=v['t']
    if t=='err': return 'ERR('+v['v'][:70]+')'
    if t=='a': return '['+', '.join(show(x) for x in v['v'])+']'
    if t=='null': return 'null'
    return f"{t}:{v['v']!r}"
def fmt(p):
    a=[]
    for x in p['args']:
        a.append({'s':'S','i':'I','f':'F','b':'B','v':'V'}[x['t']]+':'+repr(x['v']))
    return f"0x{p['func']:02X}("+', '.join(a)+")"+(" vars="+','.join(f"{k}={show(v)}" for k,v in p['vars'].items()) if p['vars'] else "")
by=collections.defaultdict(list)
for pid,p in P.items():
    r,u=R[pid],U[pid]
    d=[]
    if norm(r['result'])!=norm(u['result']): d.append(('result',r['result'],u['result']))
    # compare final vars only for keys that either side changed vs input
    for k in set(r['vars'])|set(u['vars']):
        rv,uv=r['vars'].get(k),u['vars'].get(k)
        if (norm(rv) if rv else None)!=(norm(uv) if uv else None): d.append(('var '+k,rv,uv))
    if d: by[p['func']].append((p,d))
tot=collections.Counter(p['func'] for p in P.values())
print("funcs probed:",len(tot),"funcs with diffs:",len(by))
out={}
for f in sorted(tot):
    n=len(by.get(f,[]))
    out[f]=(tot[f],n)
json.dump({f"0x{f:02X}":{"probes":a,"diffs":b} for f,(a,b) in out.items()},open('diff_summary.json','w'),indent=1)
for f in sorted(by):
    print(f"\n=== 0x{f:02X}: {len(by[f])}/{tot[f]} differ")
    for p,d in by[f][:int(sys.argv[1]) if len(sys.argv)>1 else 4]:
        print("  ",fmt(p))
        for what,a,b in d[:2]: print("      ",what,"| ref:",show(a) if a else None,"| usr:",show(b) if b else None)
