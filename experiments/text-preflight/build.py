"""Build isolated probe helpers, leaving the production crate untouched."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

HERE = Path(__file__).resolve().parent
LITE3 = Path(os.environ.get('LITE3_ROOT', '/Users/brandonharvey/src/lite3'))
BUILD = HERE / 'build'
BUILD.mkdir(exist_ok=True)
flags = ['-O3', '-DNDEBUG', '-fPIC', '-std=c11', '-I' + str(LITE3 / 'lib'), '-I' + str(HERE / 'native')]
sources = [HERE / 'native/index.c', HERE / 'native/utf8.c', LITE3 / 'lib/yyjson/yyjson.c']
origin=json.loads((HERE/'native/origin.json').read_text())
assert hashlib.sha256(sources[-1].read_bytes()).hexdigest()==origin['yyjson_sha256'], 'numeric helper source changed'
objects = []
for source in sources:
    obj = BUILD / (source.stem + '.o')
    subprocess.run(['cc', *flags, '-c', str(source), '-o', str(obj)], check=True)
    objects.append(str(obj))
assert sys.platform == 'darwin', 'This run uses the Darwin-specific wake capsule; port its runner explicitly.'
subprocess.run(['cc', '-dynamiclib', *objects, '-Wl,-install_name,' + str(BUILD / 'libscan.dylib'), '-o', str(BUILD / 'libscan.dylib')], check=True)
node_include = Path(shutil.which('node')).resolve().parents[1] / 'include/node'
subprocess.run(['cc', *flags, '-I' + str(node_include), '-bundle', '-undefined', 'dynamic_lookup', str(HERE / 'native/addon.c'), *objects, '-o', str(BUILD / 'validate.node')], check=True)
subprocess.run(['cc','-O1','-g','-std=c11','-D_DARWIN_C_SOURCE','-fsanitize=address,undefined','-fno-omit-frame-pointer','-I'+str(LITE3/'lib'),'-I'+str(HERE/'native'),str(HERE/'native/checks.c'),*[str(p) for p in sources],'-o',str(BUILD/'native-checks')],check=True)
manifest = {'flags': flags, 'compiler': subprocess.check_output(['cc','--version'],text=True).splitlines()[0],
            'sources': {str(p): hashlib.sha256(p.read_bytes()).hexdigest() for p in sources + [HERE / 'native/index.h', HERE / 'native/addon.c']}}
(HERE / 'results/build.json').write_text(json.dumps(manifest, indent=2) + '\n')
print('Built isolated C scanner and Node helper')
