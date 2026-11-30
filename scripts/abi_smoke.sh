#!/usr/bin/env bash
# Purpose: Build+link smoke test for the libplasmite C ABI.
# Exports: None (script only).
# Role: CI/local guard against ABI drift or missing symbols.
# Invariants: Uses repo-local include/ and target/ outputs.
# Notes: Writes temp artifacts under .scratch/.
# Notes: Expects libplasmite built in target/debug or target/release.
# Notes: To test mixed versions, also pass a checkout of v1.3.0 built with cargo build --lib.

set -euo pipefail

root_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$root_dir"

build_dir=${1:-"$root_dir/target/debug"}
if [[ ! -d "$build_dir" ]]; then
  echo "build directory not found: $build_dir" >&2
  exit 1
fi

mkdir -p .scratch
work_dir=$(mktemp -d .scratch/abi-smoke.XXXXXX)
trap 'rm -rf "$work_dir"' EXIT
mkdir -p "$work_dir/pools"

cat > "$work_dir/abi_smoke.c" <<'C'
#include "plasmite.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int fail(const char *label, pls_error_t *err) {
    fprintf(stderr, "%s failed", label);
    if (err && err->message) {
        fprintf(stderr, ": %s", err->message);
    }
    fprintf(stderr, "\n");
    if (err) {
        pls_error_free(err);
    }
    return 1;
}

int main(int argc, char **argv) {
    if (argc < 2) {
        fprintf(stderr, "usage: %s <pool_dir>\n", argv[0]);
        return 1;
    }

    pls_client_t *client = NULL;
    pls_pool_t *pool = NULL;
    pls_error_t *err = NULL;

    if (pls_abi_major() != PLS_ABI_MAJOR) {
        fprintf(stderr, "Plasmite ABI major %u required, loaded %u\n",
                PLS_ABI_MAJOR, pls_abi_major());
        return 1;
    }

    if (pls_client_new(argv[1], &client, &err) != 0) {
        return fail("pls_client_new", err);
    }

    const pls_open_options_t open = { sizeof open, 1, "smoke-writer" };
    if (pls_pool_open(client, "smoke", &open, &pool, &err) != 0) {
        pls_client_free(client);
        return fail("pls_pool_open", err);
    }
    pls_pool_info_t info = {0};
    if (pls_pool_info(pool, &info, &err) != 0) {
        return fail("inspect empty pool", err);
    }
    if (info.path.len == 0 || info.file_size == 0 || info.oldest_seq != 0 ||
        info.newest_seq != 0 || info.about.data != NULL || info.example_json.data != NULL) {
        return fail("inspect empty bounds and description", NULL);
    }
    pls_pool_info_free(&info);

    const pls_text_t tags[] = {{(const uint8_t *)"smoke", 5}};
    const char *json = "{\"kind\":\"smoke\"}";
    const pls_message_t *message = NULL;
    const pls_feed_options_t feed = {
        .struct_size = sizeof(feed),
        .tags = tags,
        .tags_len = 1,
    };
    if (pls_pool_feed(
            pool, PLS_FEED_JSON,
            (const uint8_t *)json,
            strlen(json),
            &feed,
            &message,
            &err) != 0) {
        pls_pool_free(pool);
        pls_client_free(client);
        return fail("pls_pool_feed", err);
    }

    if (pls_message_seq(message) != 1 || pls_message_sender(message, &(size_t){0}) != NULL) {
        return 1;
    }
    pls_pool_list_t pools = {0};
    if (pls_pool_list(client, &pools, &err) != 0) {
        return fail("list populated pool", err);
    }
    if (pools.len != 1 || pools.entries[0].oldest_seq != 1 || pools.entries[0].newest_seq != 1) {
        return fail("list populated bounds", NULL);
    }
    pls_pool_list_free(&pools);
    pls_reader_t *reader = NULL;
    const pls_message_t *fetched = NULL;
    if (pls_pool_fetch(pool, NULL, &reader, &err) != 0 ||
        pls_reader_next(reader, 1000, &fetched, &err) != PLS_READ_MESSAGE) {
        return fail("fetch one message", err);
    }
    pls_reader_free(reader);
    pls_pool_free(pool);
    size_t source_len = 0;
    const uint8_t *source = pls_message_source(fetched, &source_len);
    if (source == NULL || source_len != strlen(open.source) ||
        memcmp(source, open.source, source_len) != 0) {
        return fail("retained source differs from the open option", NULL);
    }
    size_t sent_len = 0, fetched_len = 0;
    const uint8_t *sent = NULL, *stored = NULL;
    if (pls_message_to_binary(message, &sent, &sent_len, &err) != 0)
        return fail("export feed Lite3", err);
    if (pls_message_to_binary(fetched, &stored, &fetched_len, &err) != 0)
        return fail("export fetched Lite3", err);
    if (pls_message_seq(fetched) != 1 || sent_len == 0 || sent_len != fetched_len ||
        memcmp(sent, stored, sent_len) != 0) {
        return fail("retained message differs from the stored feed", NULL);
    }
    const uint8_t *unchanged = stored;
    size_t unchanged_len = fetched_len;
    if (pls_message_to_binary(NULL, &unchanged, &unchanged_len, &err) == 0 ||
        !err || err->kind != PLS_ERROR_USAGE || unchanged != stored ||
        unchanged_len != fetched_len) {
        return fail("invalid Lite3 export changed the outputs", err);
    }
    pls_error_free(err);
    pls_message_release(fetched);
    pls_message_release(message);
    pls_client_free(client);
    return 0;
}
C

