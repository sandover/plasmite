/* Expose checked JSON values and cursors to Rust without decoding Lite3. */
#include "lite3_shim.h"

#include <errno.h>
#include <math.h>
#include <string.h>

#include "lite3.h"
#include "yyjson/yyjson.h"

/* Match JSON value semantics before the C-string-keyed storage builder runs.
 * A signed integer zero comes only from the token -0; preserve its sign.
 */
static int prepare_json_values(yyjson_val *value, unsigned depth)
{
        if (depth > LITE3_JSON_NESTING_DEPTH_MAX || yyjson_is_raw(value)) { errno = EINVAL; return -1; }
        if (yyjson_is_sint(value) && yyjson_get_sint(value) == 0)
                yyjson_set_real(value, -0.0);
        if (yyjson_is_obj(value)) {
                yyjson_obj_iter iter = yyjson_obj_iter_with(value);
                yyjson_val *key;
                while ((key = yyjson_obj_iter_next(&iter))) {
                        if (strlen(yyjson_get_str(key)) != yyjson_get_len(key)) {
                                errno = EINVAL; return -1;
                        }
                        if (prepare_json_values(yyjson_obj_iter_get_val(key), depth + 1) < 0) return -1;
                }
        } else if (yyjson_is_arr(value)) {
                yyjson_arr_iter iter = yyjson_arr_iter_with(value);
                yyjson_val *item;
                while ((item = yyjson_arr_iter_next(&iter)))
                        if (prepare_json_values(item, depth + 1) < 0) return -1;
        }
        return 0;
}

static void *json_parse(const char *json, size_t len, size_t *values, yyjson_read_flag flags)
{
        errno = 0;
        yyjson_doc *doc = yyjson_read_opts((char *)json, len, flags, NULL, NULL);
        if (!doc) errno = EINVAL;
        else if (prepare_json_values(yyjson_doc_get_root(doc), 0) < 0) {
                yyjson_doc_free(doc); doc = NULL;
        } else *values = yyjson_doc_get_val_count(doc);
        return doc;
}

void *plasmite_lite3_json_parse(const char *json, size_t len, size_t *values)
{ return json_parse(json, len, values, YYJSON_READ_NOFLAG); }
void *plasmite_lite3_json_parse_view(const char *json, size_t len, size_t *values)
{ return json_parse(json, len, values, YYJSON_READ_BIGNUM_AS_RAW); }

uintptr_t plasmite_json_root(void *doc) { return (uintptr_t)yyjson_doc_get_root(doc); }
size_t plasmite_json_count(uintptr_t node) { return yyjson_get_len((yyjson_val *)node); }
void plasmite_json_value_view(uintptr_t node, plasmite_lite3_value *out)
{
        yyjson_val *value = (yyjson_val *)node;
        *out = (plasmite_lite3_value){0};
        switch (yyjson_get_type(value)) {
        case YYJSON_TYPE_NULL: out->type = LITE3_TYPE_NULL; break;
        case YYJSON_TYPE_BOOL: out->type = LITE3_TYPE_BOOL; out->integer = yyjson_get_bool(value); break;
        case YYJSON_TYPE_STR:
                out->type = LITE3_TYPE_STRING; out->text = yyjson_get_str(value); out->text_len = yyjson_get_len(value); break;
        case YYJSON_TYPE_OBJ: out->type = LITE3_TYPE_OBJECT; break;
        case YYJSON_TYPE_ARR: out->type = LITE3_TYPE_ARRAY; break;
        case YYJSON_TYPE_NUM:
                if (yyjson_is_real(value)) { out->type = LITE3_TYPE_F64; out->real = yyjson_get_real(value); }
                else if (yyjson_is_uint(value)) {
                        out->type = 9; /* Parsed JSON uint64; Lite3 stores only signed integers. */
                        uint64_t integer = yyjson_get_uint(value);
                        memcpy(&out->integer, &integer, sizeof(integer));
                } else { out->type = LITE3_TYPE_I64; out->integer = yyjson_get_sint(value); }
                break;
        default: out->type = LITE3_TYPE_INVALID; break;
        }
}
static int check_message_json(yyjson_val *node, unsigned depth, int *native_safe)
{
        if (yyjson_is_obj(node)) {
                if (depth >= 32) return -1;
                yyjson_obj_iter iter = yyjson_obj_iter_with(node);
                yyjson_val *key;
                while ((key = yyjson_obj_iter_next(&iter)))
                        if (check_message_json(yyjson_obj_iter_get_val(key), depth + 1, native_safe)) return -1;
        } else if (yyjson_is_arr(node)) {
                if (depth >= 32) return -1;
                yyjson_arr_iter iter = yyjson_arr_iter_with(node);
                yyjson_val *item;
                while ((item = yyjson_arr_iter_next(&iter)))
                        if (check_message_json(item, depth + 1, native_safe)) return -1;
        } else if (yyjson_is_uint(node)) {
                uint64_t number = yyjson_get_uint(node);
                if (number > INT64_MAX) return -1;
                if (number > INT64_C(9007199254740991)) *native_safe = 0;
        } else if (yyjson_is_sint(node)) {
                int64_t number = yyjson_get_sint(node);
                /* A signed zero may have been written as -0. */
                if (number < -INT64_C(9007199254740991) || number == 0) *native_safe = 0;
        } else if (yyjson_is_real(node) && !isfinite(yyjson_get_real(node))) {
                return -1;
        }
        return 0;
}

