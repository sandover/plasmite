// Real HTTP client/server processes. No pool, TLS, or WAN emulation.
const http = require('node:http'), fs = require('node:fs'), assert = require('node:assert/strict');
const {fork} = require('node:child_process');
const c = require('./codecs.cjs');
const identity = {seq:'00000000000000000151',time_ns:'01794859288359092000'};
const prefix = Buffer.from(JSON.stringify(identity).slice(0,-1)+',');
const identityBytes = Buffer.from(JSON.stringify(identity));
const META_PLAN=c.compile([]);
if(process.argv.includes('--server')) {
  let cpu=process.cpuUsage(), requests=0, totalChunks=0, largestBacking=0;
  const server=http.createServer((req,res)=>{
    const chunks=[];req.on('data',chunk=>{chunks.push(chunk);totalChunks++;largestBacking=Math.max(largestBacking,chunk.buffer.byteLength);});
    req.on('end',()=>{
      try {
        const raw=chunks.length===1?chunks[0]:Buffer.concat(chunks);c.acquire(raw,META_PLAN);
        assert.equal(raw[0],123);requests++;
        res.setHeader('content-type','application/json');
        if(req.url==='/identity')res.end(identityBytes);
        else if(req.url==='/full-copy')res.end(Buffer.concat([prefix,raw.subarray(1)]));
        else {res.write(prefix);res.end(raw.subarray(1));}
      } catch(error) {res.statusCode=400;res.end(String(error));}
    });
  });
  server.listen(0,'127.0.0.1',()=>process.send({port:server.address().port}));
  process.on('message',msg=>{
    if(msg==='reset'){cpu=process.cpuUsage();requests=totalChunks=largestBacking=0;process.send({reset:true});}
    if(msg==='report')process.send({cpu:process.cpuUsage(cpu),requests,totalChunks,largestBacking});
    if(msg==='close')server.close(()=>process.exit(0));
  });
} else {
  function receive(child){return new Promise(resolve=>child.once('message',resolve));}
  function request(port,agent,mode,body){return new Promise((resolve,reject)=>{
    const req=http.request({host:'127.0.0.1',port,method:'POST',path:'/'+mode,agent,headers:{'content-type':'application/json','content-length':body.length}},res=>{
      const chunks=[];res.on('data',b=>chunks.push(b));res.on('end',()=>{
        try {assert.equal(res.statusCode,200);const raw=Buffer.concat(chunks);let value;if(mode==='identity')value=JSON.parse(raw);else{const proof=c.acquire(raw,META_PLAN);value=c.nativeResult(raw.toString(),proof.markers,proof.wide);}assert.equal(value.seq,identity.seq);resolve(raw.length);}catch(e){reject(e);}
      });
    });req.on('error',reject);req.end(body);
  });}
  function retained(){
    const rows=[];
    for(const mode of ['slice','pooled-copy','exact-copy']){
      const owners=[];
      for(let i=0;i<256;i++){
        const source=Buffer.allocUnsafeSlow(65536);source[0]=0xa5;const span=source.subarray(0,63);
        let owner=span;if(mode==='pooled-copy')owner=Buffer.from(span);
        if(mode==='exact-copy'){owner=Buffer.allocUnsafeSlow(63);span.copy(owner);}
        owners.push(owner);
      }
      assert(owners.every(x=>x[0]===0xa5));
      const buffers=new Set(owners.map(x=>x.buffer));rows.push({mode,owners:owners.length,useful_bytes:owners.length*63,unique_backing_bytes:[...buffers].reduce((n,b)=>n+b.byteLength,0)});
    }
    return rows;
  }
  (async()=>{
    const child=fork(__filename,['--server'],{stdio:['ignore','ignore','inherit','ipc']});
    try {
      const {port}=await receive(child),agent=new http.Agent({keepAlive:true,maxSockets:1});
      const fixtures=[['sensor',fs.readFileSync(__dirname+'/fixtures/sensor.json'),120],['github',fs.readFileSync(__dirname+'/fixtures/github_issue_bundle.json'),30],['bytes_1048576',c.prepare({blob:Buffer.alloc(1048576,0xa5),plain:'AP8='},'normalize-fast'),8]];
      const rows=[];
      for(const [name,body,n] of fixtures)for(let trial=0;trial<5;trial++){
        const modes=['identity','full-spans','full-copy'];if(trial%2)modes.reverse();
        for(const mode of modes){
          for(let i=0;i<3;i++)await request(port,agent,mode,body);
          child.send('reset');await receive(child);const cpu=process.cpuUsage(),samples=[];let responseBytes=0;
          for(let i=0;i<n;i++){const begin=process.hrtime.bigint();responseBytes=await request(port,agent,mode,body);samples.push(Number(process.hrtime.bigint()-begin));}
          const clientCPU=process.cpuUsage(cpu);child.send('report');const server=await receive(child);samples.sort((a,b)=>a-b);
          rows.push({fixture:name,mode,trial,requests:n,request_bytes:body.length,response_bytes:responseBytes,median_ns:samples[Math.floor(n/2)],p99_ns:samples[Math.floor((n-1)*.99)],client_cpu_us:clientCPU.user+clientCPU.system,server_cpu_us:server.cpu.user+server.cpu.system,server_chunks:server.totalChunks,largest_receive_backing:server.largestBacking});
        }
      }
      agent.destroy();console.log(JSON.stringify({runtime:process.version,rows,retained:retained(),limits:['Loopback HTTP capsule; no pool append, TLS, or WAN.','Full receipt deliberately requests and materializes more work than identity.','Spans versus copy return the same full result.','Server uses C domain validation and JS metadata navigation; absolute times do not predict the Rust server.']},null,2));
    } finally {child.send('close');}
  })().catch(e=>{console.error(e);process.exitCode=1;});
}
