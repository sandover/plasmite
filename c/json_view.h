#ifndef PLASMITE_JSON_VIEW_H
#define PLASMITE_JSON_VIEW_H

#include <stddef.h>
#include <stdint.h>

enum plasmite_value_type {
        PLASMITE_NULL,
        PLASMITE_BOOL,
        PLASMITE_I64,
        PLASMITE_F64,
        PLASMITE_BYTES,
        PLASMITE_STRING,
        PLASMITE_OBJECT,
        PLASMITE_ARRAY,
        PLASMITE_INVALID,
        PLASMITE_U64,
};

typedef struct {
        const char *key;
        size_t key_len;
        size_t offset;
} plasmite_json_entry;

typedef struct {
        uint8_t type;
        int64_t integer;
        double real;
        const char *text;
        size_t text_len;
} plasmite_json_value;

#ifdef __cplusplus
extern "C" {
#endif

/* The document owns its allocations and never mutates or retains the input. */
void *plasmite_lite3_json_parse(const char *json, size_t len, size_t *values);
void *plasmite_lite3_json_parse_view(const char *json, size_t len, size_t *values);
void plasmite_lite3_json_doc_free(void *doc);
uintptr_t plasmite_json_root(void *doc);
void plasmite_json_value_view(uintptr_t value, plasmite_json_value *out);
size_t plasmite_json_count(uintptr_t value);
int plasmite_json_check_message(uintptr_t node);
size_t plasmite_json_subtree_nodes(uintptr_t node);
size_t plasmite_json_node_count_bytes(void *doc);
uintptr_t plasmite_json_find(uintptr_t node, const char *key, size_t len);
uintptr_t plasmite_json_index(uintptr_t node, size_t index);
int plasmite_json_cursor_init(uintptr_t node, void *state, size_t size);
int plasmite_json_cursor_next(void *state, plasmite_json_entry *out);
int plasmite_json_entries(uintptr_t value, plasmite_json_entry *out, size_t count);

#ifdef __cplusplus
}
#endif
#endif
