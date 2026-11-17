"""Generate a current text artifact and check byte-prefix interruption states.

This model tests publication ordering, not real file locks or power failures.
"""
from pathlib import Path
import base64
import json

HERE=Path(__file__).resolve().parent
D,C,W,E,K,P,M=8192,256,64,128,32,180,256
H=D+2*C+W
TABLE=[]
for i in range(256):
    v=i
    for _ in range(8):v=(v>>1)^(0x82f63b78 if v&1 else 0)
    TABLE.append(v)
def crc(raw):
    v=0xffffffff
    for byte in raw:v=TABLE[(v^byte)&255]^(v>>8)
    return f'{v^0xffffffff:08x}'
def compact(value):return json.dumps(value,ensure_ascii=False,separators=(',',':')).encode()
def dec(value):return f'{value:020d}'
def fixed(value,width):
    data=compact(value);assert len(data)<width
    raw=data+b' '*(width-len(data)-1)+b'\n'
    if 'crc32c' in value:
        value=dict(value,crc32c=crc(raw));raw=compact(value)+b' '*(width-len(data)-1)+b'\n'
    return raw
def checked(raw):
    try:
        value=json.loads(raw);saved=value['crc32c'];zero=raw.replace(('"crc32c":"'+saved+'"').encode(),b'"crc32c":"00000000"',1)
        return value if crc(zero)==saved else None
    except (ValueError,KeyError):return None
