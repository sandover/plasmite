# Upgrade to Plasmite 2.0

This guide copies a 1.x pool's messages into 2.0. The [2.0 release notes](../../CHANGELOG.md#upgrading-from-1x) list the other changes: removed commands and options, library updates and server changes.

## Open a new pool for 2.0

Plasmite 2.0 cannot open a 1.x pool. To keep its messages, stop writes to the old pool and use [`uvx`](https://docs.astral.sh/uv/getting-started/installation/) to run both versions before upgrading your usual install. In this Bash or Zsh example, replace `./old` with your current pool directory, `events` with your pool name, and `64M` with a size large enough to hold the history.

```bash
uvx --no-build plasmite@2.0.0 --dir ./new pool create events --size 64M &&
(set -o pipefail; uvx --no-build plasmite@1.3.0 --dir ./old follow events --no-follow --format json |
  uvx --no-build plasmite@2.0.0 --dir ./new feed events)
```

If `uvx` can't find a 1.3 wheel for your platform, use your existing 1.3 executable or run `bin/plasmite` from an extracted [1.3 release archive](https://github.com/sandover/plasmite/releases/tag/v1.3.0) in place of the 1.3 `uvx` command.

The original pool stays intact. The copy keeps data and tags and assigns new sequence numbers and timestamps. Compare message counts before switching applications, and reset any saved reader checkpoints. If the copy fails partway through, retry into a fresh pool. Then [install 2.0](distribution.md#install-matrix) as usual and point your applications at the new pool directory.

If you can start with an empty 2.0 pool, skip the copy.

### If a legacy message has an empty tag

1.3 allowed an empty string as a tag. 2.0 rejects it and stops the import at that message. If the copy reports `tags must not contain an empty string`, export the original history and remove empty tags while keeping the messages and their other tags.

```bash
uvx --no-build plasmite@1.3.0 --dir ./old follow events --no-follow --format json > old.jsonl &&
python3 -c 'import json, sys
for line in sys.stdin:
    message = json.loads(line)
    message["meta"]["tags"] = [tag for tag in message["meta"]["tags"] if tag != ""]
    print(json.dumps(message, allow_nan=False))
' < old.jsonl > import.jsonl
```

Create a fresh 2.0 pool and feed it from `import.jsonl`. Compare the message counts before switching applications.
