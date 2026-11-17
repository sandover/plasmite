// Timing capsules for fixed metadata, record copying and available read batches.
// This is not a conforming pool implementation or an end-to-end Plasmite benchmark.
#include "native/index.h"
#include <assert.h>
#include <fcntl.h>
#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/file.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#ifdef __ARM_FEATURE_CRC32
#include <arm_acle.h>
#endif

static uint64_t now(void) { struct timespec t;clock_gettime(CLOCK_MONOTONIC,&t);return (uint64_t)t.tv_sec*1000000000+t.tv_nsec; }
static uint32_t crc(const void *data,size_t n) {
    const unsigned char *p=data;uint32_t c=~0u;
#ifdef __ARM_FEATURE_CRC32
    while(n>=8){uint64_t word;memcpy(&word,p,8);c=__crc32cd(c,word);p+=8;n-=8;}
    while(n--)c=__crc32cb(c,*p++);
#else
    while(n--){c^=*p++;for(int bit=0;bit<8;bit++)c=(c>>1)^(0x82f63b78u&-(c&1));}
#endif
    return ~c;
}
static volatile uint64_t sink;
static void control(char *out,size_t width,uint64_t generation) {
    memset(out,' ',width);out[width-1]='\n';
    int n=snprintf(out,width,"{\"kind\":\"control\",\"generation\":\"%020"PRIu64"\",\"oldest\":\"00000000000000000001\",\"newest\":\"%020"PRIu64"\",\"head\":\"00000000000000100000\",\"tail\":\"00000000000000020000\",\"last\":\"00000000000000030000\",\"crc32c\":\"00000000\"}",generation,generation);
    assert(n==228);out[n]=' ';char *field=out+n-10;
    uint32_t sum=crc(out,width);char hex[9];snprintf(hex,sizeof hex,"%08x",sum);memcpy(field,hex,8);
}
static int check_control(const char *source,size_t width) {
    char copy[1025];assert(width<sizeof copy);memcpy(copy,source,width);copy[width]=0;
    char *field=copy+218;char digits[9]={0};memcpy(digits,field,8);uint32_t expected=(uint32_t)strtoul(digits,NULL,16);memset(field,'0',8);
    return crc(copy,width)==expected;
}
static unsigned char *read_file(const char *path,size_t *length) {
    FILE *f=fopen(path,"rb");assert(f);fseek(f,0,SEEK_END);*length=ftell(f);rewind(f);unsigned char *p=malloc(*length);assert(p);assert(fread(p,1,*length,f)==*length);fclose(f);return p;
}
static void metadata(void) {
    char a[1025],b[1025];a[1024]=b[1024]=0;
    for(int trial=0;trial<7;trial++)for(int order=0;order<2;order++) {
        size_t width=((order^(trial&1))?1024:256);control(a,width,151);control(b,width,150);
        uint64_t start=now();size_t n=0;
        do{for(int i=0;i<1000;i++){sink+=check_control(a,width);sink+=check_control(b,width);}n+=1000;}while(now()-start<30000000);
        printf("{\"family\":\"metadata\",\"trial\":%d,\"control_bytes\":%zu,\"ns\":%.3f}\n",trial,width,(double)(now()-start)/n);
    }
}
static void stores(void) {
    unsigned char *a=malloc(2*1024*1024),*b=malloc(2*1024*1024),*replacement=malloc(2*1024*1024);assert(a&&b&&replacement);memset(replacement,'N',2*1024*1024);
    const struct {const char *name;size_t retired,gap_at,gap,new_at,new_length;} cases[]={
        {"same-size",320,0,0,0,320}, {"wrap",5888,2560,3328,0,4096}, {"small-expires-large",1048576,0,0,0,320}};
    for(size_t k=0;k<3;k++) {
        size_t retired=cases[k].retired,start=cases[k].new_at,end=start+cases[k].new_length;
        memset(a,'X',retired);memset(b,'X',retired);
        memset(a,' ',retired);if(cases[k].gap)memset(a+cases[k].gap_at,' ',cases[k].gap);memcpy(a+start,replacement,cases[k].new_length);
        if(start)memset(b,' ',start);if(end<retired)memset(b+end,' ',retired-end);memcpy(b+start,replacement,cases[k].new_length);assert(!memcmp(a,b,retired));
        for(int trial=0;trial<7;trial++)for(int order=0;order<2;order++) {
            int optimized=order^(trial&1);size_t n=0;uint64_t begin=now();
            do {for(int i=0;i<100;i++) {
                if(!optimized){memset(a,' ',retired);if(cases[k].gap)memset(a+cases[k].gap_at,' ',cases[k].gap);}
                else{if(start)memset(a,' ',start);if(end<retired)memset(a+end,' ',retired-end);}
                memcpy(a+start,replacement,cases[k].new_length);
                // Observe every changed byte through an out-of-line call; no dead stores.
                __asm__ volatile("" : : "r"(a) : "memory");sink+=a[(n+i)%retired];
            }n+=100;}while(now()-begin<30000000);
            size_t cleared=optimized?retired-cases[k].new_length:retired+cases[k].gap;
            printf("{\"family\":\"stores\",\"case\":\"%s\",\"optimized\":%d,\"trial\":%d,\"stored_bytes\":%zu,\"ns\":%.3f}\n",cases[k].name,optimized,trial,cleared+cases[k].new_length,(double)(now()-begin)/n);
        }
    }
    free(a);free(b);free(replacement);
}
static void batches(const char *fixture) {
    size_t length;unsigned char *body=read_file(fixture,&length);size_t count;assert(ix_measure((char*)body,length,&count)==0);
    char name[]="/tmp/plasmite-text-read-XXXXXX";int fd=mkstemp(name);assert(fd>=0);size_t file_bytes=65536;assert(!ftruncate(fd,file_bytes));
    char *map=mmap(NULL,file_bytes,PROT_READ|PROT_WRITE,MAP_SHARED,fd,0);assert(map!=MAP_FAILED);int reader=open(name,O_RDONLY);assert(reader>=0);unlink(name);
    control(map,256,16);control(map+256,256,16);for(int i=0;i<16;i++)memcpy(map+512+i*length,body,length);
    char *copies=malloc(16*length);uint32_t expected=crc(body,length);
    for(int trial=0;trial<7;trial++)for(int order=0;order<2;order++) {
        int batch=(order^(trial&1))?16:1;size_t n=0;uint64_t begin=now();
        do{for(int repeat=0;repeat<100;repeat++) {
            assert(!flock(reader,LOCK_SH));assert(check_control(map,256)&&check_control(map+256,256));
            for(int i=0;i<batch;i++)memcpy(copies+i*length,map+512+i*length,length);
            assert(!flock(reader,LOCK_UN));
            for(int i=0;i<batch;i++){assert(crc(copies+i*length,length)==expected);assert(ix_measure(copies+i*length,length,&count)==0);sink+=count;}
            n+=batch;
        }}while(now()-begin<30000000);
        printf("{\"family\":\"read-batch\",\"trial\":%d,\"batch\":%d,\"body_bytes\":%zu,\"ns_per_message\":%.3f}\n",trial,batch,length,(double)(now()-begin)/n);
    }
    free(copies);free(body);munmap(map,file_bytes);close(fd);close(reader);
}
int main(int argc,char **argv) {
    assert(crc("123456789",9)==0xe3069283);assert(argc==2);
    metadata();stores();batches(argv[1]);return sink==UINT64_MAX;
}
