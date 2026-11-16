"""Verify exact fixture bytes using the declared region fields and CRC rules."""
import importlib.util,json
from pathlib import Path
HERE=Path(__file__).parent
spec=importlib.util.spec_from_file_location('model',HERE/'index-model.py');model=importlib.util.module_from_spec(spec);spec.loader.exec_module(model)
def check_crc(raw,key='crc32c',state=False):
    value=json.loads(raw) if key=='crc32c' else json.loads(raw.decode().split(',  "message":')[0]+'}')
    actual=value[key];zeroed=raw.replace(('"'+key+'":"'+actual+'"').encode(),('"'+key+'":"00000000"').encode(),1)
    if state:zeroed=zeroed.replace(b'"state":"W"',b'"state":"C"',1)
    assert model.crc(zeroed)==actual
checks=0
for file in HERE.glob('pool-*.jsonl'):
    raw=file.read_bytes();assert not raw.startswith(b'\xef\xbb\xbf');raw.decode('utf8');meta=json.loads(raw[:8192]);assert len(raw)==int(meta['file_bytes']);assert len(meta['readme'])>5000
    controls=[raw[8192:9216],raw[9216:10240]]
    for c in controls:check_crc(c);checks+=1
    control=max(map(json.loads,controls),key=lambda v:int(v['generation']));old,new=int(control['oldest']),int(control['newest'])
    n=int(meta['index_entries']);start=int(meta['ring_start']);end=start+int(meta['ring_bytes'])
    for i in range(n):check_crc(raw[10240+i*128:10240+(i+1)*128]);checks+=1
    # Find physical JSON rows independently of the model's live-record list.
    offset=start;found={}
    while offset<end:
        if raw[offset] in (32,10):offset+=1;continue
        assert raw[offset:offset+7]==b'{"kind"'
        prefix=raw[offset:offset+192];check_crc(prefix,'header_crc32c',True);v=json.loads(prefix.decode().split(',  "message":')[0]+'}');body_n=int(v['body_bytes']);body=raw[offset+192:offset+192+body_n]
        assert model.crc(body)==v['body_crc32c'];message=json.loads(body);seq=int(v['seq']);assert message['data']['i']==seq
        length=((192+body_n+2+63)//64)*64;assert raw[offset+length-2:offset+length]==b'}\n';assert old<=seq<=new;found[seq]=offset;checks+=1;offset+=length
    assert sorted(found)==list(range(old,new+1))
    assert found[old]==int(control['tail']) and found[new]==int(control['last'])
(HERE/'artifact-checks.json').write_text(json.dumps(dict(passed=True,checks=checks,scope='Generated stable reference fixtures only; no process, write-order, power-loss or platform implementation proof'),indent=2)+'\n');print(checks,'artifact CRC/address/value checks passed')
