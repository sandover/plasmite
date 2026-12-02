# Upgrade to Plasmite 2.0

## Open a new pool for 2.0

Plasmite 2.0 cannot open a 1.x pool. To keep its messages, stop writes to the old pool. Create an empty 2.0 pool with `plasmite --dir ./new pool create events --size 64M`, choosing a size large enough to hold the history. Then copy the messages in Bash or Zsh. Here `plasmite-1.3` is your saved 1.3 executable and `plasmite` is 2.0.

```bash
(set -o pipefail; plasmite-1.3 --dir ./old follow events --no-follow --format json | plasmite --dir ./new feed events)
```

The original pool stays intact. The copy keeps data and tags and assigns new sequence numbers and timestamps. Compare message counts before switching applications, and reset any saved reader checkpoints. If the copy fails partway through, retry into a fresh pool.

If you can start with an empty 2.0 pool, skip the copy.
