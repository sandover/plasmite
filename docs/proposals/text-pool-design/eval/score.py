"""Strictly score complete-input pilot answers; exclude truncated deliveries."""
import json
from pathlib import Path
HERE=Path(__file__).parent
def same(a,b):
    if type(a) is not type(b):return False
    if isinstance(a,dict):return a.keys()==b.keys() and all(same(a[k],b[k]) for k in a)
    if isinstance(a,list):return len(a)==len(b) and all(same(x,y) for x,y in zip(a,b))
    return a==b

def run(answer,key):
    failed={k:dict(expected=v,actual=answer.get(k)) for k,v in key.items() if k not in answer or not same(v,answer[k])}
    extra=set(answer)-set(key)-{'_input_complete'}
    assert not extra,extra
    return dict(passed=len(key)-len(failed),total=len(key),failed=failed)
old=run(json.loads((HERE/'initial-answer-v1.json').read_text()),json.loads((HERE/'initial-key-v1.json').read_text()))
key={**json.loads((HERE/'initial-key.json').read_text()),**json.loads((HERE/'heldout-key.json').read_text())};answer=json.loads((HERE/'complete-retest-answer-v2.json').read_text());assert answer['_input_complete'] is True
new=run(answer,key);assert new['passed']==new['total']==32
result=dict(initial_complete=old,revised_complete=new,excluded=['heldout-answer-v1.json: truncated input','truncated-retest-answer-v2.json: truncated input'])
(HERE/'scores.json').write_text(json.dumps(result,indent=2)+'\n');print(json.dumps(result))
