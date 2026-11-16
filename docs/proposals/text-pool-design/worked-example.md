# Exact reference-file example

This is an offline generated candidate fixture, not a production pool or a
writer/durability test. Open [the 32 KiB artifact](eval/pool-32768.jsonl).
It embeds its own guide in its first JSON object.

The file has four checkpoint entries starting at byte 10240 and a 22016-byte
record region starting at 10752. Its controls retain sequences
108 through 180.
For message 151, checkpoint 128 occupies slot zero at byte 10240:

```json
{"kind":"checkpoint","seq":"00000000000000000128","at":"00000000000000027456","crc32c":"e71d444b"}
```

Its address **27456** identifies a record with a **192-byte** prefix,
a **58-byte** body and **256** allocated bytes.
The body starts at **27648**. Its exact decoded JSON is:

```json
{"meta":{"tags":["sample"]},"data":{"i":128,"text":"雪"}}
```

Seek 151 by following lengths from 128 and skipping **23 earlier headers**.
The [geometry oracle](eval/index-model.py) and
[artifact checker](eval/check-artifacts.py) verify these addresses and CRCs.
Fields/offsets describe this candidate, not the earlier 4 KiB working prototype.
The [frozen v2 description](eval/description-v2.md) is what the successful Luna
retest received; the [eval report](description-eval.md) records inputs and limits.