cc -I "$root_dir/include" \
  "$work_dir/abi_smoke.c" \
  -L "$build_dir" -lplasmite \
  -o "$work_dir/abi_smoke"

if [[ "$(uname)" == "Darwin" ]]; then
  old_name=libplasmite.dylib
  new_name=libplasmite.2.dylib
  search_path=DYLD_LIBRARY_PATH
else
  old_name=libplasmite.so
  new_name=libplasmite.so.2
  search_path=LD_LIBRARY_PATH
fi

cp "$build_dir/$old_name" "$work_dir/$new_name"
env "$search_path=$work_dir" "$work_dir/abi_smoke" "$work_dir/pools"

awk '/^```c$/ { example = 1; next } example && /^```$/ { exit } example { print }' \
  "$root_dir/docs/record/vocabulary.md" > "$work_dir/hello.c"
cc -I "$root_dir/include" "$work_dir/hello.c" -L "$build_dir" -lplasmite -o "$work_dir/hello"
(
  cd "$work_dir"
  env "$search_path=." ./hello | jq -es 'map(.seq) == [1,2,4] and map(.data) == [{"hello":"world"},{"step":"resumed"},{"step":"reply"}]' >/dev/null
)

if [[ $# -ge 2 ]]; then
  baseline_dir="$2"
  mkdir "$work_dir/baseline" "$work_dir/baseline-pools"
  cp "$baseline_dir/target/debug/$old_name" "$work_dir/baseline/$old_name"
  cat > "$work_dir/baseline.c" <<'C'
#include "plasmite.h"

int main(int argc, char **argv) {
    plsm_client_t *client;
    if (argc != 2 || plsm_client_new(argv[1], &client, NULL) != 0) {
        return 1;
    }
    plsm_client_free(client);
    return 0;
}
C
  cc -I "$baseline_dir/include" "$work_dir/baseline.c" \
    "$work_dir/baseline/$old_name" -o "$work_dir/baseline-client"
  env "$search_path=$work_dir/baseline" "$work_dir/baseline-client" "$work_dir/baseline-pools"

  reject_library() {
    local binary="$1" dir="$2" expected_name="$3"
    if env "$search_path=$dir" "$binary" "$work_dir/baseline-pools" > "$work_dir/loader.log" 2>&1; then
      echo "error: $binary loaded the wrong major version" >&2
      return 1
    fi
    if ! rg --fixed-strings --quiet "$expected_name" "$work_dir/loader.log"; then
      cat "$work_dir/loader.log" >&2
      echo "error: loader did not name the required library $expected_name" >&2
      return 1
    fi
  }

  reject_library "$work_dir/baseline-client" "$work_dir" "$old_name"
  reject_library "$work_dir/abi_smoke" "$work_dir/baseline" "$new_name"
  echo "C ABI loader rejected mismatched library majors in both directions"
fi
