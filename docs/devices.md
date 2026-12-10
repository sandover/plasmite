# Send readings from a microcontroller

A microcontroller can put readings into a pool without running Plasmite. The board sends each reading as one UDP datagram over Wi-Fi. A machine on the same network runs Plasmite, receives the datagram and stores it as a message. People and programs then read the pool as usual.

```text
 ESP32 or other board                  pool host                             readers
 (no Plasmite)                         (runs pls serve)
┌──────────────────┐  UDP, port 9701  ┌──────────────────┐   pool file   ┌──────────────────┐
│ sensor code      │ ───────────────▶ │ pls serve --udp  │ ────────────▶ │ pls follow       │
│ sends a datagram │    over Wi-Fi    │ stores a message │               │ browser, scripts │
└──────────────────┘                  └──────────────────┘               └──────────────────┘
```

The board needs to know three things: the pool host's network address, the UDP port (9701 by default) and the pool name. The pool host can be any Mac, Linux or Windows machine, or a Raspberry Pi, that stays on while the board sends.

## Start the pool host

Create a pool and start the server so it accepts readings from your network:

```bash
pls pool create sensors
pls serve --udp=0.0.0.0:9701
```

Bare `--udp` listens only on `127.0.0.1`, which a board can't reach, so give it `0.0.0.0` to listen on every network. If your computer asks whether to allow incoming connections, allow them.

Find the address the board should send to:

| Host | Command |
| --- | --- |
| macOS (Wi-Fi) | `ipconfig getifaddr en0` |
| Linux or Raspberry Pi | `hostname -I` |
| Windows | `ipconfig`, then the IPv4 address of the active adapter |

The examples below use `192.168.1.20`. Your router may give the host a new address after a restart. To keep the board's setting valid, reserve the address in your router.

## Check the path before you flash anything

In a second terminal on the host, watch the pool:

```bash
pls follow sensors
```

In a third terminal, pretend to be the board. Send to the host's network address, the way the board will:

```bash
printf 'sensors\0{"data":{"temp_c":21.4}}' | nc -u -w1 192.168.1.20 9701
```

The `follow` terminal prints a line like `12:30:55  #1  {"temp_c":21.4}`. Run the same `nc` line from another computer on the network to check that the host's firewall lets readings in.

## Send from the board

Each datagram holds the pool name, one zero byte, then a JSON object. The object needs `data`, which becomes the message's payload. It can also carry `tags` and a `meta.source` label for the board:

```text
sensors\0{"data":{"temp_c":21.4},"tags":["kitchen"],"meta":{"source":"esp32-kitchen"}}
```

Both examples send one reading a second. Replace `read_temp`, the Wi-Fi name and password, and the host address with your own.

Neither example has run on a board yet. Both send the same bytes as the `nc` check, which has.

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

A board can also send raw bytes instead of JSON, for example a packed binary reading. [Send raw bytes](cookbook.md#send-raw-bytes-without-plasmite-on-the-device)

## What UDP gives up

UDP keeps the board's code to a few lines, but it guarantees nothing. The board gets no confirmation, and a reading can go missing, arrive twice or arrive out of order. Anyone on the network can write to any pool, so use UDP on a network you control, for readings where the next one makes up for a lost one. For a receipt or authentication, send over HTTPS. [Serving guide](record/serving.md)

## Use the readings

The pool keeps the most recent readings, up to its size, whether or not anyone is watching:

```bash
pls follow sensors --tag kitchen             # new kitchen readings as they arrive
pls fetch sensors --since 1h | jq .data      # the last hour, as JSON
```

The server prints a local address ending in `/ui`; open it and select `sensors` to watch readings in a browser. Programs read the same pool through the [language libraries](api-examples.md).

Plasmite stores about 100 bytes of envelope with every message. A board that samples many times a second should send a batch of samples in each datagram, such as `{"data":{"temp_c":[21.4,21.5,21.5]}}`. Size the pool for the history you want with `pool create --size`. [Feed messages](../spec/udp/v2/SPEC.md#feed-messages)

## Keep the host running

To start the server at boot and restart it after a failure, install it as a service with the same UDP option:

```bash
pls serve install --udp=0.0.0.0:9701
pls serve status --all
```

`serve install` uses systemd on Linux, a LaunchDaemon on macOS and a Windows service. [Start a server at boot](record/serving.md#start-a-server-at-boot)

## Wired boards

A board on USB serial or a UART sends the same JSON, wrapped in a checksummed frame. `pls bridge`, running on the computer it plugs into, writes each frame to a pool and can send commands back. It runs on macOS and Linux. See [Connect a sensor over serial](cookbook.md#connect-a-sensor-over-serial) and the [frame format](../spec/udp/v2/SPEC.md#serial-frames).

## Run Plasmite on the board

A Linux board, such as a Raspberry Pi, can run Plasmite itself and keep its own pools, so readings survive network outages and programs on the board share them without a network. Linux ARM64 is supported; the 32-bit ARMv7 build is in preview. [Raspberry Pi setup](record/distribution.md#raspberry-pi-and-linux-armv7)