int plasmite_json_check_message(uintptr_t node)
{
        int native_safe = 1;
        yyjson_val *data = (yyjson_val *)node;
        return yyjson_is_obj(data) && !check_message_json(data, 1, &native_safe) ? native_safe : -1;
}

size_t plasmite_json_subtree_nodes(uintptr_t node)
{
        yyjson_val *value = (yyjson_val *)node;
        return (size_t)(unsafe_yyjson_get_next(value) - value);
}

size_t plasmite_json_node_count_bytes(void *doc)
{
        return yyjson_doc_get_val_count(doc) * sizeof(yyjson_val);
}

uintptr_t plasmite_json_find(uintptr_t node, const char *key, size_t len)
{
        yyjson_obj_iter iter = yyjson_obj_iter_with((yyjson_val *)node);
        yyjson_val *name, *found = NULL;
        while ((name = yyjson_obj_iter_next(&iter)))
                if (yyjson_equals_strn(name, key, len))
                        found = yyjson_obj_iter_get_val(name);
        return (uintptr_t)found;
}

uintptr_t plasmite_json_index(uintptr_t node, size_t index)
{
        return (uintptr_t)yyjson_arr_get((yyjson_val *)node, index);
}

typedef struct {
        int object;
        union {
                yyjson_obj_iter object;
                yyjson_arr_iter array;
        } iter;
} json_cursor;

int plasmite_json_cursor_init(uintptr_t node, void *state, size_t size)
{
        if (size < sizeof(json_cursor)) return -1;
        yyjson_val *value = (yyjson_val *)node;
        json_cursor *cursor = state;
        if (yyjson_is_obj(value)) {
                cursor->object = 1;
                cursor->iter.object = yyjson_obj_iter_with(value);
        } else if (yyjson_is_arr(value)) {
                cursor->object = 0;
                cursor->iter.array = yyjson_arr_iter_with(value);
        } else {
                return -1;
        }
        return 0;
}

int plasmite_json_cursor_next(void *state, plasmite_lite3_entry *out)
{
        json_cursor *cursor = state;
        if (cursor->object) {
                yyjson_val *name = yyjson_obj_iter_next(&cursor->iter.object);
                if (!name) return 0;
                *out = (plasmite_lite3_entry){yyjson_get_str(name), yyjson_get_len(name),
                    (uintptr_t)yyjson_obj_iter_get_val(name)};
        } else {
                yyjson_val *item = yyjson_arr_iter_next(&cursor->iter.array);
                if (!item) return 0;
                *out = (plasmite_lite3_entry){NULL, 0, (uintptr_t)item};
        }
        return 1;
}

int plasmite_json_entries(uintptr_t node, plasmite_lite3_entry *out, size_t count)
{
        yyjson_val *value = (yyjson_val *)node;
        size_t i = 0;
        if (yyjson_is_obj(value)) {
                yyjson_obj_iter iter = yyjson_obj_iter_with(value);
                yyjson_val *key;
                while ((key = yyjson_obj_iter_next(&iter))) {
                        if (i == count) return -1;
                        out[i++] = (plasmite_lite3_entry){yyjson_get_str(key), yyjson_get_len(key),
                                                        (uintptr_t)yyjson_obj_iter_get_val(key)};
                }
        } else {
                yyjson_arr_iter iter = yyjson_arr_iter_with(value);
                yyjson_val *item;
                while ((item = yyjson_arr_iter_next(&iter))) {
                        if (i == count) return -1;
                        out[i++] = (plasmite_lite3_entry){NULL, 0, (uintptr_t)item};
                }
        }
        return i == count ? 0 : -1;
}

void plasmite_lite3_json_doc_free(void *doc)
{
        yyjson_doc_free((yyjson_doc *)doc);
}
