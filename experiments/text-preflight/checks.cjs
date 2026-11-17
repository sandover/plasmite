const fs=require('node:fs'),assert=require('node:assert/strict'),c=require('./codecs.cjs');
const fixtures=c.scalar(fs.readFileSync(__dirname+'/fixtures/manifest.json','utf8'));
let checks=0;
for(const f of fixtures){
  const raw=fs.readFileSync(__dirname+'/'+f.file),proof=c.acquire(raw,c.compile(f.queries));
  const selected=proof.spans.slice(4).map(s=>c.scalar(raw.subarray(...s).toString()));
  assert.deepStrictEqual(selected,f.expected);checks+=selected.length;
}
for(let i=0;i<200;i++){
  const raw=Buffer.from(JSON.stringify({meta:{tags:[]},data:{['escaped"雪'+i]:{a:[i,{name:'雪'+i}]},none:null}}));
  const key='escaped"雪'+i,paths=[['data',key,'a','0'],['data',key,'a','1','name'],['data','none']];
  const oracle=JSON.parse(raw),expected=[oracle.data[key].a[0],oracle.data[key].a[1].name,null];
  const proof=c.acquire(raw,c.compile(paths));assert.deepStrictEqual(proof.spans.slice(4).map(s=>c.scalar(raw.subarray(...s).toString())),expected);checks+=3;
  const duplicate=Buffer.from('{"meta":{"tags":[]},"data":{"x":{"a":'+i+'},"\\u0078":{"b":'+(i+1)+'}}}');
  const p=c.acquire(duplicate,c.compile([['data','x','a'],['data','x','b']]));assert.equal(p.spans[4],null);assert.equal(c.scalar(duplicate.subarray(...p.spans[5]).toString()),i+1);checks+=2;
}
for(const mode of ['normalize-fast','adaptive']){
  const blob=Buffer.from(Array.from({length:256},(_,i)=>i));
  const raw=c.prepare({'a/b':{'~c':blob},plain:blob.toString('base64')},mode),proof=c.acquire(raw,c.compile([]));
  const result=c.nativeResult(raw.toString(),proof.markers,proof.wide);assert.deepStrictEqual(result.data['a/b']['~c'],blob);assert.equal(typeof result.data.plain,'string');checks+=2;
}
console.log(JSON.stringify({checks,description:'Independent fixture answers, generated nested paths, escaped duplicate ancestors, and byte pointers.'},null,2));
