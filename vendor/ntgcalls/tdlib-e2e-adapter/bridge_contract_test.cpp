// SPDX-License-Identifier: LGPL-3.0-only
// This fixture verifies the *native delegation contract*, not encryption. It
// never sends media or claims the synthetic callback implements Telegram E2E.
#include "bridge_crypto.hpp"
#include <cassert>
#include <iostream>
struct Fixture { int mode=0; int calls=0; int64_t sender=-1; size_t prefix=0; };
int32_t fixture(void* c, int64_t sender, uint32_t prefix, const uint8_t* src,size_t size,uint8_t* dst,size_t cap,size_t* n){
    auto& f=*static_cast<Fixture*>(c); ++f.calls; f.sender=sender;f.prefix=prefix;
    if(f.mode==1)return -1;
    if(f.mode==2){*n=cap+1;return 0;}
    if(f.mode==3){std::copy(src,src+size,dst);*n=size;return 0;}
    if(f.mode==4){std::copy(src,src+size,dst);dst[0]^=1;dst[size]=4;*n=size+1;return 0;}
    if(sender==0){assert(cap>=size+1);std::copy(src,src+size,dst);dst[size]=7;*n=size+1;}else{assert(size>1);std::copy(src,src+size-1,dst);*n=size-1;}return 0;
}
int main(){Fixture f;hadal_e2e::Bridge bridge(fixture,&f);const bytes::binary v{1,2,3};auto enc=bridge.encrypt(v,1);assert(enc.size()==4&&enc[0]==1&&f.sender==0&&f.prefix==1);assert(bridge.decrypt(91,enc)==v&&f.sender==91);assert(bridge.decrypt(0,enc).empty());assert(bridge.encrypt(v,4).empty());assert(bridge.encrypt({},0).empty());for(int mode=1;mode<=4;++mode){f.mode=mode;assert(bridge.encrypt(v,1).empty());}f.mode=3;assert(bridge.decrypt(91,enc).empty());auto calls=f.calls;bridge.revoke();assert(bridge.encrypt(v,1).empty()&&bridge.decrypt(91,enc).empty()&&f.calls==calls);std::cout<<"Native E2E delegation contract: passed (fail-closed, prefix, bounds, revoke)\n";}
