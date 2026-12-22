import json,collections,sys
P={p['id']:p for p in json.load(open('ops_probes.json'))}
R={r['id']:r for r in json.load(open('ops_ref.json'))}
U={r['id']:r for r in json.load(open('ops_usr.json'))}
def norm(v):
    t=v['t']
    if t=='a': return ('a',tuple(norm(x) for x in v['v']))
    if t=='f': return ('f',None if v['v'] is None else round(v['v'],9))
    if t=='err': return ('err',)
    return (t,v.get('v'))
def show(v):
    t=v['t']
    if t=='err': return 'ERR'
    if t=='a': return '['+','.join(show(x) for x in v['v'])+']'
    return f"{t}:{v.get('v')!r}"
bad=collections.defaultdict(list)
for k,p in P.items():
    r,u=R[k],U[k]
    if norm(r['result'])!=norm(u['result']):
        e=p['args'][0]['v']; op=e.split()[1]
        bad[op].append((e,show(r['result']),show(u['result'])))
print('total diffs',sum(len(v) for v in bad.values()),'of',len(P))
n=int(sys.argv[1]) if len(sys.argv)>1 else 7
for op,l in bad.items():
    print('\n== op',op,len(l))
    for x in l[:n]: print('  ',x)
