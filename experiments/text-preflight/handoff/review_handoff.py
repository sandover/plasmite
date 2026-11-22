from pathlib import Path
import sys
from time import perf_counter_ns

import plasmite
from plasmite._views import backend

assert backend.__name__ == "plasmite._views_native", backend
directory, payload, count = sys.argv[1:]
data = Path(payload).read_bytes()
with plasmite.Client(directory) as client:
    with client.open_pool("events") as writer, client.open_pool("events") as pool:
        with pool.follow() as reader:
            start = perf_counter_ns()
            for seq in range(1, int(count) + 1):
                written = writer.feed(data, format="json")
                message = reader.next(wait=2)
                assert written.seq == seq and message.seq == seq and message.field("value") == 21
            print(perf_counter_ns() - start)
