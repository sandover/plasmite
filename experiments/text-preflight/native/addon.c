#include <node_api.h>
#include "index.h"
#include <string.h>
#include <stdlib.h>
#include <stdio.h>
#include <limits.h>

static napi_value plan(napi_env env,napi_callback_info info) {
    napi_value arg,output;size_t argc=1;napi_get_cb_info(env,info,&argc,&arg,NULL,NULL);
    uint32_t count;napi_get_array_length(env,arg,&count);
    if(!count||count>16){napi_throw_type_error(env,NULL,"bounded plan");return NULL;}
    probe_query *queries;napi_create_buffer(env,count*sizeof(*queries),(void**)&queries,&output);memset(queries,0,count*sizeof(*queries));
    for(uint32_t q=0;q<count;q++){
        napi_value path;napi_get_element(env,arg,q,&path);uint32_t depth;napi_get_array_length(env,path,&depth);
        if(depth>32){napi_throw_type_error(env,NULL,"bounded depth");return NULL;}queries[q].depth=depth;
        for(uint32_t d=0;d<depth;d++){
            napi_value key;napi_get_element(env,path,d,&key);size_t length;napi_get_value_string_utf8(env,key,NULL,0,&length);
            if(length>=128){napi_throw_type_error(env,NULL,"bounded key");return NULL;}napi_get_value_string_utf8(env,key,queries[q].names[d],128,&length);queries[q].lengths[d]=(uint32_t)length;
            queries[q].indices[d]=UINT32_MAX;char *end;unsigned long n=strtoul(queries[q].names[d],&end,10);char canonical[32];snprintf(canonical,sizeof canonical,"%lu",n);
            if(n<=UINT32_MAX&&*end==0&&!strcmp(canonical,queries[q].names[d]))queries[q].indices[d]=(uint32_t)n;
        }
    }
    return output;
}
static napi_value project(napi_env env,napi_callback_info info) {
    napi_value args[2],output,spans,wide;size_t argc=2,n,plan_bytes;void *raw,*plan_data;napi_get_cb_info(env,info,&argc,args,NULL,NULL);
    napi_get_buffer_info(env,args[0],&raw,&n);napi_get_buffer_info(env,args[1],&plan_data,&plan_bytes);
    size_t count=plan_bytes/sizeof(probe_query);probe_span found[16];uint32_t facts;
    if(!count||count>16||probe_select_facts(raw,n,plan_data,count,found,&facts)){napi_throw_type_error(env,NULL,"invalid projected input");return NULL;}
    napi_create_array_with_length(env,count,&spans);
    for(size_t i=0;i<count;i++){
        napi_value row;napi_get_null(env,&row);
        if(found[i].found){napi_create_array_with_length(env,2,&row);napi_value a,b;napi_create_uint32(env,found[i].start,&a);napi_create_uint32(env,found[i].end,&b);napi_set_element(env,row,0,a);napi_set_element(env,row,1,b);}
        napi_set_element(env,spans,i,row);
    }
    napi_create_object(env,&output);napi_set_named_property(env,output,"spans",spans);napi_get_boolean(env,facts!=0,&wide);napi_set_named_property(env,output,"wide",wide);return output;
}

static napi_value validate(napi_env env, napi_callback_info info) {
    napi_value arg, result;
    size_t argc = 1, length, count;
    void *bytes;
    napi_get_cb_info(env, info, &argc, &arg, NULL, NULL);
    if (argc != 1 || napi_get_buffer_info(env, arg, &bytes, &length) != napi_ok ||
        ix_measure(bytes, length, &count) != 0) {
        napi_throw_type_error(env, NULL, "invalid message text");
        return NULL;
    }
    napi_create_double(env, (double)count, &result);
    return result;
}
static napi_value init(napi_env env, napi_value exports) {
    napi_value fn;
    napi_create_function(env, "validate", NAPI_AUTO_LENGTH, validate, NULL, &fn);
    napi_set_named_property(env, exports, "validate", fn);
    napi_create_function(env,"plan",NAPI_AUTO_LENGTH,plan,NULL,&fn);napi_set_named_property(env,exports,"plan",fn);
    napi_create_function(env,"project",NAPI_AUTO_LENGTH,project,NULL,&fn);napi_set_named_property(env,exports,"project",fn);
    return exports;
}
NAPI_MODULE(NODE_GYP_MODULE_NAME, init)
