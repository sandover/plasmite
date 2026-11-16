"""Geometry oracle and offline fixtures. This is not a pool writer or I/O benchmark."""
import base64,hashlib,json,math,random
from pathlib import Path
HERE=Path(__file__).resolve().parent
D,C,H,E,K,P,M=8192,1024,10240,128,32,192,256

def crc(raw):
    n=0xffffffff
    for b in raw:
        n^=b
        for _ in range(8):n=(n>>1)^(0x82f63b78 if n&1 else 0)
    return f'{n^0xffffffff:08x}'
assert crc(b'123456789')=='e3069283'
def dec(n):return f'{n:020d}'
def fixed(v,width):
    text=json.dumps(v,ensure_ascii=False,separators=(',',':')).encode()
    assert len(text)<width
    return text[:-1]+b' '*(width-len(text)-1)+b'}\n'
def checked(v,width):
    v={**v,'crc32c':'00000000'};raw=fixed(v,width);v['crc32c']=crc(raw);return fixed(v,width)
def geom(size):
    assert 16384<=size<=2**63-1
    n=(size-H+K*M+E-1)//(K*M+E)+1;start=H+n*E;r=(size-start)//64*64
    assert r>=M and n*K>r//M
    return n,start,r

def record(seq,body,state='C'):
    fields=dict(kind='message',state='C',seq=dec(seq),time_ns=dec(1700000000000000000+seq),body_bytes=dec(len(body)),body_crc32c=crc(body),header_crc32c='00000000')
    def prefix():
        raw=json.dumps(fields,separators=(',',':')).encode()[:-1]+b',  "message":'
        assert len(raw)==P
        return raw
    fields['header_crc32c']=crc(prefix());head=prefix();head=head.replace(b'"state":"C"',b'"state":"'+state.encode()+b'"',1)
    length=((P+len(body)+2+63)//64)*64
    return head+body+b' '*(length-P-len(body)-2)+b'}\n'

def make(size,count,seed):
    n,start,r=geom(size);rng=random.Random(seed);raw=bytearray(b' '*size);raw[-1]=10
    descriptor=dict(format='plasmite-text-1',file_bytes=dec(size),description_bytes=dec(D),control_bytes=dec(C),index_start=dec(H),index_entries=dec(n),entry_bytes=dec(E),checkpoint_stride=dec(K),prefix_bytes=dec(P),minimum_record_bytes=dec(M),ring_start=dec(start),ring_bytes=dec(r),encoding='UTF-8',offset_unit='byte',offset_origin='file-start',newline='LF; no BOM',readme=(Path(__file__).parent/'artifact-guide.txt').read_text().strip(),crc='CRC32C Castagnoli: reflected 0x82f63b78, init/final xor ffffffff, lowercase 8 hex; self CRC field zeroed; message header CRC also normalizes state C. 123456789=e3069283.')
    raw[:D]=fixed(descriptor,D)
    for i in range(n):raw[H+i*E:H+(i+1)*E]=checked(dict(kind='checkpoint',seq=dec(0),at=dec(0)),E)
    live=[];head=0;walks=0
    for seq in range(1,count+1):
        obj={'meta':{'tags':['sample']},'data':{'i':seq,'text':'雪'*(rng.randrange(11))}}
        body=json.dumps(obj,ensure_ascii=False,separators=(',',':')).encode();frame=record(seq,body);length=len(frame)
        assert length<=r
        wrap=head+length>r;pos=0 if wrap else head
        # Independent geometric overlap model; no circular free-space calculation.
        overlap=max((s for s,at,z in live if (at<pos+length and pos<at+z) or (wrap and at+z>head)),default=0)
        for s,at,z in live:
            if s<=overlap:raw[start+at:start+at+z]=b' '*(z-1)+b'\n'
        live=[row for row in live if row[0]>overlap]
        if wrap:raw[start+head:start+r]=b' '*(r-head-1)+b'\n'
        raw[start+pos:start+pos+length]=frame;live.append((seq,pos,length));head=(pos+length)%r
        if seq%K==0:
            slot=(seq//K)%n;raw[H+slot*E:H+(slot+1)*E]=checked(dict(kind='checkpoint',seq=dec(seq),at=dec(start+pos)),E)
        oldest=live[0][0];addresses={s:start+at for s,at,z in live}
        for target in range(oldest,seq+1):
            anchor=target//K*K
            if anchor<oldest:anchor=oldest;at=addresses[oldest]
            else:
                cp=json.loads(raw[H+((anchor//K)%n)*E:H+((anchor//K)%n+1)*E]);assert int(cp['seq'])==anchor;at=int(cp['at'])
            skipped=0
            for current in range(anchor,target+1):
                assert at==addresses[current]
                if current==target:break
                payload=json.JSONDecoder().raw_decode(bytes(raw[at:at+P]).decode().split(',  "message":')[0]+'}')[0]
                z=((P+int(payload['body_bytes'])+2+63)//64)*64;at+=z
                if at==start+r or raw[at] in (32,10):at=start
                skipped+=1
            assert skipped<=31;walks+=1
    state=dict(kind='control',generation=dec(1000+count),oldest=dec(live[0][0]),newest=dec(count),head=dec(start+head),tail=dec(start+live[0][1]),last=dec(start+live[-1][1]))
    for slot in range(2):raw[D+slot*C:D+(slot+1)*C]=checked({**state,'generation':dec(1000+count+slot)},C)
    objects=list(map(json.loads,filter(bytes.strip,bytes(raw).splitlines())))
    frames=[v for v in objects if v.get('kind')=='message'];assert len(frames)==len(live)
    for frame in frames:
        body=json.dumps(frame['message'],ensure_ascii=False,separators=(',',':')).encode();assert crc(body)==frame['body_crc32c']
    facts=[dict(seq=s,at=start+at,allocated_bytes=z,body_bytes=int(json.loads(bytes(raw[start+at:start+at+P]).decode().split(',  "message":')[0]+'}')['body_bytes'])) for s,at,z in live]
    return bytes(raw),dict(file_bytes=size,index_entries=n,ring_start=start,ring_bytes=r,control=state,records=facts,lookups_checked=walks)

if __name__=='__main__':
    results=[]
    for size,count in [(16384,150),(32768,180),(65536,300),(1048576,160)]:
        raw,facts=make(size,count,42);name=f'pool-{size}.jsonl';(HERE/name).write_bytes(raw);(HERE/f'facts-{size}.json').write_text(json.dumps(facts,indent=2)+'\n');results.append(dict(**{k:facts[k] for k in ['file_bytes','index_entries','ring_start','ring_bytes','lookups_checked']},sha256=hashlib.sha256(raw).hexdigest()))
    for size in [16384,16385,65536,2**30,2**40,2**63-1]:geom(size)
    (HERE/'model-results.json').write_text(json.dumps(dict(passed=True,kind='Analytical geometry/reference fixture checks, not I/O or CPU measurements',cases=results),indent=2)+'\n');print(json.dumps(results))
