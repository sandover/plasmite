// Compare position strategies over a checked retained message. JS string indices
// here serve this algorithm capsule; they are never file byte addresses.
const fs=require('node:fs'),assert=require('node:assert/strict'),c=require('./codecs.cjs');
let sink;
const META_PLAN=c.compile([]);
function whitespace(text,at){while(/\s/.test(text[at]||'x'))at++;return at;}
function objectIndex(text,start,end){
  const out=new Map();let at=start+1;
  while((at=whitespace(text,at))<end&&text[at]!=='}'){
    const keyEnd=c.skip(text,at),key=JSON.parse(text.slice(at,keyEnd));at=whitespace(text,keyEnd)+1;at=whitespace(text,at);
    const next=c.skip(text,at);out.set(key,[at,next]);at=whitespace(text,next);if(text[at]===',')at++;
  }
  return out;
}
class View {
  constructor(raw){this.raw=raw;this.proof=c.acquire(raw,META_PLAN);this.text=raw.toString();this.objects=new Map();this.cursors=new Map();}
  span(path){let span=[0,this.text.length];for(const key of path){
    const start=span[0];
    if(this.text[start]==='{'){
      let index=this.objects.get(start);if(!index){index=objectIndex(this.text,...span);this.objects.set(start,index);}span=index.get(key);
    }else{
      const ordinal=+key;let cursor=this.cursors.get(start);if(!cursor||ordinal<cursor.index)cursor={index:0,at:start+1};
      while(cursor.index<ordinal){cursor.at=whitespace(this.text,c.skip(this.text,whitespace(this.text,cursor.at)));if(this.text[cursor.at]===',')cursor.at++;cursor.index++;}
      this.cursors.set(start,cursor);const at=whitespace(this.text,cursor.at);span=[at,c.skip(this.text,at)];
    }
    if(!span)throw Error('missing');
  }return span;}
  get(path){const span=this.span(path),raw=this.text.slice(...span);return this.proof.wide?c.scalar(raw):JSON.parse(raw);}
}
function measure(fn){let n=1;for(;;){const begin=process.hrtime.bigint();for(let i=0;i<n;i++)sink=fn();const ns=Number(process.hrtime.bigint()-begin);if(ns>=20e6)return {ns:ns/n,iterations:n};n*=2;}}
const raw=fs.readFileSync(__dirname+'/fixtures/width_2048.json'),text=c.checked(raw),paths=Array.from({length:64},(_,i)=>['data','f'+String((i*31)%2048).padStart(5,'0')]);
const native=c.nativeResult(text,{}),view=new View(raw),expected=paths.reduce((n,p)=>n+native.data[p[1]],0);
function sum(get){let n=0;for(const path of paths)n+=get(path);assert.equal(n,expected);return n;}
const jobs={
  'warm/repeated-scan':()=>sum(p=>{const s=c.project(text,p);return JSON.parse(text.slice(...s));}),
  'warm/visited-object-index':()=>sum(p=>view.get(p)),
  'warm/native-object':()=>sum(p=>native.data[p[1]]),
  'fresh/visited-object-index':()=>{const v=new View(Buffer.from(raw));return sum(p=>v.get(p));},
  'fresh/native-object':()=>{const owner=Buffer.from(raw),proof=c.acquire(owner,META_PLAN),v=c.nativeResult(owner.toString(),proof.markers,proof.wide);return sum(p=>v.data[p[1]]);},
};
const rows=[];for(let trial=0;trial<5;trial++){const entries=Object.entries(jobs);if(trial%2)entries.reverse();for(const [job,fn]of entries){global.gc();rows.push({trial,job,...measure(fn)});}}
const arrayRaw=fs.readFileSync(__dirname+'/fixtures/array_65536.json'),array=new View(arrayRaw);assert.equal(array.get(['data','samples','65535']),65535);assert.equal(array.get(['data','samples','1']),1);assert.equal(array.get(['data','samples','2']),2);
console.log(JSON.stringify({rows,wide_child_entries:[...view.objects.values()].reduce((n,m)=>n+m.size,0),array_cursor_entries:array.cursors.size,array_index_entries:0,array_objects_indexed:array.objects.size,checks:4,limits:['Algorithm capsule in JS, not a native view implementation.','Warm lanes retain previously checked owners; fresh lanes include snapshot/checking.','Each lane reads the same 64 wide-object fields.','The array case checks cursor movement and rewind, not random-access timing.']},null,2));