def body(seq):return compact({'meta':{'tags':['sample']},'data':{'i':seq,'text':'雪'*(10 if seq==151 else 1)}})
def record(seq,data):
    prefix=('{"kind":"message","seq":"'+dec(seq)+'","time_ns":"'+dec(1794859288359092000+seq)+'","body_bytes":"'+dec(len(data))+'","body_crc32c":"'+crc(data)+'","header_crc32c":"00000000",  "message":').encode()
    assert len(prefix)==P;checksum=crc(prefix);prefix=prefix.replace(b'"header_crc32c":"00000000"',('"header_crc32c":"'+checksum+'"').encode())
    allocated=64*((P+len(data)+2+63)//64)
    return prefix+data+b' '*(allocated-P-len(data)-2)+b'}\n'
def control(generation,oldest,newest,head,tail,last):
    return fixed(dict(kind='control',generation=dec(generation),oldest=dec(oldest),newest=dec(newest),head=dec(head),tail=dec(tail),last=dec(last),crc32c='00000000'),C)
def frame_valid(raw,seq):
    try:
        prefix=raw[:P];header=json.loads(prefix+b'{}' + b'}');length=int(header['body_bytes'])
        assert int(header['seq'])==seq
        assert crc(prefix.replace(('"header_crc32c":"'+header['header_crc32c']+'"').encode(),b'"header_crc32c":"00000000"'))==header['header_crc32c']
        data=raw[P:P+length];assert crc(data)==header['body_crc32c'];json.loads(data)
        width=64*((P+length+2+63)//64);assert raw[width-2:width]==b'}\n';assert not raw[P+length:width-2].strip(b' ');return True
    except (AssertionError,ValueError,KeyError):return False

GUIDE='''Plasmite keeps recent structured messages in this fixed-size UTF-8 text pool. Addresses count bytes from file byte zero. Use LF, no BOM, and no newline translation. Unused space contains ASCII whitespace. Physical order can wrap; sequence numbers give chronological order.

Read the sizes and addresses in this guide first. The guide uses description_bytes bytes. Two control objects follow, each control_bytes wide, then a 64-byte wake hint. The checkpoint directory starts at index_start. Each entry_bytes-wide checkpoint points to one sequence divisible by checkpoint_stride. The ring occupies [ring_start, ring_start+ring_bytes). All bounds exclude their end. Counters and addresses use twenty ASCII decimal digits inside strings, with unsigned 64-bit limits. The implementation may reject file sizes beyond its mapping or allocation limits; the design maximum is 2^63-1 and minimum is 16384.

Verify each control's crc32c and geometry, then choose the valid control with greatest generation. One valid copy suffices. Equal generations must agree; conflicts or two invalid controls mean Corrupt. oldest..newest gives the retained range. tail locates the oldest retained record; last locates the newest; head locates the next placement. An empty range has oldest=tail=last=0, a valid head, and newest equal to the last published sequence, which can be positive. New pools initialize both controls at generation zero with all counters zero and head=ring_start. Initialize unused checkpoints with seq=at=0 and valid CRCs. First publication uses sequence one. Reject sequence/generation exhaustion.

The fixed prefix is `{"kind":"message","seq":"<20>","time_ns":"<20>","body_bytes":"<20>","body_crc32c":"<8>","header_crc32c":"<8>",  "message":`. Replace <20> by twenty decimal digits and <8> by eight lowercase hex digits. The two spaces before message make it 180 bytes. No per-record state member exists. time_ns counts Unix epoch nanoseconds. The compact JSON body follows the prefix. Spaces, a closing record brace, and LF complete the allocation. Compute record_bytes=64*ceil((prefix_bytes+body_bytes+2)/64). The record's seq must match the expected retained sequence. Check lengths, prefix and body checksums, suffix, and complete body. The controls publish a record; a valid record outside their range remains unpublished.

CRC32C uses Castagnoli reflected polynomial 0x82f63b78, initial/final XOR ffffffff, and eight lowercase hexadecimal digits. 123456789 gives e3069283. For controls/checkpoints, checksum the complete padded record including LF with its crc32c digits replaced by eight zeros. For a message prefix, zero only header_crc32c's digits and checksum the entire prefix, leaving body_crc32c unchanged. Body CRC covers exactly body_bytes bytes.

Each body contains meta and object-root data. meta.tags is an array of strings. meta.types optionally maps JSON pointers under /data to bytes/base64. Decode ~1 to slash and ~0 to tilde in pointer segments; reject other tilde escapes, missing targets and unknown markers. The marked target must be a string with canonical padded base64, including zero padding bits. Without a marker the same string stays a string. Other application metadata survives forwarding and retagging.

Check every JSON token, including discarded duplicate occurrences: valid UTF-8, legal escapes and paired surrogates, no NUL in object keys, signed 64-bit integer tokens, and finite binary64 decimal/exponent values. Preserve negative zero as -0.0. Strings may contain escaped NUL; preserve Unicode without normalization. Preserve source member order and duplicate occurrences in stored explicit JSON; lookup/enumeration/native results use the last occurrence. Required metadata rules apply to the winning values. Count depth from the body root at zero: containers may occupy depths 0..31, scalar leaves depth 32. The outer record wrapper does not count.

Let K=checkpoint_stride and N=index_entries. To find sequence s, first verify retention. Newest uses last directly. A continuing reader uses its saved next position and expected sequence. Otherwise c=K*floor(s/K). If c<oldest, start at tail. For other c, slot=(c/K)%N and entry=index_start+slot*entry_bytes. Check the checkpoint CRC, sequence, bounds and target identity. Starting there skips at most K-1 earlier headers. A bad hint falls back to tail. Follow allocated widths, wrap at ring end or its whitespace suffix, visit at most floor(ring_bytes/minimum_record_bytes) headers and wrap at most once. Required corrupt data means Corrupt, without modifying the file.

Cooperating processes use shared locks to observe state/copy snapshots and one exclusive writer lock to publish. Threads sharing a handle also coordinate local lock lifetime. Prepare independent checked bytes and their body CRC before the writer lock. Place at head if head+record_bytes fits the ring; otherwise place at ring_start and skip the old end suffix. Retire the chronological prefix through the newest record touching either the new span or skipped suffix. Finish reduced-range updates in both controls, with increasing generations, before reusing bytes. An empty retirement keeps newest and clears oldest/tail/last. Clear retired/skipped bytes outside the new record, write the complete record including padding, update the checkpoint for a K multiple, then publish an alternate control. No record state flag or retirement flush adds another publication rule.

Before unlocking after append publication, atomically store a changed wake value. Its aligned eight-byte value encodes the low 48 generation bits using the URL-safe base64 alphabet, big-endian six-bit groups without padding. It is a hint, not retention authority, and needs no CRC. Readers capture the hint before checking cursor state and use compare-and-wait only after an empty check. macOS can wait on all eight bytes; Linux futex waits on the last four, at wake_word+4. Writers wake all there after unlocking. Hints can repeat, fail, or remain unchanged after interruption; bounded polling always rechecks controls. Request wait/poll timeouts of at most 50 ms; OS scheduling can extend elapsed time. Ignore malformed hints and use polling. Generic readers may ignore hints entirely.

Copy a requested body under the shared lock, unlock, then verify its CRC and full values before exposing any field or calling user decoders. Snapshots and retained children survive overwrite and pool closure. A default new follower starts with the oldest message it first sees. An anchored expected sequence below oldest reports a gap; empty history with expected<=newest reports expected..newest. Check gaps before filtering. Error stops; Continue advances to oldest or newest+1 and waits. Readers never prevent ring reuse.

Fast completes coherent in-memory publication. Flush additionally asks the OS to flush changed ranges and reports its result; failure can follow publication, so do not retry automatically. A process interruption can leave unpublished partial JSON, including an empty pool after retirement. Format-aware readers follow valid controls and retained addresses; whole-file JSON tools can stop at an unrelated incomplete fragment. Preserve damaged source, report required-data corruption, and add no automatic repair. The OS and user control protection from external storage failures.'''

def make_toy():
    size=32768;n=(size-H+K*M+E-1)//(K*M+E)+1;start=H+n*E;ring=(size-start)//64*64
    positions={};at=start+ring-26*256;raw=bytearray(b' '*size)
    for seq in range(108,181):
        rec=record(seq,body(seq))
        if at+len(rec)>start+ring:at=start
        positions[seq]=at;raw[at:at+len(rec)]=rec;at+=len(rec)
        if at==start+ring:at=start
    desc=dict(format='plasmite-text-1',file_bytes=dec(size),description_bytes=dec(D),control_bytes=dec(C),wake_at=dec(D+2*C),wake_bytes=dec(W),wake_word=dec(D+2*C+24),index_start=dec(H),index_entries=dec(n),entry_bytes=dec(E),checkpoint_stride=dec(K),prefix_bytes=dec(P),minimum_record_bytes=dec(M),ring_start=dec(start),ring_bytes=dec(ring),encoding='UTF-8',offset_unit='byte',offset_origin='file-start',newline='LF; no BOM',readme=GUIDE)
    raw[:D]=fixed(desc,D);raw[D:D+C]=control(242,108,180,at,positions[108],positions[180])
    # The inactive copy describes the preceding successful publication.
    raw[D+C:D+2*C]=control(241,108,179,positions[180],positions[108],positions[179])
    hint=base64.urlsafe_b64encode((242).to_bytes(6,'big')).decode();raw[D+2*C:H]=fixed(dict(kind='wake',value=hint),W)
    for slot in range(n):
        seq=next((s for s in positions if s%K==0 and (s//K)%n==slot),0)
        raw[H+slot*E:H+(slot+1)*E]=fixed(dict(kind='checkpoint',seq=dec(seq),at=dec(positions.get(seq,0)),crc32c='00000000'),E)
    assert json.loads(raw[:D])==desc;assert all(frame_valid(raw[pos:],seq) for seq,pos in positions.items());assert all(checked(raw[D+i*C:D+(i+1)*C]) for i in range(2));assert len(list(json.JSONDecoder().raw_decode(raw.decode().lstrip())[0]))>0
    # Independently consume every top-level JSON object, not just the guide.
    text=raw.decode();decoder=json.JSONDecoder();offset=0;objects=0
    while offset<len(text):
        while offset<len(text) and text[offset].isspace():offset+=1
        if offset==len(text):break
        _,offset=decoder.raw_decode(text,offset);objects+=1
    (HERE/'fixtures/current.pool').write_bytes(raw)
    facts=dict(file_bytes=size,control_bytes=C,prefix_bytes=P,wake_at=D+2*C,wake_word=D+2*C+24,index_start=H,index_entries=n,ring_start=start,ring_bytes=ring,oldest=108,newest=180,tail=positions[108],head=at,last=positions[180],positions=positions,body128=len(body(128)),body151=len(body(151)),checkpoint128=json.loads(raw[H:H+E]),json_objects=objects,guide_bytes=len(compact(desc)))
    return facts

def interruptions():
    cases=0
    for retire in [False,True]:
        ring=bytearray(b' '*(768 if retire else 2048));a=record(1,body(1));b=record(2,body(2));ring[:256]=a;ring[256:512]=b
        initial=control(0,1,2,4608,4096,4352);controls=[bytearray(initial),bytearray(initial)]
        new=record(3,compact(dict(meta={'tags':[]},data={'text':'x'*240})));assert len(new)==512
        offset=0 if retire else 512;steps=[]
        if retire:
            steps.extend([(controls[0],control(1,0,2,4608,0,0)),(controls[1],control(2,0,2,4608,0,0)),(memoryview(ring)[512:],b' '*256)])
        steps.extend([(memoryview(ring)[offset:offset+512],new),(controls[0],control(3 if retire else 1,3 if retire else 1,3,4096+offset+512,4096,4096+offset))])
        for target,replacement in steps:
            for count in range(len(replacement)+1):
                candidate=bytearray(target);candidate[:count]=replacement[:count];saved=bytes(target);target[:]=candidate
                valid=[v for c in controls if (v:=checked(bytes(c)))];assert valid
                chosen=max(valid,key=lambda x:int(x['generation']));oldest,newest=int(chosen['oldest']),int(chosen['newest'])
                if oldest:
                    for seq in range(oldest,newest+1):
                        pos=offset if seq==3 else (seq-1)*256;assert frame_valid(ring[pos:],seq)
                target[:]=saved;cases+=1
            target[:]=replacement
    return cases
if __name__=='__main__':
    assert crc(b'123456789')=='e3069283'
    facts=make_toy();facts['interruption_prefix_states']=interruptions();(HERE/'results/toy.json').write_text(json.dumps(facts,indent=2)+'\n');print(json.dumps({k:v for k,v in facts.items() if k!='positions'}))
