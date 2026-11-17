const fs = require('node:fs'), assert = require('node:assert/strict');
const c = require('./codecs.cjs');
const fixtures = JSON.parse(fs.readFileSync(__dirname + '/fixtures/manifest.json'));
let checks = 0, sink;
function expect(fn, want) { assert.deepStrictEqual(fn(), want); checks++; }
function invalid(fn) { assert.throws(fn); checks++; }
function decoded(buffer) { const text = c.checked(buffer); return c.nativeResult(text, c.envelope(text)); }
const modes=['emit','normalize','normalize-fast','normalize-emit','adaptive'];
for (const mode of modes) {
  let gets = 0, hooks = 0;
  const bytes = Buffer.from([0,255]);
  const input = {get x() { gets++; return {toJSON(key) { hooks++; assert.equal(key,'x'); return {n:9007199254740993n,z:-0,blob:bytes,plain:'AP8='}; }}; },
    after: {toJSON() { bytes.fill(7); return 1; }}, omit:undefined, array:[,undefined,()=>0,Symbol()]};
  const value = decoded(c.prepare(input,mode));
  expect(()=>gets,1); expect(()=>hooks,1); expect(()=>value.data.x.n,9007199254740993n);
  expect(()=>Object.is(value.data.x.z,-0),true); expect(()=>[...value.data.x.blob],[0,255]);
  expect(()=>value.data.x.plain,'AP8='); expect(()=>value.data.array,[null,null,null,null]);
  const shared = {n:1}; expect(()=>decoded(c.prepare({a:shared,b:shared},mode)).data,{a:{n:1},b:{n:1}});
  for (const bad of [NaN,Infinity,(1n<<63n), '\ud800']) invalid(()=>c.prepare({x:bad},mode));
  invalid(()=>c.prepare({'bad\0key':1},mode));
  const cycle={}; cycle.self=cycle; invalid(()=>c.prepare(cycle,mode));
  let depth={}; for(let i=0;i<30;i++) depth={next:depth}; c.prepare(depth,mode); checks++;
  invalid(()=>c.prepare({next:depth},mode));
  const previous=Object.getOwnPropertyDescriptor(Object.prototype,'toJSON');let inherited=0;
  try {
    Object.defineProperty(Object.prototype,'toJSON',{configurable:true,value:function(){inherited++;return this;}});
    c.prepare({child:{n:1}},mode);expect(()=>inherited,2);
  } finally {if(previous)Object.defineProperty(Object.prototype,'toJSON',previous);else delete Object.prototype.toJSON;}
}
const vectors = [
  ['{"meta":{"tags":[]},"data":{"x":1,"x":2}}',v=>v.data.x,2],
  ['{"meta":{"tags":[]},"data":{"x":{"a":1},"x":{"b":2}}}',v=>v.data.x,{b:2}],
  ['{"meta":{"tags":[],"types":{"/data/b":"bytes/base64"}},"data":{"b":"AP8=","s":"AP8="}}',v=>[...v.data.b],[0,255]],
];
for(const [raw,get,want] of vectors) expect(()=>get(decoded(Buffer.from(raw))),want);
for(const [raw,get,want] of vectors){const owner=Buffer.from(raw),plan=c.compile([]),proof=c.acquire(owner,plan);expect(()=>get(c.nativeResult(owner.toString(),proof.markers,proof.wide)),want);}
const largeRaw=Buffer.from('{"meta":{"tags":[]},"data":{"n":9007199254740993}}');
const largeProof=c.acquire(largeRaw,c.compile([['data','n']]));expect(()=>largeProof.wide,true);expect(()=>c.nativeResult(largeRaw.toString(),largeProof.markers,largeProof.wide).data.n,9007199254740993n);
for(const data of ['{"x":9223372036854775808,"x":1}','{"x":"\\ud800","x":1}','{"x":1e999}','{"x":01}']) invalid(()=>decoded(Buffer.from('{"meta":{"tags":[]},"data":'+data+'}')));
for(const b64 of ['AB==','AAB=','AA','A===']) invalid(()=>decoded(Buffer.from('{"meta":{"tags":[],"types":{"/data/b":"bytes/base64"}},"data":{"b":"'+b64+'"}}')));
invalid(()=>decoded(Buffer.from('{"meta":{"tags":[null]},"data":{}}')));
invalid(()=>decoded(Buffer.from('{"meta":{"tags":[],"types":{"/data/no":"bytes/base64"}},"data":{}}')));
const duplicate = '{"meta":{"tags":[]},"data":{"x":{"a":1},"x":{"b":2}}}';
expect(()=>c.project(duplicate,['data','x','a']),null);
const span=c.project(duplicate,['data','x','b']); expect(()=>c.scalar(duplicate.slice(...span)),2);

