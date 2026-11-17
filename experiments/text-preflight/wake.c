// Compare wake mechanisms across real processes. Binary counters below live in
// separate anonymous instrumentation memory; the candidate file contains text only.
#include <assert.h>
#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#ifdef __APPLE__
#include <os/os_sync_wait_on_address.h>
#else
#include <limits.h>
#include <linux/futex.h>
#include <sys/syscall.h>
#endif
#include <semaphore.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define READERS 16
#define ROUNDS 200
typedef struct {
    _Atomic uint64_t sequence, published, binary;
    _Atomic uint64_t ready[READERS], ack[READERS];
    uint64_t latency[READERS][ROUNDS], cpu[READERS];
} stats;
static uint64_t now(void){struct timespec t;clock_gettime(CLOCK_MONOTONIC,&t);return(uint64_t)t.tv_sec*1000000000+t.tv_nsec;}
static uint64_t cpu(void){struct rusage r;getrusage(RUSAGE_SELF,&r);return(uint64_t)(r.ru_utime.tv_sec+r.ru_stime.tv_sec)*1000000000+(r.ru_utime.tv_usec+r.ru_stime.tv_usec)*1000;}
static uint64_t ascii(uint64_t value){const char *alphabet="ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";char s[8];for(int i=7;i>=0;i--){s[i]=alphabet[value&63];value>>=6;}uint64_t word;memcpy(&word,s,8);return word;}
static int compare(const void*a,const void*b){uint64_t x=*(uint64_t*)a,y=*(uint64_t*)b;return(x>y)-(x<y);}
static void sleep_ms(int ms){struct timespec t={.tv_sec=ms/1000,.tv_nsec=(ms%1000)*1000000};while(nanosleep(&t,&t)&&errno==EINTR){}}
static void timed_sem(sem_t *sem){uint64_t start=now();while(sem_trywait(sem)){if(errno==EINTR)continue;assert(errno==EAGAIN);if(now()-start>=50000000)return;sleep_ms(5);}}
static void wait_address(_Atomic uint64_t *address,uint64_t observed,int mode){
#ifdef __APPLE__
    int rc=os_sync_wait_on_address_with_timeout(address,observed,8,OS_SYNC_WAIT_ON_ADDRESS_SHARED,OS_CLOCK_MACH_ABSOLUTE_TIME,50000000);assert(rc>=0||errno==ETIMEDOUT||errno==EINTR);
#else
    // Futex compares 32 bits. The last four text characters carry the low 24
    // counter bits; never alias the atomic through a C atomic of another size.
    unsigned offset=mode==0?0:4;uint32_t expected;memcpy(&expected,(char*)&observed+offset,4);struct timespec timeout={.tv_nsec=50000000};
    int rc=syscall(SYS_futex,(char*)address+offset,FUTEX_WAIT,expected,&timeout,NULL,0);assert(rc>=0||errno==EAGAIN||errno==ETIMEDOUT||errno==EINTR);
#endif
}
static void wake_address(_Atomic uint64_t *address,int mode){
#ifdef __APPLE__
    int rc=os_sync_wake_by_address_all(address,8,OS_SYNC_WAKE_BY_ADDRESS_SHARED);assert(rc>=0||errno==ENOENT);
#else
    int rc=syscall(SYS_futex,(char*)address+(mode==0?0:4),FUTEX_WAKE,INT_MAX,NULL,NULL,0);assert(rc>=0);
#endif
}
int main(void){
    const char *modes[]={"binary-address","ascii-address","named-semaphore","poll-50ms"};
    for(int readers=1;readers<=16;readers*=16)for(int trial=0;trial<5;trial++)for(int order=0;order<4;order++){
        int mode=(order+trial)%4,rounds=mode<2?ROUNDS:20;
        stats *s=mmap(NULL,sizeof(*s),PROT_READ|PROT_WRITE,MAP_SHARED|MAP_ANON,-1,0);assert(s!=MAP_FAILED);memset(s,0,sizeof(*s));
        char path[]="/tmp/plasmite-text-wake-XXXXXX";int fd=mkstemp(path);assert(fd>=0);assert(!ftruncate(fd,64));char *text=mmap(NULL,64,PROT_READ|PROT_WRITE,MAP_SHARED,fd,0);assert(text!=MAP_FAILED);unlink(path);close(fd);
        memset(text,' ',64);text[63]='\n';const char *prefix="{\"kind\":\"wake\",\"value\":\"";assert(strlen(prefix)==24);memcpy(text,prefix,24);memcpy(text+24,"AAAAAAAA\"}",10);
        _Atomic uint64_t *word=(_Atomic uint64_t*)(text+24);assert((uintptr_t)word%8==0);assert(atomic_is_lock_free(word));
        const uint64_t seed=(UINT64_C(1)<<48)-5;atomic_store(word,ascii(seed));
        char sem_name[32];snprintf(sem_name,sizeof sem_name,"/ptxt-%d",getpid());sem_unlink(sem_name);sem_t *sem=sem_open(sem_name,O_CREAT|O_EXCL,0600,0);assert(sem!=SEM_FAILED);
        for(int reader=0;reader<readers;reader++){
            pid_t child=fork();assert(child>=0);
            if(child==0){
                uint64_t start_cpu=cpu(),last=0;atomic_store_explicit(&s->ready[reader],1,memory_order_release);
                while(last<(uint64_t)rounds){
                    // Capture the hint BEFORE testing the authoritative state.
                    uint64_t observed=atomic_load_explicit(mode==0?&s->binary:word,memory_order_acquire);
                    uint64_t seq=atomic_load_explicit(&s->sequence,memory_order_acquire);
                    if(seq>last){assert(seq==last+1);s->latency[reader][seq-1]=now()-atomic_load_explicit(&s->published,memory_order_relaxed);last=seq;atomic_store_explicit(&s->ack[reader],seq,memory_order_release);continue;}
                    if(mode<2)wait_address(mode==0?&s->binary:word,observed,mode);
                    else if(mode==2)timed_sem(sem);else sleep_ms(50);
                }
                s->cpu[reader]=cpu()-start_cpu;_exit(0);
            }
        }
        for(int r=0;r<readers;r++)while(!atomic_load_explicit(&s->ready[r],memory_order_acquire))usleep(20);
        uint64_t writer_cpu=cpu(),begin=now();
        for(int seq=1;seq<=rounds;seq++){
            atomic_store_explicit(&s->published,now(),memory_order_relaxed);atomic_store_explicit(&s->sequence,seq,memory_order_release);
            if(mode<2){_Atomic uint64_t *address=mode==0?&s->binary:word;atomic_store_explicit(address,mode==0?(uint64_t)seq:ascii(seed+seq),memory_order_release);wake_address(address,mode);}
            else if(mode==2)assert(!sem_post(sem));
            for(int r=0;r<readers;r++)while(atomic_load_explicit(&s->ack[r],memory_order_acquire)!=(uint64_t)seq)usleep(20);
        }
        writer_cpu=cpu()-writer_cpu;uint64_t elapsed=now()-begin;
        for(int r=0;r<readers;r++){int status;assert(wait(&status)>0);assert(WIFEXITED(status)&&WEXITSTATUS(status)==0);}
        uint64_t samples[READERS*ROUNDS],reader_cpu=0;size_t n=0;for(int r=0;r<readers;r++){reader_cpu+=s->cpu[r];for(int k=0;k<rounds;k++)samples[n++]=s->latency[r][k];}
        qsort(samples,n,sizeof(*samples),compare);
        printf("{\"mode\":\"%s\",\"readers\":%d,\"trial\":%d,\"publications\":%d,\"median_ns\":%"PRIu64",\"p99_ns\":%"PRIu64",\"elapsed_ns\":%"PRIu64",\"writer_cpu_ns\":%"PRIu64",\"readers_cpu_ns\":%"PRIu64",\"delivered\":%zu}\n",modes[mode],readers,trial,rounds,samples[n/2],samples[(n-1)*99/100],elapsed,writer_cpu,reader_cpu,n);
        if(mode==1)assert(atomic_load(word)==ascii(seed+rounds));
        sem_close(sem);sem_unlink(sem_name);munmap(text,64);munmap(s,sizeof(*s));
    }
}
