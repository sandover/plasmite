# Sensor devices and pool hosts

| Sensor connection | Writer | Pool location |
|---|---|---|
| Sensor attached to a Raspberry Pi | Local program using `pls feed` or a library | Pi |
| ESP32 or other Wi-Fi microcontroller | Board sends a UDP datagram to `pls serve` | Server host |
| USB serial or UART | `pls bridge` reads frames from the board | Computer running the bridge |

## Raspberry Pi

**Start with an 8 MiB pool for readings that require a flush receipt on SD card.** The Plasmite default is 4 MiB on all platforms. Use a larger pool if the reader needs more history.

```bash
pls pool create sensors --size 8M
pls feed sensors --durability flush '{"temp_c":21.4}'
```

On our [Pi 2 SD card](performance/raspberry-pi-2.md#why-some-flushes-took-400-ms), 4 of 288 individual flushes exceeded 100 ms at 8 MiB, compared with 34 at 1 MiB. Even at 8 MiB one took 630 ms. Measure on the target card if timing matters.

A local writer can keep recording while a remote reader is offline. Local programs open the pool directly. Remote readers require [a server](record/serving.md). See [Raspberry Pi installation and ARMv7 preview status](record/distribution.md#raspberry-pi-and-linux-armv7).

## Retention and recovery

A full pool overwrites its oldest messages. To size for an outage, measure the time between the oldest and newest records in a full pool at the expected peak rate. Allow extra history for the reader to catch up. Grouping samples in one message reduces overhead per reading.

[Measured capacity](performance/raspberry-pi-2.md#choosing-a-pool-size) for 64-byte JSON objects without tags, rounded down to whole minutes at 10 messages/s.

| Pool | Messages retained | History |
|---:|---:|---:|
| 1 MiB | 3,172 | 5 min |
| 4 MiB (default) | 12,852 | 21 min |
| 8 MiB | 25,756 | 42 min |

Resume from the last sequence processed in order. If the reader finished 100 and the pool still holds 101, it can resume with `--after 100`. If the oldest record is 120, sequences 101–119 are lost. The [Python reconnect example](cookbook.md#reconnect-a-python-reader) stops on this gap. CLI `fetch` exits 9. CLI `follow` reports the gap and continues at 120. A replacement pool restarts numbering, so discard the old checkpoint.

## UDP pool host

Use UDP only on a trusted network. Anyone who can reach the UDP listener can write without authentication. Adding `--udp-follow` also allows unauthenticated reads. Datagrams are unencrypted and can be lost, duplicated or reordered. A reading lost before storage has no pool sequence to replay. Use [HTTPS](record/serving.md) for authentication or a stored receipt.

### Start the pool host

Run on the host. Omit the first command if the pool already exists.

```bash
pls pool create sensors
pls serve --udp=0.0.0.0:9701
```

| Setting | Value |
|---|---|
| Destination | Host LAN address, shown below as `192.168.1.20` |
| Port | UDP 9701 |
| Pool | `sensors` |
| Listener | `0.0.0.0` binds all IPv4 interfaces. Bare `--udp` binds loopback only. |

Find the host address with `ipconfig getifaddr en0` on macOS Wi-Fi, `hostname -I` on Linux or `ipconfig` on Windows. Select the interface on the board’s network. Reserve a stable address if the board stores it in firmware.

### Verify delivery

Run `pls follow sensors` on the host. From a second terminal or another machine on the board’s network, send one datagram.

```bash
printf 'sensors\0{"data":{"temp_c":21.4}}' | nc -u -w1 192.168.1.20 9701
```

The reader should display `{"temp_c":21.4}`. If only local delivery works, check the listener address and inbound UDP firewall rule.

### Datagram format

Each datagram contains a UTF-8 pool name, one zero byte (shown as `\0`) and a [feed body](../spec/udp/v2/SPEC.md#feed-messages).

```text
sensors\0{"data":{"temp_c":21.4},"tags":["kitchen"],"meta":{"source":"esp32-kitchen"}}
```

| JSON field | Type | Required |
|---|---|---|
| `data` | Object | Yes |
| `tags` | Array of nonempty strings | No |
| `meta.source` | Device label, 1–64 UTF-8 bytes without control characters | No |

For binary readings, see [Send raw bytes](cookbook.md#send-raw-bytes-without-plasmite-on-the-device).

## Board examples

Both examples send one sample per second. Set the Wi-Fi credentials, host address and sensor function. The datagram format was tested with `nc`. The board examples have not been tested on hardware.

### MicroPython

```python
import json, network, socket, time

POOL_HOST = ("192.168.1.20", 9701)

def read_temp():
    return 21.4  # replace with your sensor code

wlan = network.WLAN(network.STA_IF)
wlan.active(True)
wlan.connect("your-wifi", "your-password")
while not wlan.isconnected():
    time.sleep(0.2)

sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
while True:
    reading = {"data": {"temp_c": read_temp()}, "tags": ["kitchen"]}
    sock.sendto(b"sensors\0" + json.dumps(reading).encode(), POOL_HOST)
    time.sleep(1)
```

### Arduino on ESP32

```cpp
#include <WiFi.h>
#include <WiFiUdp.h>

const char* POOL_HOST = "192.168.1.20";
WiFiUDP udp;

float readTemp() {
  return 21.4;  // replace with your sensor code
}

void setup() {
  WiFi.begin("your-wifi", "your-password");
  while (WiFi.status() != WL_CONNECTED) delay(200);
}

void loop() {
  udp.beginPacket(POOL_HOST, 9701);
  udp.print("sensors");
  udp.write((uint8_t)0);
  udp.printf("{\"data\":{\"temp_c\":%.1f},\"tags\":[\"kitchen\"]}", readTemp());
  udp.endPacket();
  delay(1000);
}
```

## Read stored messages

```bash
pls follow sensors --tag kitchen            # live readings tagged kitchen
pls fetch sensors --since 1h | jq .data     # retained readings from the last hour
```

The server prints the browser URL ending in `/ui`. See [library examples](api-examples.md) for programmatic reads.

## Keep the host running

Stop the foreground server before installing the service.

```bash
pls serve install --udp=0.0.0.0:9701
pls serve status --all
```

[Boot service setup](record/serving.md#start-a-server-at-boot) covers systemd on Linux, launchd on macOS and Windows services.

## Wired boards

`pls bridge` accepts checksummed frames over USB serial or UART and can send commands back to the board. See [serial setup](cookbook.md#connect-a-sensor-over-serial) and the [frame format](../spec/udp/v2/SPEC.md#serial-frames).