function measure(fn) {
  for(let i=0;i<3;i++) sink=fn();
  let n=1, elapsed=0;
  do { const start=process.hrtime.bigint(); for(let i=0;i<n;i++) sink=fn(); elapsed=Number(process.hrtime.bigint()-start); if(elapsed<20e6)n*=2; } while(elapsed<20e6);
  return {ns:elapsed/n,iterations:n};
}
const rows=[];
const selected = fixtures.filter(x=>['sensor','github_issue_bundle','earthquake_bundle','array_65536','text_2097152','width_2048'].includes(x.name));
const cases=selected.map(f=>({...f,raw:fs.readFileSync(__dirname+'/'+f.file)}));
for(const n of [4096,16384,65536,1048576]) cases.push({name:'bytes_'+n,raw:c.prepare({blob:Buffer.alloc(n,0xa5),plain:'AP8='},'normalize-fast'),queries:[['data','plain']]});
for(const n of [4096,16384,65536]) cases.push({name:'string_'+n,raw:c.prepare({text:'x'.repeat(n),plain:'ok'},'normalize-fast'),queries:[['data','plain']]});
const wideInput=c.nativeResult(c.checked(fs.readFileSync(__dirname+'/fixtures/width_2048.json')),{}).data;
for(const n of [65536,2097152])cases.push({name:'mixed_wide_string_'+n,raw:c.prepare({...wideInput,text:'x'.repeat(n)},'normalize-fast'),queries:[['data','f00000'],['data','f02047']]});
cases.push({name:'unicode_28672',raw:c.prepare({text:'雪🙂'.repeat(4096),plain:'ok'},'normalize-fast'),queries:[['data','plain']]});
for(const f of cases) {
  const text=c.checked(f.raw), original=c.nativeResult(text,c.envelope(text)), input=original.data, tags=original.meta.tags;
  const plan=c.compile(f.queries);
  for(const mode of modes) expect(()=>decoded(c.prepare(input,mode,undefined,tags)),original);
  const jobs={
    'prepare/emit':()=>c.prepare(input,'emit',undefined,tags),
    'prepare/normalize':()=>c.prepare(input,'normalize',undefined,tags),
    'prepare/normalize-fast':()=>c.prepare(input,'normalize-fast',undefined,tags),
    'prepare/normalize-emit':()=>c.prepare(input,'normalize-emit',undefined,tags),
    'prepare/adaptive':()=>c.prepare(input,'adaptive',undefined,tags),
    'receipt/identity':()=>({seq:'00000000000000000151',time_ns:'01794859288359092000'}),
    'receipt/native':()=>c.nativeResult(text,c.envelope(text)),
    'read/selected':()=>{const t=c.checked(Buffer.from(f.raw));return f.queries.map(path=>{const r=c.project(t,path);if(!r)throw Error('missing');return c.scalar(t.slice(...r));});},
    'read/native':()=>{const t=c.checked(Buffer.from(f.raw));return c.nativeResult(t,c.envelope(t));},
    'read/json':()=>{const owner=Buffer.from(f.raw);c.checked(owner);return owner;},
    'native/read-selected':()=>{const owner=Buffer.from(f.raw),proof=c.acquire(owner,plan);return proof.spans.slice(4).map(s=>proof.wide?c.scalar(owner.subarray(...s).toString()):JSON.parse(owner.subarray(...s).toString()));},
    'native/read-native':()=>{const owner=Buffer.from(f.raw),proof=c.acquire(owner,plan);return c.nativeResult(owner.toString(),proof.markers,proof.wide);},
    'native/read-json':()=>{const owner=Buffer.from(f.raw);c.acquire(owner,plan);return owner;},
  };
  const profiles={};
  for(const mode of modes) {
    global.gc();const before=process.memoryUsage();let captured;
    const owner=c.prepare(input,mode,m=>{captured=m;},tags);
    profiles[mode]={source_walk_heap_delta:captured.heapUsed-before.heapUsed,source_walk_buffers_delta:captured.arrayBuffers-before.arrayBuffers,retained_output_bytes:owner.buffer.byteLength,emission_strategy:captured.emission_strategy,visits:captured.visits,large_scalar_characters:captured.largeScalarCharacters};
  }
  for(let trial=0;trial<5;trial++) {
    const entries=Object.entries(jobs); if(trial%2)entries.reverse();
    for(const [job,fn] of entries) {global.gc();rows.push({fixture:f.name,bytes:f.raw.length,trial,job,...measure(fn)});}
  }
  f.profile=profiles;
}
console.log(JSON.stringify({runtime:process.version,checks,rows,profiles:cases.map(f=>({fixture:f.name,...f.profile})),limits:['Node-only capsules; no actual pool or binding.','Reader uses native C validation plus JS span navigation; envelope navigation remains a prototype cost.','Heap samples occur once outside timing; they are not exact allocator peaks.']},null,2));
