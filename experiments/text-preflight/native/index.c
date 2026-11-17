#include "index.h"
#include "yyjson/yyjson.h"
#include <limits.h>
#include <math.h>
#include <stdlib.h>
#include <string.h>
#if defined(__aarch64__)
#include <arm_neon.h>
#elif defined(__SSE2__)
#include <emmintrin.h>
#endif
extern int event_valid_utf8(const char *,size_t);
#define NONE UINT32_MAX
#define ESCAPED 0x100u
#define COUNT_SHIFT 9
#define COUNT_MAX (UINT32_MAX >> COUNT_SHIFT)
typedef struct { const char *s;size_t n,pos,count,capacity;ix_token *out;int grow,error; uint32_t wide; const probe_query *queries;size_t query_count;probe_span *selected; } parser;
static void space(parser *p){while(p->pos<p->n&&(p->s[p->pos]==' '||p->s[p->pos]=='\t'||p->s[p->pos]=='\n'||p->s[p->pos]=='\r'))++p->pos;}
static int hex(char c){if(c>='0'&&c<='9')return c-'0';if(c>='a'&&c<='f')return c-'a'+10;if(c>='A'&&c<='F')return c-'A'+10;return -1;}
static int u16(const char *s,size_t n,size_t *at,uint32_t *out){if(n-*at<4)return -1;uint32_t v=0;for(int i=0;i<4;++i){int h=hex(s[(*at)++]);if(h<0)return -1;v=(v<<4)|(uint32_t)h;}*out=v;return 0;}
static int escaped_codepoint(const char *s,size_t n,size_t *at,uint32_t *cp){
    if(u16(s,n,at,cp)<0)return -1;
    if(*cp>=0xd800&&*cp<=0xdbff){uint32_t low;if(n-*at<6||s[*at]!='\\'||s[*at+1]!='u')return -1;*at+=2;if(u16(s,n,at,&low)<0||low<0xdc00||low>0xdfff)return -1;*cp=0x10000+((*cp-0xd800)<<10)+(low-0xdc00);}
    else if(*cp>=0xdc00&&*cp<=0xdfff)return -1;
    return 0;
}
/* Validate string grammar and Unicode without allocating decoded text. */
static int string_end(parser *p,int key,uint32_t *flags){
    size_t begin=++p->pos;*flags=0;
    while(p->pos<p->n){
        // Skip ordinary runs without decoding or allocating strings. The UTF-8
        // check below still covers the entire raw string before accepting it.
        while(p->n-p->pos>=16){
#if defined(__aarch64__)
            uint8x16_t v=vld1q_u8((const uint8_t*)p->s+p->pos);
            uint8x16_t special=vorrq_u8(vcltq_u8(v,vdupq_n_u8(0x20)),vorrq_u8(vceqq_u8(v,vdupq_n_u8('"')),vceqq_u8(v,vdupq_n_u8('\\'))));
            if(vmaxvq_u8(special))break;
#elif defined(__SSE2__)
            __m128i v=_mm_loadu_si128((const __m128i*)(p->s+p->pos));
            __m128i special=_mm_or_si128(_mm_cmpgt_epi8(_mm_set1_epi8(0x20),v),_mm_or_si128(_mm_cmpeq_epi8(v,_mm_set1_epi8('"')),_mm_cmpeq_epi8(v,_mm_set1_epi8('\\'))));
            if(_mm_movemask_epi8(special))break;
#else
            break;
#endif
            p->pos+=16;
        }
        if(p->pos==p->n)return -1;
        unsigned char c=(unsigned char)p->s[p->pos++];
        if(c=='"')return event_valid_utf8(p->s+begin,p->pos-begin-1)?0:-1;
        if(c<0x20)return -1;
        if(c=='\\'){
            *flags|=ESCAPED;if(p->pos>=p->n)return -1;char e=p->s[p->pos++];
            if(e=='u'){uint32_t cp;if(escaped_codepoint(p->s,p->n,&p->pos,&cp)<0||(key&&cp==0))return -1;}
            else if(e==0||!strchr("\"\\/bfnrt",e))return -1;
        }
    }return -1;
}
static uint32_t emit(parser *p,size_t start){
    if(p->count>=UINT32_MAX){p->error=1;return NONE;}
    if(p->grow&&p->count==p->capacity){size_t cap=p->capacity?p->capacity*2:16;if(cap>UINT32_MAX||cap>SIZE_MAX/sizeof(ix_token)){p->error=1;return NONE;}void *b=realloc(p->out,cap*sizeof(ix_token));if(!b){p->error=1;return NONE;}p->out=b;p->capacity=cap;}
    uint32_t id=(uint32_t)p->count++;if(p->out&&id<p->capacity)p->out[id]=(ix_token){(uint32_t)start,0,0,0};return id;
}
static void finish(parser *p,uint32_t id,uint32_t kind,uint32_t flags,size_t children,unsigned depth,uint32_t mask){
    if(mask)for(size_t q=0;q<p->query_count;q++)if((mask&(1u<<q))&&p->queries[q].depth==depth){p->selected[q].end=(uint32_t)p->pos;p->selected[q].found=1;}
    if(children>COUNT_MAX){p->error=1;return;}
    if(p->out&&id<p->capacity){p->out[id].end=(uint32_t)p->pos;p->out[id].next=(uint32_t)p->count;p->out[id].meta=kind|flags|((uint32_t)children<<COUNT_SHIFT);}
}
static int integer_bits(const char *s,size_t n,int64_t *out){
    int negative=s[0]=='-';size_t i=negative?1:0;uint64_t value=0,limit=negative?(UINT64_C(1)<<63):INT64_MAX;
    for(;i<n;++i){unsigned digit=(unsigned)(s[i]-'0');if(digit>9||value>(limit-digit)/10)return -1;value=value*10+digit;}
    if(negative){if(value==(UINT64_C(1)<<63))*out=INT64_MIN;else *out=-(int64_t)value;}else *out=(int64_t)value;return 0;
}
static int key_equal(ix_view,uint32_t,const char *,size_t);
static int value(parser *p,unsigned depth,int key,uint32_t mask){
    space(p);if(p->pos>=p->n)return -1;size_t start=p->pos;if(mask)for(size_t q=0;q<p->query_count;q++)if(mask&(1u<<q))p->selected[q]=(probe_span){(uint32_t)start,0,0};char c=p->s[p->pos];uint32_t id=emit(p,start);if(id==NONE)return -1;
    if(c=='"'){uint32_t flags;if(string_end(p,key,&flags)<0)return -1;finish(p,id,key?8:5,flags,0,depth,mask);return p->error?-1:0;}
    if(key)return -1;
    if(c=='{'||c=='['){
        if(depth>=32)return -1;int object=c=='{';char close=object?'}':']';size_t children=0;++p->pos;space(p);
        if(p->pos<p->n&&p->s[p->pos]==close){++p->pos;finish(p,id,object?6:7,0,0,depth,mask);return 0;}
        for(;;){
            size_t key_start=0,key_end=0;
            if(object){space(p);key_start=p->pos;if(value(p,depth+1,1,0)<0)return -1;key_end=p->pos;space(p);if(p->pos>=p->n||p->s[p->pos++]!=':')return -1;}
            uint32_t child_mask=0;
            if(mask)for(size_t q=0;q<p->query_count;q++)if((mask&(1u<<q))&&p->queries[q].depth>depth){
                int match;
                if(object){ix_token token={(uint32_t)key_start,(uint32_t)key_end,1,8};if(memchr(p->s+key_start,'\\',key_end-key_start))token.meta|=ESCAPED;ix_view view={p->s,p->n,&token,1};match=key_equal(view,0,p->queries[q].names[depth],p->queries[q].lengths[depth]);}
                else match=children==p->queries[q].indices[depth];
                if(match)child_mask|=1u<<q;
            }
            if(value(p,depth+1,0,child_mask)<0)return -1;++children;space(p);if(p->pos>=p->n)return -1;
            if(p->s[p->pos]==close){++p->pos;finish(p,id,object?6:7,0,children,depth,mask);return p->error?-1:0;}
            if(p->s[p->pos++]!=',')return -1;
        }
    }
    const char *literal=c=='t'?"true":c=='f'?"false":c=='n'?"null":NULL;
    if(literal){size_t n=strlen(literal);if(n>p->n-p->pos||memcmp(p->s+p->pos,literal,n))return -1;p->pos+=n;finish(p,id,c=='n'?0:1,0,0,depth,mask);return 0;}
    if(c!='-'&&(c<'0'||c>'9'))return -1;
    if(c=='-'){if(++p->pos==p->n)return -1;}
    if(p->s[p->pos]=='0')++p->pos;
    else {if(p->s[p->pos]<'1'||p->s[p->pos]>'9')return -1;do{++p->pos;}while(p->pos<p->n&&p->s[p->pos]>='0'&&p->s[p->pos]<='9');}
    int real=0;
    if(p->pos<p->n&&p->s[p->pos]=='.'){real=1;++p->pos;size_t digits=p->pos;while(p->pos<p->n&&p->s[p->pos]>='0'&&p->s[p->pos]<='9')++p->pos;if(digits==p->pos)return -1;}
    if(p->pos<p->n&&(p->s[p->pos]=='e'||p->s[p->pos]=='E')){real=1;++p->pos;if(p->pos<p->n&&(p->s[p->pos]=='+'||p->s[p->pos]=='-'))++p->pos;size_t digits=p->pos;while(p->pos<p->n&&p->s[p->pos]>='0'&&p->s[p->pos]<='9')++p->pos;if(digits==p->pos)return -1;}
    size_t n=p->pos-start;if(n==2&&p->s[start]=='-'&&p->s[start+1]=='0')real=1;
    if(real){if(p->pos==p->n)return -1;yyjson_val decoded;const char *end=yyjson_read_number(p->s+start,&decoded,0,NULL,NULL);if(end!=p->s+p->pos||!isfinite(yyjson_get_num(&decoded)))return -1;}
    else {int64_t ignored;if(integer_bits(p->s+start,n,&ignored)<0)return -1;if(ignored < -INT64_C(9007199254740991)||ignored>INT64_C(9007199254740991))p->wide=1;}
    finish(p,id,real?3:2,0,0,depth,mask);return 0;
}
static int parse(parser *p){if(p->n>UINT32_MAX||!p->s)return -1;space(p);if(p->pos==p->n||p->s[p->pos]!='{')return -1;if(value(p,0,0,p->query_count?(1u<<p->query_count)-1:0)<0)return -1;space(p);return p->pos==p->n&&!p->error?0:-1;}
int ix_measure(const char *s,size_t n,size_t *count){parser p={.s=s,.n=n};int ret=parse(&p);*count=p.count;return ret;}
int ix_fill(const char *s,size_t n,ix_token *tokens,size_t cap,size_t *count){parser p={.s=s,.n=n,.capacity=cap,.out=tokens};int ret=parse(&p);*count=p.count;return ret<0?-1:p.count>cap?-2:0;}
int ix_open(const char *s,size_t n,ix_owner **out){
    *out=NULL;if(n>UINT32_MAX)return -1;ix_owner *owner=calloc(1,sizeof(*owner));if(!owner)return -1;owner->text=malloc(n+1);if(!owner->text){free(owner);return -1;}memcpy(owner->text,s,n);owner->text[n]=0;owner->length=n;
    parser p={.s=owner->text,.n=n,.grow=1};int ret=parse(&p);owner->tokens=p.out;owner->count=p.count;owner->capacity=p.capacity;if(ret<0){ix_close(owner);return -1;}*out=owner;return 0;
}
void ix_close(ix_owner *p){if(p){free(p->text);free(p->tokens);free(p);}}
ix_view ix_borrow(const ix_owner *p){return (ix_view){p->text,p->length,p->tokens,p->count};}
uint32_t ix_kind(ix_view v,uint32_t at){return at<v.count?v.tokens[at].meta&255:NONE;}
size_t ix_count(ix_view v,uint32_t at){return at<v.count?v.tokens[at].meta>>COUNT_SHIFT:0;}
static unsigned utf8(uint32_t cp,char *out){if(cp<0x80){out[0]=(char)cp;return 1;}if(cp<0x800){out[0]=(char)(0xc0|(cp>>6));out[1]=(char)(0x80|(cp&63));return 2;}if(cp<0x10000){out[0]=(char)(0xe0|(cp>>12));out[1]=(char)(0x80|((cp>>6)&63));out[2]=(char)(0x80|(cp&63));return 3;}out[0]=(char)(0xf0|(cp>>18));out[1]=(char)(0x80|((cp>>12)&63));out[2]=(char)(0x80|((cp>>6)&63));out[3]=(char)(0x80|(cp&63));return 4;}
int ix_string(ix_view v,uint32_t at,char *out,size_t cap,size_t *length){
    if(at>=v.count||(ix_kind(v,at)!=5&&ix_kind(v,at)!=8))return -1;ix_token token=v.tokens[at];size_t pos=token.start+1,end=token.end-1,n=0;
    while(pos<end){char bytes[4];unsigned count=1;bytes[0]=v.text[pos++];if(bytes[0]=='\\'){char e=v.text[pos++];if(e=='u'){uint32_t cp;if(escaped_codepoint(v.text,end,&pos,&cp)<0)return -1;count=utf8(cp,bytes);}else{const char *from="\"\\/bfnrt",*to="\"\\/\b\f\n\r\t";const char *p=strchr(from,e);if(!p)return -1;bytes[0]=to[p-from];}}
        if(out){if(count>cap-n)return -2;memcpy(out+n,bytes,count);}n+=count;
    }*length=n;return 0;
}
static int key_equal(ix_view v,uint32_t at,const char *key,size_t n){ix_token t=v.tokens[at];if(!(t.meta&ESCAPED))return t.end-t.start-2==n&&!memcmp(v.text+t.start+1,key,n);size_t length=0;if(ix_string(v,at,NULL,0,&length)<0||length!=n)return 0;char local[256],*s=length<=sizeof(local)?local:malloc(length);if(!s)return 0;int result=ix_string(v,at,s,length,&length)==0&&!memcmp(s,key,n);if(s!=local)free(s);return result;}
uint32_t ix_lookup(ix_view v,uint32_t parent,const char *key,size_t n){if(ix_kind(v,parent)!=6)return NONE;uint32_t found=NONE;for(uint32_t k=parent+1;k<v.tokens[parent].next;){uint32_t val=k+1;if(key_equal(v,k,key,n))found=val;k=v.tokens[val].next;}return found;}
uint32_t ix_at(ix_view v,uint32_t parent,size_t index){if(ix_kind(v,parent)!=7||index>=ix_count(v,parent))return NONE;uint32_t start=parent+1;if(ix_count(v,parent)==v.tokens[parent].next-start)return start+(uint32_t)index;while(index--)start=v.tokens[start].next;return start;}
int ix_integer(ix_view v,uint32_t at,int64_t *out){if(ix_kind(v,at)!=2)return -1;ix_token t=v.tokens[at];return integer_bits(v.text+t.start,t.end-t.start,out);}
int ix_real(ix_view v,uint32_t at,double *out){if(ix_kind(v,at)!=3)return -1;yyjson_val decoded;ix_token t=v.tokens[at];if(yyjson_read_number(v.text+t.start,&decoded,0,NULL,NULL)!=v.text+t.end)return -1;*out=yyjson_get_num(&decoded);if(t.end-t.start==2&&v.text[t.start]=='-'&&v.text[t.start+1]=='0')*out=-0.0;return 0;}
int ix_envelope(ix_view v){
    if(ix_kind(v,0)!=6)return -1;uint32_t meta=ix_lookup(v,0,"meta",4),data=ix_lookup(v,0,"data",4),tags=ix_lookup(v,meta,"tags",4);if(ix_kind(v,meta)!=6||ix_kind(v,data)!=6||ix_kind(v,tags)!=7)return -1;
    for(uint32_t i=tags+1;i<v.tokens[tags].next;i=v.tokens[i].next)if(ix_kind(v,i)!=5)return -1;return 0;
}

int probe_select(const char *s,size_t n,const probe_query *queries,size_t count,probe_span *out){
    if(count>16)return -1;parser p={.s=s,.n=n,.queries=queries,.query_count=count,.selected=out};memset(out,0,count*sizeof(*out));return parse(&p);
}

int probe_select_facts(const char *s,size_t n,const probe_query *queries,size_t count,probe_span *out,uint32_t *facts){
    if(count>16)return -1;parser p={.s=s,.n=n,.queries=queries,.query_count=count,.selected=out};memset(out,0,count*sizeof(*out));int result=parse(&p);*facts=p.wide;return result;
}
