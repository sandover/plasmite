#ifndef EXPERIMENT_JSON_INDEX_H
#define EXPERIMENT_JSON_INDEX_H
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
/* Every entry points into the unchanged UTF-8 source. No decoded scalar lives here. */
typedef struct { uint32_t start, end, next, meta; } ix_token;
typedef struct { const char *text; size_t length; const ix_token *tokens; size_t count; } ix_view;
typedef struct { char *text; size_t length; ix_token *tokens; size_t count, capacity; } ix_owner;
/* measure validates/counts with no token allocation; fill validates into caller storage.
 * This capsule requires an object root; it needs no readable byte after length.
 */
/* Bounded experimental plans, not a proposed public ABI. */
typedef struct { uint32_t depth, lengths[32], indices[32]; char names[32][128]; } probe_query;
typedef struct { uint32_t start, end, found; } probe_span;
int probe_select(const char *, size_t, const probe_query *, size_t, probe_span *);
int probe_select_facts(const char *, size_t, const probe_query *, size_t, probe_span *, uint32_t *);
int ix_measure(const char *,size_t,size_t *);
int ix_fill(const char *,size_t,ix_token *,size_t,size_t *);
int ix_open(const char *,size_t,ix_owner **);
void ix_close(ix_owner *);
ix_view ix_borrow(const ix_owner *);
uint32_t ix_kind(ix_view,uint32_t);
uint32_t ix_lookup(ix_view,uint32_t,const char *,size_t);
uint32_t ix_at(ix_view,uint32_t,size_t);
size_t ix_count(ix_view,uint32_t);
int ix_string(ix_view,uint32_t,char *,size_t,size_t *);
int ix_integer(ix_view,uint32_t,int64_t *);
int ix_real(ix_view,uint32_t,double *);
int ix_envelope(ix_view);
#ifdef __cplusplus
}
#endif
#endif
