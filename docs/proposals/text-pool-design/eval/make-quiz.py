"""Quiz inputs and independent expected values; never send this file/key to Luna."""
import json,hashlib
from pathlib import Path
from importlib.util import spec_from_file_location,module_from_spec
HERE=Path(__file__).resolve().parent
s=spec_from_file_location('model',HERE/'index-model.py');m=module_from_spec(s);s.loader.exec_module(m)
def suite(size):
 raw=(HERE/f'pool-{size}.jsonl').read_bytes();objects=list(map(json.loads,filter(bytes.strip,raw.splitlines())));facts=json.loads((HERE/f'facts-{size}.json').read_text());cp={int(v['seq']):v for v in objects if v.get('kind')=='checkpoint'}
 return raw,objects,facts,cp
raw,objects,f,cp=suite(32768);q=[];key={}
def add(id,prompt,answer,inputs=None):
 q.append(dict(id=id,question=prompt,**({'inputs':inputs} if inputs is not None else {})));key[id]=answer
add('Q01','Return [N, ring_start, R] for F=32768.',list(m.geom(32768)))
add('Q02','Is F=16383 a valid version-1 pool size? Return boolean.',False)
add('Q03','Return [checkpoint_sequence, slot_number, checkpoint_absolute_at] for q=151 in this pool.',[128,0,int(cp[128]['at'])],dict(oldest=f['control']['oldest'],N=4,checkpoint=cp[128]))
add('Q04','How many earlier record headers must the valid seek from that checkpoint skip to reach 151? Return integer.',23)
add('Q05','For q=115 and oldest=108, return [starting_sequence,earlier_headers_skipped].',[108,7])
add('Q06','Return allocated record bytes for body_bytes=76.',320)
add('Q07','Return UTF-8 byte count of 雪😀, excluding any JSON quotes.',7)
add('Q08','A fully written state C record has seq=181 but selected controls say newest=180. Is it published? Boolean.',False)
add('Q09','Controls A generation=1100 valid CRC, B generation=1101 invalid CRC. Which slot defines state? Return "A", "B", or "Corrupt".','A')
add('Q10','Follower expected=100, oldest=108, gap policy Error. Return [first_missing,last_missing,next_available].',[100,107,108])
add('Q11','Same follower with Continue. At what sequence does it resume? Return integer.',108)
add('Q12','A child already acquired a checked independent snapshot. Pool closes and ring overwrites its source. Does the child remain valid? Boolean.',True)
add('Q13','data.blob is "AP8=" with no type marker. Return "string" or "bytes".','string')
add('Q14','meta.types maps /data/blob to bytes/base64 and data.blob="AP8=". Return decoded byte integers.',[0,255])
add('Q15','Return the marker pointer for a direct data key literally named a/b~c.','/data/a~1b~0c')
add('Q16','JSON source data has x:9223372036854775808 followed by x:1. Does complete validation accept the source? Boolean.',False)
add('Q17','A valid checkpoint slot was overwritten unexpectedly and names the wrong sequence. Return "trust it", "fallback", or "ignore retained bounds".','fallback')
add('Q18','Physical traversal reaches ring_start+R. What absolute position comes next for this F=32768 file?',10752)
add('Q19','No notifications arrive. Must bounded polling still discover committed messages? Boolean.',True)
add('Q20','May a writer reuse retired bytes before both retirement controls persist in Flush mode? Boolean.',False)
add('Q21','Return a JSON object with keys header_crc32c and state containing their exact normalized values when computing message header CRC.',{'header_crc32c':'00000000','state':'C'})
add('Q22','Does a failed/disconnected append guarantee rollback and authorize automatic retry? Boolean.',False)
add('Q23','Do Windows writers translate LF to CRLF in pool bytes? Boolean.',False)
add('Q24','Is this description evidence that the format is adopted or implemented in production? Boolean.',False)
q2=[];k2={}
def held(id,prompt,answer,inputs=None):
 q2.append(dict(id=id,question=prompt,**({'inputs':inputs} if inputs is not None else {})));k2[id]=answer
r2,o2,f2,c2=suite(65536)
held('H01','Return [N,ring_start,R] for F=65536.',list(m.geom(65536)))
held('H02','For F=16385 return [N,R,unused_final_bytes].',[2,5888,1])
held('H03','Return [checkpoint_sequence,slot_number,earlier_headers_skipped] for q=299, oldest=121,N=8.',[288,1,11])
held('H04','Return allocated bytes for body_bytes=63.',320)
held('H05','Return allocated bytes for body_bytes=33.',256)
held('H06','Both valid controls have equal generation but disagree on oldest. Return "A", "B", or "Corrupt".','Corrupt')
held('H07','A frame has valid header CRC and invalid body CRC. May a native value be exposed? Boolean.',False)
held('H08','A tag filter rejects the first available record after missing history. Should strict-gap detection still run first? Boolean.',True)
for name,questions,answers in [('initial',q,key),('heldout',q2,k2)]:
 (HERE/f'{name}-questions.json').write_text(json.dumps(dict(instruction='Use only the supplied format description and these inputs. Return one JSON object mapping each id to its requested value. No source/tools/hints. If behavior is unspecified, say UNSPECIFIED rather than inventing it.',questions=questions),ensure_ascii=False,indent=2)+'\n')
 (HERE/f'{name}-key.json').write_text(json.dumps(answers,ensure_ascii=False,indent=2)+'\n')
checks=dict(known_crc=m.crc(b'123456789'),fixture_size=len(raw),fixture_sha256=hashlib.sha256(raw).hexdigest(),checkpoint128_actual_record=json.loads(raw[int(cp[128]['at']):int(cp[128]['at'])+next(v['allocated_bytes'] for v in f['records'] if v['seq']==128)])['seq'],initial_questions=len(q),heldout_questions=len(q2))
assert checks['checkpoint128_actual_record']==m.dec(128)
(HERE/'quiz-oracle.json').write_text(json.dumps(checks,indent=2)+'\n');print(checks)
