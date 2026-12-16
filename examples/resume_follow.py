"""Follow one stable, unfiltered pool across network interruptions.

Pass the HTTPS pool URL. Optionally start on the same pool's UDP endpoint
on a trusted LAN. After packet loss, stay on HTTPS for ordered delivery.
"""

import argparse
import sys
import time

import plasmite


def messages(https, *, after=0, udp=None):
    """Resume after the last message the consumer finished handling."""
    delay = 0.25
    while True:
        try:
            with plasmite.open(udp or https) as pool, pool.follow(after=after) as reader:
                events = reader.events() if udp else reader
                for event in events:
                    if isinstance(event, plasmite.UdpProgress):
                        if event.next_seq > after + 1:
                            break
                        continue
                    if isinstance(event, plasmite.UdpSkip):
                        break
                    if event.seq <= after:
                        continue
                    if event.seq != after + 1:
                        if udp:
                            break
                        raise RuntimeError(f"expected sequence {after + 1}, got {event.seq}")
                    yield event
                    after = event.seq
                    delay = 0.25
                else:
                    return
        except plasmite.IoError as error:
            print(f"Read interrupted after {after}: {error}", file=sys.stderr)
            if not udp:
                time.sleep(delay)
                delay = min(5, delay * 2)
        if udp:
            print(f"Switching to HTTPS after {after}", file=sys.stderr)
            udp = None


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("https", help="HTTPS URL of the pool")
    parser.add_argument("--udp", help="UDP URL of the same pool")
    parser.add_argument("--after", type=int, default=0, help="last sequence handled")
    args = parser.parse_args()
    if not args.https.startswith("https://") or (args.udp and not args.udp.startswith("udp://")):
        parser.error("supply an HTTPS pool URL and, optionally, a UDP pool URL")
    for message in messages(args.https, after=args.after, udp=args.udp):
        print(message.json, flush=True)
