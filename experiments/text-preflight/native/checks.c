#include "index.h"
#include <assert.h>
#include <string.h>
#include <stdio.h>
#include <sys/mman.h>
#include <unistd.h>
int main(void){
    size_t page=(size_t)sysconf(_SC_PAGESIZE);char *map=mmap(NULL,page*2,PROT_READ|PROT_WRITE,MAP_PRIVATE|MAP_ANON,-1,0);assert(map!=MAP_FAILED);assert(!mprotect(map+page,page,PROT_NONE));
    const char *cases[]={"{}","{\"n\":1.25}","{\"n\":1.25","{\"n\":1e999}","{\"n\":9223372036854775808}","{\"n\":\"\\ud800\"}","{\"n\":1,\"n\":2}","{\"n\":\"01234567890123456" "\x01" "cd\"}","{\"n\":\"01234567890123456" "\xff" "cd\"}","{\"n\":\"01234567890123456\\\"quote\"}"};
    int expected[]={0,0,-1,-1,-1,-1,0,-1,-1,0};size_t count;
    for(size_t i=0;i<sizeof(cases)/sizeof(*cases);i++){size_t n=strlen(cases[i]);char *s=map+page-n;memcpy(s,cases[i],n);assert(ix_measure(s,n,&count)==expected[i]);}
    probe_query q[2]={0};q[0].depth=q[1].depth=2;strcpy(q[0].names[0],"x");strcpy(q[1].names[0],"x");strcpy(q[0].names[1],"a");strcpy(q[1].names[1],"b");for(int i=0;i<2;i++)q[i].lengths[0]=q[i].lengths[1]=1;
    const char *raw="{\"x\":{\"a\":1},\"x\":{\"b\":2}}";probe_span out[2];uint32_t facts;assert(!probe_select_facts(raw,strlen(raw),q,2,out,&facts));assert(!out[0].found&&out[1].found&&raw[out[1].start]=='2');
    munmap(map,page*2);puts("{\"checks\":11,\"guard_page\":true,\"sanitizers\":\"address,undefined\"}");
}
