"""Build once, then run the focused capsules serially to avoid timing each other."""
import hashlib
import json
import os
from pathlib import Path
import platform
import subprocess
import sys
import time

HERE=Path(__file__).resolve().parent
ROOT=HERE.parents[1]
os.chdir(HERE)
env=dict(os.environ,GOCACHE='/private/tmp/plasmite-text-go-cache',GOMAXPROCS='1')
def call(args,**kwargs): subprocess.run(args,env=env,check=True,**kwargs)
def version(*args): return subprocess.check_output(args,env=env,text=True).strip()
with (HERE/'results/toy-command.json').open('w') as output:
    call([sys.executable,'toy.py'],stdout=output)
sources=[p for p in HERE.rglob('*') if p.is_file() and 'build' not in p.relative_to(HERE).parts and 'results' not in p.relative_to(HERE).parts]
hashes={str(p.relative_to(HERE)):hashlib.sha256(p.read_bytes()).hexdigest() for p in sources}
call([sys.executable,'build.py'])
call(['go','-C','go','build','-o','../build/go-probe','.'])
call(['go','build','-o','build/artifact-check','artifact_check.go'])
call(['cc','-O3','-mcpu=native','-std=c11','-D_DARWIN_C_SOURCE','-Inative','storage.c','-Lbuild','-lscan','-Wl,-rpath,'+str(HERE/'build'),'-o','build/storage'])
call(['cc','-O3','-std=c11','-D_DARWIN_C_SOURCE','wake.c','-o','build/wake'])
start=time.time()
commands=[
 ('native-checks.json',['build/native-checks'],HERE),
 ('projection-checks.json',['node','checks.cjs'],HERE),
 ('artifact-checks.json',['build/artifact-check','fixtures/current.pool'],HERE),
 ('js.json',['node','--expose-gc','js_probe.cjs'],HERE),
 ('go.json',[str(HERE/'build/go-probe')],HERE/'go'),
 ('views.json',['node','--expose-gc','view_probe.cjs'],HERE),
 ('storage.jsonl',['build/storage','fixtures/sensor.json'],HERE),
 ('wake-macos.jsonl',['build/wake'],HERE),
 ('http.json',['node','http_probe.cjs'],HERE),
]
for file,args,cwd in commands:
    print('Running '+file,flush=True)
    dest=HERE/'results'/file;temporary=dest.with_suffix(dest.suffix+'.tmp')
    with temporary.open('w') as output:call(args,cwd=cwd,stdout=output)
    # Parse every row before replacing a preceding valid result.
    if file.endswith('.jsonl'):
        assert all(json.loads(line) for line in temporary.read_text().splitlines())
    else:json.loads(temporary.read_text())
    temporary.replace(dest)
for path,digest in hashes.items():assert hashlib.sha256((HERE/path).read_bytes()).hexdigest()==digest,path
manifest={'started_unix':start,'finished_unix':time.time(),'source_commit':version('git','rev-parse','HEAD'),'branch':version('git','branch','--show-current'),'platform':platform.platform(),'machine':platform.machine(),'node':version('node','--version'),'go':version('go','version'),'python':sys.version,'compiler':version('cc','--version').splitlines()[0],'sources':hashes,'preparation_command':[sys.executable,'toy.py'],'serial_commands':[{'result':file,'argv':args,'cwd':str(cwd)} for file,args,cwd in commands],'binaries':{p.name:hashlib.sha256(p.read_bytes()).hexdigest() for p in (HERE/'build').iterdir() if p.suffix in ('.node','.dylib') or p.name in ('native-checks','artifact-check','go-probe','storage','wake')},'results':{p.name:hashlib.sha256(p.read_bytes()).hexdigest() for p in (HERE/'results').glob('*.json*') if p.name!='provenance.json' and not p.name.endswith('.tmp')},'limits':['One host, background desktop load uncontrolled.','No production backend, pool conformance result, or adoption approval.','Five timing trials per JS/Go/HTTP case; seven metadata/store/read-batch trials; five wake trials.']}
(HERE/'results/provenance.json').write_text(json.dumps(manifest,indent=2)+'\n')
print('Finished; provenance.json pins executed sources and results.',flush=True)
