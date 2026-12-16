# Plasmite cookbook

Short recipes for everyday tasks, from the shell and from Python, Node and Go. The [CLI guide](cli.md) explains the rules behind them, and the [2.0 contract](../spec/v2/SPEC.md) specifies them. Agent handoffs and progress pages live in [Plasmite for agents](agents.md).

- [Log events and watch them](#log-events-and-watch-them)
- [Gate a deploy on CI](#gate-a-deploy-on-ci)
- [Capture command output](#capture-command-output)
- [Keep a rolling system log](#keep-a-rolling-system-log)
- [Let several programs write to one pool](#let-several-programs-write-to-one-pool)
- [Read only the messages you need](#read-only-the-messages-you-need)
- [Resume after a restart](#resume-after-a-restart)
- [Reconnect a Python reader](#reconnect-a-python-reader)
- [Save history to a file and replay it](#save-history-to-a-file-and-replay-it)
- [Chat between two terminals](#chat-between-two-terminals)
- [Share a pool with a teammate](#share-a-pool-with-a-teammate)
- [Collect sensor readings over UDP](#collect-sensor-readings-over-udp)
- [Connect a sensor over serial](#connect-a-sensor-over-serial)
- [Run a sensor script at boot](#run-a-sensor-script-at-boot)
- [Record TouchOSC messages](#record-touchosc-messages)
- [Ask a question and wait for the answer](#ask-a-question-and-wait-for-the-answer)
- [Save a checkpoint in a library](#save-a-checkpoint-in-a-library)

## Log events and watch them

```bash
plasmite feed builds --create '{"step": "compile", "status": "ok"}'
plasmite feed builds '{"step": "test", "status": "failed"}'
plasmite follow builds --last 10     # in another terminal
plasmite fetch builds --since 1h     # later, to review
```

`follow` prints the ten newest messages and then each new one as it arrives. `fetch` prints the last hour and exits.

## Gate a deploy on CI

```bash
# Deploy job: wait until this run's tests pass.
plasmite follow "ci-$CI_RUN_ID" --create --since oldest --tag ok --one > /dev/null && ./deploy.sh

# Test job: announce success.
./run-tests.sh && plasmite feed "ci-$CI_RUN_ID" --create --tag ok '{"step": "test", "status": "ok"}'
```

Both jobs set `CI_RUN_ID` to the same value. `--since oldest` catches a result that arrived before the deploy job started, and `--one` exits as soon as one matching message appears.

## Capture command output

```bash
set -o pipefail
cargo build 2>&1 | plasmite feed builds --create --input-format lines
plasmite fetch builds --last 10
```

Each line becomes a message such as `{"line": "warning: unused variable"}`. `2>&1` includes stderr, and `pipefail` makes the pipeline fail when the build fails.

## Keep a rolling system log

```bash
plasmite pool create syslog --size 64M
journalctl -o json -f | plasmite feed syslog                  # Linux
/usr/bin/log stream --style ndjson | plasmite feed syslog     # macOS
```

The pool never grows past 64 MiB. New entries displace the oldest ones. To search the recent window, use the field your collector writes.

```bash
plasmite fetch syslog --since 30m | jq -c 'select((.data.MESSAGE // .data.eventMessage) | strings | test("panic"))'
```

## Let several programs write to one pool

```bash
plasmite feed events --create --tag deploy --tag api '{"service": "api", "sha": "f4e5d6c"}'  # deploy script
plasmite feed events --tag error '{"service": "api", "msg": "latency spike"}'  # health check
plasmite feed events --tag metric '{"service": "web", "rps": 1420}'            # metrics job
plasmite follow events --tag error                                             # on-call terminal
```

After the first command creates the pool, each writer can append independently. Each append gets the next sequence number, and each reader picks its messages by tag.

## Read only the messages you need

```bash
plasmite follow events --tag error
plasmite fetch events --since 1h --tag deploy --tag api
plasmite fetch events --last 100 | jq -c 'select(.data.service == "api")'
```

Repeated `--tag` options require every tag. Use `jq` to filter on fields inside `data`.

## Resume after a restart

```bash
last=$(cat sensors.last 2>/dev/null || echo 0)
plasmite follow sensors --after "$last" | while read -r msg; do
  jq -c .data <<<"$msg" || exit
  jq .seq <<<"$msg" > sensors.last
done
```

`sensors.last` holds the last sequence the script handled. An initial zero starts at sequence one. If the pool overwrote messages while the script was down, `follow` reports a `RetentionGap` on stderr and continues with the oldest message it still holds. The [library checkpoint recipes](#save-a-checkpoint-in-a-library) show the same pattern with explicit gap handling.

Save the sequence only after handling the message successfully. Keep the checkpoint with its pool and discard it if you replace the pool, because the new pool starts at sequence 1. A gap reports which sequence numbers expired, even when you filter by tag. If missing a matching message would leave your application in an inconsistent state, rebuild from a trusted snapshot before applying more updates.

## Reconnect a Python reader

From a checkout, use [resume_follow.py](../examples/resume_follow.py) to follow one unfiltered pool. Connect to the HTTPS server first. Replace 42 with the last sequence you processed, or use 0 to start at sequence 1.

```bash
plasmite access connect https://pi.local:8443
uv run --with plasmite python examples/resume_follow.py https://pi.local:8443/sensors --after 42
```

The example retries HTTPS I/O errors after 250 ms, doubling the delay up to 5 seconds. On a trusted LAN, add `--udp udp://pi.local:9701/sensors` to start over UDP against the same pool. If UDP skips a sequence, reports progress beyond the next expected sequence or loses contact, the reader switches to HTTPS from the last contiguous sequence and stays there.

The checkpoint lives in memory. To survive a process restart, [save it after handling each message](#save-a-checkpoint-in-a-library). If records expire, the example stops with `RetentionGapError`. The example checks sequence numbers only. It cannot detect a pool replaced under the same name during an outage. Stop the reader before replacing the pool and reset its checkpoint because sequence numbers start over.

## Save history to a file and replay it

```bash
(
  set -e
  size=$(plasmite --format json pool info events | jq -er '.file_size')
  plasmite fetch events --since 1h > incident.jsonl
  plasmite pool create replay --size "$size"
  plasmite feed replay < incident.jsonl
  plasmite fetch replay > replayed.jsonl
  test "$(wc -l < incident.jsonl)" -eq "$(wc -l < replayed.jsonl)" || {
    printf '%s\n' 'Replay retained fewer messages than the export. Keep incident.jsonl.' >&2
    exit 1
  }
  plasmite fetch replay --tag error
)
```

The recipe gives the fresh local destination the same capacity as the source and checks its retained count before you use it. Keep the export until you verify the replay. Saved messages keep their data, tags and declared source. The destination pool gives each one a new sequence and time.

## Chat between two terminals

```bash
plasmite duplex chat --create --last 20
```

Run this in two terminals and type `{"from":"ana","text":"hi"}` in either. Both terminals show the message on one line, for example `14:02:11  #1  {"from":"ana","text":"hi"}`. Press Ctrl+C to leave.

## Share a pool with a teammate

Follow the [pool-sharing walkthrough](record/serving.md#share-your-first-pool) to start a server, invite a teammate and read a pool from their machine.

## Collect sensor readings over UDP

This recipe runs Plasmite on both ends of the link. For a microcontroller that sends readings without Plasmite, start with [Send readings from a microcontroller](devices.md).

```bash
plasmite pool create sensors
plasmite serve --udp-follow                                                  # server
plasmite follow udp://127.0.0.1:9701/sensors --since oldest                   # dashboard, in another terminal
plasmite feed udp://127.0.0.1:9701/sensors --tag sensor '{"temp_c": 21.4}'      # sensor, in a third terminal
```

`--udp` lets UDP clients send; `--udp-follow` also lets them read, and turns on `--udp`. The default listener accepts only local traffic at `127.0.0.1:9701`. A successful send confirms the operating system accepted the datagram. Readings can disappear, duplicate or arrive out of order. Anyone who can reach a listener with `--udp-follow` can read and write. Use UDP on a trusted network for frequent readings, where the next reading makes up for a lost one. See the [UDP serving guide](record/serving.md#send-and-read-over-udp) for addresses and size limits.

### Send JSON without Plasmite on the device

Start the server above. From another terminal, send the pool name, one zero byte, and a JSON object containing `data`.

```sh
printf 'sensors\0{"data":{"temp_c":21.4},"tags":["sensor"]}' | nc -u -w1 127.0.0.1 9701
plasmite fetch sensors --last 1
```

To accept readings from other machines, add `--udp=0.0.0.0:9701` or the host's network address to `serve`, and send to the host's network address. For device code, send the same bytes in one UDP datagram; [Send readings from a microcontroller](devices.md) has MicroPython and Arduino examples. [Wire format](../spec/udp/v2/SPEC.md#feed-messages)

### Send raw bytes without Plasmite on the device

The datagram contains the pool name, a zero separator, a zero byte that marks the body as raw bytes, and the payload. This sends the two bytes `0x15 0x04` to `sensors`. The message carries a byte field at `data.bytes`. In JSON output, that field appears as a Base64 string with the marker `"/data/bytes": "bytes/base64"` in `meta.types`.

```bash
python3 - <<'PY'
import socket

with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sender:
    sender.sendto(b"sensors\x00\x00\x15\x04", ("127.0.0.1", 9701))
PY
```

## Connect a sensor over serial

On macOS or Linux, give `bridge` a USB serial or UART device and two local pools.

```console
plasmite pool create readings commands
plasmite --source imu-port bridge serial:///dev/ttyACM0 --into readings --commands commands --tag imu
plasmite follow readings
```

Run the third command in another terminal. Substitute your serial device path for `/dev/ttyACM0`. The bridge stores readings in `readings` and sends new messages from `commands` back to the device. It uses 460,800 baud by default. Set `--baud` to one of `9600`, `19200`, `38400`, `57600`, `115200`, `230400` or `460800`. Change the 512-byte outbound limit with `--max-frame`. The bridge skips malformed input and oversized commands, and prints counts when it stops. If the device disconnects, run `bridge` again after reconnecting. Each start listens for commands written after startup. Check the device state before resending a command interrupted by a disconnect. [Serial frame contract](../spec/udp/v2/SPEC.md#serial-frames)

## Run a sensor script at boot

Devices that send over UDP need no script: [install the server](devices.md#keep-the-host-running) with its UDP option instead. When readings come from a program on the host, such as a script that polls a sensor wired to a Raspberry Pi, let systemd start the script and restart it if it fails. First create an executable `/home/sensors/collect.sh` for the `sensors` account. Its commands can pipe readings to `plasmite --dir /home/sensors/.plasmite/pools feed sensors --create`. Use absolute paths for binaries if the service's search path differs from your shell's.

Save `/etc/systemd/system/sensor-collector.service`:

```ini
[Unit]
Description=Sensor collector
RequiresMountsFor=/home/sensors/.plasmite

[Service]
User=sensors
ExecStart=/home/sensors/collect.sh
Restart=on-failure

[Install]
WantedBy=multi-user.target
```

```bash
sudo systemctl enable --now sensor-collector.service
journalctl -u sensor-collector.service -n 20
```

A restarted process may have to resend a reading whose write was interrupted. If duplicates matter, give each reading an application ID and check retained history for that ID before resending. To serve the pools at boot too, use [the server installer](record/serving.md#start-a-server-at-boot).

## Record TouchOSC messages

[TouchOSC](https://hexler.net/touchosc) sends Open Sound Control (OSC) messages over UDP. From a checkout of this repository:

```bash
uv run examples/osc_to_json.py | plasmite feed osc --create --tag osc
uv run examples/osc_to_json.py --send-test     # in a second terminal
plasmite fetch osc --last 1
```

The adapter turns each OSC message into data such as `{"address": "/fader/1", "args": [0.75]}`. To record a phone, start the adapter with `--host 0.0.0.0` on a trusted network and point a TouchOSC UDP connection at this computer's address, port 9000.

## Ask a question and wait for the answer

```bash
q=$(plasmite feed project --tag question '{"from": "deploy-bot", "ask": "Which port does staging use?"}' | jq .seq)
plasmite follow project --since "$q" --tag "answer:$q" --one | jq -r .data.text
```

Whoever answers tags the reply with the question's sequence number:

```bash
plasmite feed project --tag "answer:$q" '{"from": "alice", "text": "9743"}'
```

The `answer:<seq>` tag gives each question its own reply channel, so `--one` returns this question's answer and nothing else. Starting at the question's sequence catches a reply that landed before you began waiting. Agents use the same pattern through MCP; see [Ask and wait for an answer](agents.md#ask-and-wait-for-an-answer).

## Save a checkpoint in a library

The [API examples](api-examples.md) show how to feed and read in each library. These recipes follow a pool and save a checkpoint to disk, like [Resume after a restart](#resume-after-a-restart). If the pool overwrote messages while the program was down or behind, the read raises `RetentionGap`: `missing` is the first sequence lost and `next_seq` the oldest one still retained. These programs log the lost range and continue at `next_seq`. An application that can't accept missing messages would rebuild its state there instead.

### Python

Install with `uv add plasmite`. See the [Python README](../bindings/python/README.md) for more.

```python
from pathlib import Path
from plasmite import RetentionGapError, open

checkpoint = Path("sensors.last")
last = int(checkpoint.read_text()) if checkpoint.exists() else 0

with open("sensors", create=True) as pool:
    while True:
        try:
            with pool.follow(after=last) as reader:
                for msg in reader:
                    print(msg.seq, msg.data)
                    last = msg.seq
                    checkpoint.write_text(str(last))
        except RetentionGapError as gap:
            last = gap.next_seq - 1
            print(f"Missed {gap.missing} through {last}. Resuming at {gap.next_seq}.")
```

### Node

Install with `npm install plasmite` (Node.js 24 or newer). Save these as `.mjs` files. See the [Node README](../bindings/node/README.md) for more.

```js
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { ErrorKind, openPool } from "plasmite";

const checkpoint = "sensors.last";
let last = existsSync(checkpoint) ? Number(readFileSync(checkpoint, "utf8")) : 0;

const pool = await openPool("sensors", { create: true });
for (;;) {
  try {
    for await (const msg of await pool.follow({ after: last })) {
      console.log(msg.json);
      last = msg.seq;
      writeFileSync(checkpoint, String(last));
    }
  } catch (err) {
    if (err.kind !== ErrorKind.RetentionGap) throw err;
    last = err.nextSeq - 1;
    console.log(`Missed ${err.missing} through ${last}. Resuming at ${err.nextSeq}.`);
  }
}
```

Sequences use safe integer numbers. Message times use `bigint` nanoseconds.

### Go

Install with `go get github.com/sandover/plasmite/bindings/go/v2`; the package links against the Plasmite library, described in the [Go README](../bindings/go/README.md). The `must` helper stops the program on any error.

```go
package main

import (
	"context"
	"errors"
	"fmt"
	"log"
	"os"
	"strconv"

	"github.com/sandover/plasmite/bindings/go/v2"
)

const checkpoint = "sensors.last"

func main() {
	pool := must(plasmite.Open(context.Background(), "sensors", plasmite.Create))
	defer pool.Close()

	var last uint64
	if saved, err := os.ReadFile(checkpoint); err == nil {
		last = must(strconv.ParseUint(string(saved), 10, 64))
	} else if !errors.Is(err, os.ErrNotExist) {
		log.Fatal(err)
	}
	for {
		err := follow(pool, &last)
		var gap *plasmite.Error
		if !errors.As(err, &gap) || gap.Kind != plasmite.ErrorRetentionGap {
			log.Fatal(err)
		}
		last = gap.NextSeq - 1
		fmt.Printf("Missed %d through %d. Resuming at %d.\n", gap.Missing, last, gap.NextSeq)
	}
}

// follow prints and saves each message after the checkpoint.
func follow(pool *plasmite.Pool, last *uint64) error {
	reader, err := pool.Follow(context.Background(), plasmite.After(*last))
	if err != nil {
		return err
	}
	defer reader.Close()
	for {
		msg, err := reader.Next(context.Background())
		if err != nil {
			return err
		}
		fmt.Println(msg.Seq(), string(msg.Data()))
		*last = msg.Seq()
		if err := os.WriteFile(checkpoint, []byte(strconv.FormatUint(*last, 10)), 0o644); err != nil {
			return err
		}
	}
}

func must[T any](value T, err error) T {
	if err != nil {
		log.Fatal(err)
	}
	return value
}
```
