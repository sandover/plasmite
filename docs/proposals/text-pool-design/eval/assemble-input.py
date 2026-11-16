"""Assemble a public-only prompt; never import the scoring key."""
import json,sys
from pathlib import Path
root=Path(__file__).parent
mode=sys.argv[1] if len(sys.argv)>1 else 'retest'
if mode=='retest':description=(root/'description-v2.md').read_text();questions=(root/'retest-questions-v2.json').read_text()
elif mode=='artifact':description=json.loads((root/'pool-32768.jsonl').read_bytes()[:8192])['readme'];questions=(root/'artifact-questions.json').read_text()
else:raise SystemExit('mode must be retest or artifact')
print('Use only the supplied description and explicit quiz inputs. Return the requested JSON answer object.\n\n'+description+'\n\nQUIZ\n'+questions)
