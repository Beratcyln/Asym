/* ACXE independent entropy coder. Established byte rANS math (Duda),
   original C++17 implementation, no third-party compression libraries.
   Static normalized O0, selected O1 and selected exact O2 models. */
#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <limits>
#include <numeric>
#include <memory>
#include <stdexcept>
#include <string>
#include <utility>
#include <vector>
#if defined(__SSE2__) || defined(_M_X64)
#include <emmintrin.h>
#elif defined(__ARM_NEON) || defined(__aarch64__) || defined(_M_ARM64)
#include <arm_neon.h>
#endif
#ifdef _MSC_VER
#ifndef __builtin_expect
#define __builtin_expect(x, v) (x)
#endif
#ifndef __builtin_prefetch
#define __builtin_prefetch(...) ((void)0)
#endif
#endif

using u8=std::uint8_t; using u16=std::uint16_t; using u32=std::uint32_t; using u64=std::uint64_t;
using Vec=std::vector<u8>; using Hist=std::array<u32,256>;
constexpr size_t MIB=1024*1024, MAX_BLOCK=16*MIB, BH=24, FH=24;
constexpr u64 MAX_FILE=16ull*1024*1024*1024;
constexpr unsigned SCALE=12,TOT=1u<<SCALE,MASK=TOT-1;
constexpr std::array<u64,TOT+1> make_recip(){std::array<u64,TOT+1> a{};for(unsigned f=1;f<=TOT;++f)a[f]=(u64(1)<<32)/f;return a;}
static constexpr auto as14_recip=make_recip();
static inline u32 as14_div(u32 x,u32 f){u32 q=u32((u64(x)*as14_recip[f])>>32);return q+u32(x-q*f>=f);}

constexpr u32 RANS_L=1u<<23;
constexpr size_t MAX_O2=256,MAX_TABLES=1+256+MAX_O2;
void req(bool b,const char* s){if(!b)throw std::runtime_error(s);}
u16 ld16(const u8*p){return u16(p[0])|u16(p[1])<<8;}
u32 ld32(const u8*p){return u32(p[0])|u32(p[1])<<8|u32(p[2])<<16|u32(p[3])<<24;}
u64 ld64(const u8*p){return u64(ld32(p))|u64(ld32(p+4))<<32;}
void a16(Vec&v,u16 x){v.push_back(u8(x));v.push_back(u8(x>>8));}
void a32(Vec&v,u32 x){for(unsigned i=0;i<4;i++)v.push_back(u8(x>>(8*i)));}
void a64(Vec&v,u64 x){a32(v,u32(x));a32(v,u32(x>>32));}

constexpr std::array<std::array<u32,256>,8> crc_tables(){
    std::array<std::array<u32,256>,8>t{};
    for(unsigned i=0;i<256;i++){
        u32 v=i;for(int j=0;j<8;j++)v=(v>>1)^((v&1)?0xedb88320u:0);t[0][i]=v;
    }
    for(unsigned k=1;k<8;k++)for(unsigned i=0;i<256;i++){
        const u32 v=t[k-1][i];t[k][i]=(v>>8)^t[0][v&255];
    }
    return t;
}
u32 crc_update(u32 v,const u8*p,size_t n){
    static constexpr auto t=crc_tables();
    while(n>=8){
        const u32 a=ld32(p)^v,b=ld32(p+4);
        v=t[7][a&255]^t[6][a>>8&255]^t[5][a>>16&255]^t[4][a>>24]^
          t[3][b&255]^t[2][b>>8&255]^t[1][b>>16&255]^t[0][b>>24];
        p+=8;n-=8;
    }
    while(n--){v=(v>>8)^t[0][(v^*p++)&255];}
    return v;
}
u32 crc(const u8*p,size_t n){return ~crc_update(~u32(0),p,n);}

struct Reader{
    const u8*p;size_t n,pos=0;
    unsigned byte(){req(pos<n,"truncated stream");return p[pos++];}
    u16 get16(){req(n-pos>=2,"truncated u16");u16 x=ld16(p+pos);pos+=2;return x;}
    u32 get32(){req(n-pos>=4,"truncated u32");u32 x=ld32(p+pos);pos+=4;return x;}
    unsigned var(){unsigned x=byte();if(x<128)return x;unsigned y=byte();req(y>0&&y<128,"noncanonical/large varint");return (x&127)+(y<<7);}
};
void var(Vec&v,unsigned x){req(x<=TOT,"frequency overflow");if(x<128)v.push_back(u8(x));else {v.push_back(u8(128|(x&127)));v.push_back(u8(x>>7));}}

struct Model{
    std::array<u16,256> f{},start{};
    std::array<u8,TOT> sym{};
    void finish(bool decode=false){
        unsigned sum=0;
        for(unsigned i=0;i<256;i++){
            start[i]=u16(sum);
            req(sum+f[i]<=TOT,"frequency sum overflow");
            if(decode)std::fill(sym.begin()+sum,sym.begin()+sum+f[i],u8(i));
            sum+=f[i];
        }
        req(sum==TOT,"frequency sum must equal ANS scale");
    }
};
Model normalize(const Hist&h){
    Model m;u64 count=0;unsigned active=0;
    for(auto x:h){count+=x;active+=x!=0;}
    req(count>0&&active<=TOT,"empty histogram");
    const unsigned room=TOT-active;unsigned sum=0;
    std::vector<std::pair<u64,unsigned>>rem;rem.reserve(active);
    for(unsigned i=0;i<256;i++)if(h[i]){
        u64 scaled=u64(h[i])*room;
        const unsigned q=unsigned(scaled/count);
        m.f[i]=u16(1+q);sum+=1+q;rem.emplace_back(scaled%count,i);
    }
    req(sum<=TOT&&TOT-sum<=rem.size(),"normalization error");
    unsigned left=TOT-sum;
    auto cmp=[](auto a,auto b){return a.first!=b.first?a.first>b.first:a.second<b.second;};
    // Only the set of top remainders matters; no need to order the whole list.
    if(left&&left<rem.size())std::nth_element(rem.begin(),rem.begin()+left,rem.end(),cmp);
    for(unsigned i=0;i<left;i++)m.f[rem[i].second]++;
    m.finish();return m;
}
double cost_bits(const Hist&h,const Model&m){
    static const auto bitcost=[](){std::array<double,TOT+1> v{};for(unsigned i=1;i<=TOT;++i)v[i]=SCALE-std::log2(double(i));return v;}();
    double v=0;
    for(unsigned i=0;i<256;i++)if(h[i]){
        if(!m.f[i])return std::numeric_limits<double>::infinity();
        v+=double(h[i])*bitcost[m.f[i]];
    }
    return v;
}
Vec model_bytes(const Model&m){
    Vec sparse,dense;unsigned active=0;
    for(auto f:m.f)active+=f!=0;
    sparse.push_back(0);a16(sparse,u16(active));dense.push_back(1);
    unsigned left=active;
    for(unsigned i=0;i<256;i++){
        var(dense,m.f[i]);
        if(m.f[i]){sparse.push_back(u8(i));if(--left)var(sparse,m.f[i]);}
    }
    return sparse.size()<=dense.size()?std::move(sparse):std::move(dense);
}
static size_t model_size(const Model&m){
    size_t sparse=3,dense=1;unsigned last=0;
    for(unsigned i=0;i<256;++i){unsigned f=m.f[i];dense+=f<128?1:2;if(f){sparse+=1+(f<128?1:2);last=f;}}
    sparse-=last<128?1:2;
    return std::min(sparse,dense);
}
Model read_model(Reader&r){
    Model m;const auto mode=r.byte();unsigned sum=0;
    if(mode==0){
        const unsigned n=r.get16();req(n>=1&&n<=256,"invalid sparse table");
        int prev=-1;
        for(unsigned j=0;j<n;j++){
            const unsigned c=r.byte();req(int(c)>prev,"bad sparse symbol order");prev=int(c);
            const unsigned f=j+1==n?TOT-sum:r.var();
            req(f>0&&sum+f<=TOT,"bad sparse frequency");m.f[c]=u16(f);sum+=f;
        }
    }else if(mode==1){
        for(unsigned i=0;i<256;i++){
            const unsigned f=r.var();req(sum+f<=TOT,"bad dense frequency");
            m.f[i]=u16(f);sum+=f;
        }
    }else throw std::runtime_error("unknown model form");
    req(sum==TOT,"invalid total frequency");m.finish(true);return m;
}


/* ASC1: static, file-trained high-order context bank + byte rANS.
   New own-code implementation using our existing entropy primitives.
   No CM2 adaptation, no external compression engine. */
#include <unordered_map>
#include <chrono>
using Clock=std::chrono::steady_clock;
static constexpr unsigned ORDERS[]={1,2,3,4,6,8};
static constexpr size_t NORD=6, CAP=16<<20;
static constexpr u64 mask_order(unsigned o){return o==8?~u64(0):(u64(1)<<(8*o))-1;}
static u64 hash64(u64 x){x^=x>>30;x*=0xbf58476d1ce4e5b9ULL;x^=x>>27;x*=0x94d049bb133111ebULL;return x^(x>>31);}
struct Flat{
 struct Slot{u64 key=0;u16 id=0;};std::vector<Slot> slots;size_t mask=0;
 void init(size_t n){if(!n)return;size_t cap=2;while(cap<n*2)cap*=2;slots.resize(cap);mask=cap-1;}
 void put(u64 k,u16 id){req(id!=0&&!slots.empty(),"bad model table");size_t x=hash64(k)&mask;while(slots[x].id){req(slots[x].key!=k,"duplicate context");x=(x+1)&mask;}slots[x]={k,id};}
 unsigned find(u64 k)const{if(slots.empty())return 0;size_t x=hash64(k)&mask;while(slots[x].id){if(slots[x].key==k)return slots[x].id;x=(x+1)&mask;}return 0;}
};
struct ContextBank{
 std::vector<Model> bank;
 std::array<Flat,NORD> lookup;
 unsigned max_level=0;
 std::array<std::vector<std::pair<u64,Vec>>,NORD> meta;
 unsigned id(u64 recent,size_t pos,unsigned levels=NORD) const{
  for(unsigned l=std::min<unsigned>(max_level,levels);l>0;){--l;unsigned o=ORDERS[l];if(pos>=o){unsigned x=lookup[l].find(recent&mask_order(o));if(x)return x;}}
  return 0;
 }
 Vec serialize()const{
  Vec v=model_bytes(bank[0]);v.push_back(u8(max_level));
  for(unsigned l=0;l<max_level;++l){
   a16(v,u16(meta[l].size()));
   for(auto& q:meta[l]){for(unsigned j=0;j<ORDERS[l];++j)v.push_back(u8(q.first>>(8*j)));v.insert(v.end(),q.second.begin(),q.second.end());}
  }return v;
 }
};
struct KeyHash{size_t operator()(u64 x)const{return size_t(hash64(x));}};
static ContextBank train(const u8*d,size_t n,const u8*literal,unsigned effort){
 ContextBank b;Hist all{};size_t literals=0;
 for(size_t i=0;i<n;++i)if(!literal||literal[i]){++all[d[i]];++literals;}
 if(!literals)all[0]=1;
 b.bank.push_back(normalize(all));if(literals<256)return b;
 size_t maxlevels=effort==0?2:effort==1?4:6;
 size_t budget=effort==0?512:effort==1?2048:4096;
 for(unsigned l=0;l<maxlevels;++l){
   unsigned o=ORDERS[l];if(n<=o)break;
   std::unordered_map<u64,u32,KeyHash> counts;counts.reserve(std::min<size_t>(n,65536));
   u64 recent=0;
   for(size_t i=0;i<n;++i){if(i>=o&&(!literal||literal[i]))++counts[recent&mask_order(o)];recent=(recent<<8)|d[i];}
   std::vector<std::pair<u64,u32>> top;
   unsigned minimum=o<=2?16:24;
   for(auto &e:counts)if(e.second>=minimum)top.emplace_back(e.first,e.second);
   auto cmp=[](auto a,auto b){return a.second!=b.second?a.second>b.second:a.first<b.first;};
   size_t candidates=std::min(budget,size_t(o<=2?2048:1536));
   if(top.size()>candidates){std::nth_element(top.begin(),top.begin()+candidates,top.end(),cmp);top.resize(candidates);}
   if(top.empty())continue;
   std::sort(top.begin(),top.end(),cmp);
   Flat select;select.init(top.size());
   std::vector<Hist> hh(top.size());
   for(unsigned j=0;j<top.size();++j)select.put(top[j].first,u16(j+1));
   recent=0;
   for(size_t i=0;i<n;++i){if(i>=o&&(!literal||literal[i])){unsigned id=select.find(recent&mask_order(o));if(id)++hh[id-1][d[i]];}recent=(recent<<8)|d[i];}
   std::vector<std::pair<u64,u16>> chosen;
   for(unsigned j=0;j<top.size()&&b.bank.size()<budget;++j){
     u64 key=top[j].first;Model m=normalize(hh[j]);size_t meta_size=model_size(m);
     unsigned base=b.id(key,o,l);
     double saving=cost_bits(hh[j],b.bank[base])-cost_bits(hh[j],m);
     if(saving>8*(meta_size+o)+16){
       Vec meta=model_bytes(m);chosen.emplace_back(key,u16(b.bank.size()));b.meta[l].emplace_back(key,std::move(meta));b.bank.push_back(std::move(m));
     }
   }
   if(!chosen.empty()){
     b.lookup[l].init(chosen.size());for(auto e:chosen)b.lookup[l].put(e.first,e.second);
     b.max_level=l+1;
   }
 }
 return b;
}
static ContextBank parse_bank(Reader&r){
 ContextBank b;b.bank.push_back(read_model(r));unsigned levels=r.byte();req(levels<=NORD,"bad ASC levels");b.max_level=levels;
 for(unsigned l=0;l<levels;++l){
   unsigned count=r.get16();req(count<=4096&&b.bank.size()+count<=4096,"bank size");
   b.lookup[l].init(count);
   for(unsigned j=0;j<count;++j){
     u64 key=0;for(unsigned k=0;k<ORDERS[l];++k)key|=u64(r.byte())<<(8*k);
     b.lookup[l].put(key,u16(b.bank.size()));b.bank.push_back(read_model(r));
   }
 }
 return b;
}
static Vec coded_literals(const u8*d,size_t n,const u8*literal,const ContextBank&b){
 std::vector<u16> ids;ids.reserve(n);
 u64 recent=0;
 for(size_t i=0;i<n;++i){if(!literal||literal[i])ids.push_back(u16(b.id(recent,i)));recent=(recent<<8)|d[i];}
 Vec rev;rev.reserve(n);std::array<u32,4>x{RANS_L,RANS_L,RANS_L,RANS_L};size_t j=ids.size();
 for(size_t i=n;i>0;){--i;if(literal&&!literal[i])continue;--j;
   const Model&t=b.bank[ids[j]];unsigned s=d[i],f=t.f[s],c=t.start[s];req(f,"zero freq");
   u32 &state=x[j&3],limit=((RANS_L>>SCALE)<<8)*f;
   while(state>=limit){rev.push_back(u8(state));state>>=8;}
   u32 k=as14_div(state,f);state=(k<<SCALE)+(state-k*f)+c;
 }
 Vec body=b.serialize();for(u32 s:x)a32(body,s);body.insert(body.end(),rev.rbegin(),rev.rend());return body;
}
struct LiteralDecoder{
 Reader r;ContextBank bank;std::array<u32,4> x{};size_t j=0;
 LiteralDecoder(const u8*p,size_t n):r{p,n},bank(parse_bank(r)){for(auto& s:x){s=r.get32();req(s>=RANS_L&&s<(RANS_L<<8),"bad ASC state");}}
 u8 next(u64 recent,size_t pos){
   const Model&t=bank.bank[bank.id(recent,pos)];u32&state=x[j++&3];unsigned slot=state&MASK,s=t.sym[slot];
   req(t.f[s]>0&&slot>=t.start[s]&&slot<t.start[s]+t.f[s],"bad ASC slot");
   state=u32(t.f[s])*(state>>SCALE)+slot-t.start[s];while(state<RANS_L)state=(state<<8)|r.byte();return u8(s);
 }
 void finish(){for(auto s:x)req(s==RANS_L,"ASC terminal");req(r.pos==r.n,"ASC trailing");}
};
// Offline exact-context predictor: a small sequence command can reproduce bytes
// directly from a prior occurrence. Literal model is still selected using actual
// reconstructed context (not concatenated literal bytes).
struct Token{u32 len,dist;}; // dist=0 literal run
static u32 hash4(const u8*p){u32 v=ld32(p);v^=v>>16;v*=0x7feb352d;v^=v>>15;return v;}
static std::vector<Token> tokenize(const u8*d,size_t n,std::vector<u8>&lit,unsigned effort){
  constexpr u32 SZ=1<<18;std::vector<u32> last(SZ,0),second(SZ,0);
  std::vector<Token> tok;lit.resize(n);
  size_t p=0,run=0;
  auto insert=[&](size_t pos){if(pos+4<=n){u32 h=hash4(d+pos)&(SZ-1);second[h]=last[h];last[h]=u32(pos+1);}};
  auto match=[&](size_t at){Token b{0,0};if(at+4>n)return b;
   u32 h=hash4(d+at)&(SZ-1);
   for(u32 val:{last[h],second[h]})if(val){
     size_t q=val-1;if(q>=at||ld32(d+q)!=ld32(d+at))continue;
     size_t len=4;while(at+len+8<=n&&std::memcmp(d+at+len,d+q+len,8)==0)len+=8;
     while(at+len<n&&d[at+len]==d[q+len])++len;
     if(len>b.len)b={u32(len),u32(at-q)};
   }return b;
  };
  while(p<n){
   Token b=match(p);
   if(b.len>=4&&b.dist>32768&&b.len<6)b={0,0};
   insert(p);
   // Lazy parser: expensive search is encoder-only; opening executes commands.
   if(b.len>=4&&effort>=1&&p+1<n){
      Token next=match(p+1);if(next.len>b.len+1)b={0,0};
   }
   if(b.len>=4){if(run){tok.push_back({u32(run),0});run=0;}tok.push_back(b);
      for(size_t j=1;j<b.len;++j)insert(p+j);p+=b.len;
   }else{lit[p++]=1;++run;}
  }
  if(run)tok.push_back({u32(run),0});
  return tok;
}
// Token channels encoded independently via original rANS primitives with same
// static O0/O1/O2 matcher for bytes; no library codec.
static void var32(Vec&v,u32 n){while(n>=128){v.push_back(u8(n|128));n>>=7;}v.push_back(u8(n));}
static u32 getvar32(Reader&r){u32 v=0;for(unsigned i=0;i<5;++i){u32 b=r.byte();req(i!=4||b<16,"varint overflow");v|=(b&127)<<(7*i);if(!(b&128))return v;}throw std::runtime_error("varint overflow");}
static Vec token_stream(const std::vector<Token>& t){
 Vec flags,lens,dists;flags.reserve(t.size());lens.reserve(t.size());dists.reserve(t.size());
 for(auto q:t){flags.push_back(q.dist?1:0);var32(lens,q.len);if(q.dist)var32(dists,q.dist);}
 Vec out;a32(out,u32(t.size()));
 for(auto* v:{&flags,&lens,&dists}){
    Vec enc;
    if(!v->empty()){
     Hist h{};for(u8 s:*v)++h[s];Model m=normalize(h);
     Vec meta=model_bytes(m);std::array<u32,4>x{RANS_L,RANS_L,RANS_L,RANS_L};Vec rev;
     for(size_t i=v->size();i>0;){--i;unsigned s=(*v)[i],f=m.f[s],c=m.start[s];u32&state=x[i&3];
      const u32 lim=((RANS_L>>SCALE)<<8)*f;while(state>=lim){rev.push_back(u8(state));state>>=8;}
      u32 q=as14_div(state,f);state=(q<<SCALE)+(state-q*f)+c;
     }enc=std::move(meta);for(u32 s:x)a32(enc,s);enc.insert(enc.end(),rev.rbegin(),rev.rend());
    }
    bool raw=enc.size()>=v->size();a32(out,u32(v->size()));a32(out,u32(raw?v->size():enc.size())|(raw?0x80000000U:0));auto&b=raw?*v:enc;out.insert(out.end(),b.begin(),b.end());
 }return out;
}
static Vec decode_tok_channel(Reader&r,size_t cap){
 u32 n=r.get32(),len=r.get32();bool raw=len>>31;len&=0x7fffffff;req(n<=cap&&len<=r.n-r.pos,"tok cap");
 const u8*p=r.p+r.pos;r.pos+=len;
 if(raw){req(n==len,"tok raw mismatch");return Vec(p,p+len);}
 req(n>0,"tok empty");Reader q{p,len};Model m=read_model(q);std::array<u32,4>x{};for(auto& s:x){s=q.get32();req(s>=RANS_L&&s<(RANS_L<<8),"tok state");}
 Vec out(n);
 for(size_t i=0;i<n;++i){u32&state=x[i&3];unsigned slot=state&MASK,s=m.sym[slot];out[i]=u8(s);state=u32(m.f[s])*(state>>SCALE)+slot-m.start[s];while(state<RANS_L)state=(state<<8)|q.byte();}
 for(auto s:x)req(s==RANS_L,"tok terminal");req(q.pos==q.n,"tok trailing");return out;
}
static Vec encode_asc(const u8*d,size_t n,unsigned effort,unsigned mode){
 req(n<=CAP&&mode<=2&&effort<=2,"ASC size/mode");Vec body;unsigned selected=0;
 if(n>=64){
   if(mode!=2){auto b=train(d,n,nullptr,effort);Vec z=coded_literals(d,n,nullptr,b);if(z.size()<n){body=std::move(z);selected=1;}}
   if(mode!=1){
      std::vector<u8> lit;auto tokens=tokenize(d,n,lit,effort);Vec t=token_stream(tokens);
      auto b=train(d,n,lit.data(),effort);Vec z=coded_literals(d,n,lit.data(),b);
      if(t.size()+z.size()+4<(selected?body.size():n)){
        body.clear();a32(body,u32(t.size()));body.insert(body.end(),t.begin(),t.end());body.insert(body.end(),z.begin(),z.end());selected=2;
      }
   }
 }
 if(!selected)body.assign(d,d+n);
 Vec out={'A','S','C','1',u8(selected),0,0,0};a32(out,u32(n));a32(out,u32(body.size()));a32(out,crc(d,n));a32(out,crc(body.data(),body.size()));out.insert(out.end(),body.begin(),body.end());return out;
}
static Vec decode_asc(const u8*p,size_t len){
 req(len>=24&&std::memcmp(p,"ASC1",4)==0&&p[4]<=2&&p[5]==0&&p[6]==0&&p[7]==0,"bad ASC header");
 unsigned mode=p[4],n=ld32(p+8),size=ld32(p+12);req(n<=CAP&&size==len-24&&crc(p+24,size)==ld32(p+20),"ASC payload");
 Vec out;out.reserve(n);
 if(!mode){req(size==n,"ASC raw length");out.assign(p+24,p+len);}
 else if(mode==1){
    LiteralDecoder dec(p+24,size);u64 recent=0;for(unsigned i=0;i<n;++i){u8 c=dec.next(recent,i);out.push_back(c);recent=(recent<<8)|c;}dec.finish();
 }else{
    Reader r{p+24,size};u32 ts=r.get32();req(ts<=r.n-r.pos,"tok length");Reader t{r.p+r.pos,ts};r.pos+=ts;
    u32 nt=t.get32();req(nt<=n,"tok count");Vec flags=decode_tok_channel(t,n),lens=decode_tok_channel(t,5ull*n),dists=decode_tok_channel(t,5ull*n);
    req(t.pos==t.n&&flags.size()==nt,"tok stream size");Reader lr{lens.data(),lens.size()},dr{dists.data(),dists.size()};
    LiteralDecoder dec(r.p+r.pos,r.n-r.pos);u64 recent=0;
    for(u8 flag:flags){
       u32 count=getvar32(lr);req(count>0&&count<=n-out.size()&&flag<=1,"tok length/flag");
       if(flag){u32 dist=getvar32(dr);req(dist&&dist<=out.size(),"tok distance");for(u32 j=0;j<count;++j){u8 c=out[out.size()-dist];out.push_back(c);recent=(recent<<8)|c;}}
       else for(u32 j=0;j<count;++j){u8 c=dec.next(recent,out.size());out.push_back(c);recent=(recent<<8)|c;}
    }
    req(lr.pos==lr.n&&dr.pos==dr.n&&out.size()==n,"tok terminal");dec.finish();
 }
 req(out.size()==n&&crc(out.data(),out.size())==ld32(p+16),"ASC output CRC");return out;
}
#ifdef _WIN32
#define ASC_EXPORT extern "C" __declspec(dllexport)
#else
#define ASC_EXPORT extern "C" __attribute__((visibility("default")))
#endif
ASC_EXPORT int64_t asc_encode(const u8*p,size_t n,u8*out,size_t cap,int effort,int mode){
 try{req(p&&out,"null");auto v=encode_asc(p,n,effort,mode);req(v.size()<=cap,"buffer");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}
ASC_EXPORT int64_t asc_decode(const u8*p,size_t n,u8*out,size_t cap){
 try{req(p&&out,"null");auto v=decode_asc(p,n);req(v.size()<=cap,"buffer");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}


/* ASP1: compiled residual-rank tables + simple context-memory predictor.
   Unlike CM2, no per-bit probability arithmetic or model-weight updates. */
static constexpr size_t PO=5;
static constexpr unsigned PORD[PO]={1,2,3,4,6};
static constexpr unsigned PSZ[PO]={8,16,17,18,18};
static constexpr unsigned ESC=15,CAT=512;
struct PEntry{u64 key=0;u8 last=0,prev=0,valid=0;};
struct Prediction{
 std::array<std::vector<PEntry>,PO> table;
 std::array<PEntry*,PO> at{};
 std::array<u64,PO> keys{};
 std::array<u8,15> cand{};unsigned count=0,cls=0;bool correct=false;
 unsigned level=PO;
 Prediction(unsigned l):level(l){for(unsigned i=0;i<level;++i)table[i].resize(1u<<PSZ[i]);}
 static unsigned cat(u8 c){if(c==0)return 0;if(c==' '||c=='\n'||c=='\r'||c=='\t')return 1;if(c>='a'&&c<='z')return 2;if(c>='A'&&c<='Z')return 3;if(c>='0'&&c<='9')return 4;if(c<32)return 5;return c<128?6:7;}
 void add(u8 b){for(unsigned i=0;i<count;++i)if(cand[i]==b)return;if(count<15)cand[count++]=b;}
 void prepare(u64 recent,size_t pos){
   count=0;unsigned mask=0;
   for(unsigned i=0;i<level;++i){
      unsigned o=PORD[i];u64 key=recent&mask_order(o);keys[i]=key;
      at[i]=pos>=o?&table[i][(i<2?key:hash64(key))&(table[i].size()-1)]:nullptr;
      auto e=at[i];if(e&&e->valid&&e->key==key)mask|=1u<<i;
   }
   for(unsigned k=level;k>0;){--k;if(mask&(1u<<k))add(at[k]->last);}
   // Second recency candidates are useful after recurring prefixes; include
   // high-order alternatives first. Lower-order second prediction too.
   for(unsigned k=level;k>0;){--k;if((mask&(1u<<k))&&at[k]->valid>=2)add(at[k]->prev);}
   cls=mask+32*(unsigned(correct)+2*cat(u8(recent)));
 }
 void update(u8 c,unsigned rank){
   for(unsigned i=0;i<level;++i){auto e=at[i];if(!e)continue;
      if(!e->valid||e->key!=keys[i]){*e={keys[i],c,0,1};}
      else if(e->last!=c){e->prev=e->last;e->last=c;e->valid=2;}
   }
   correct=rank==0;
 }
};
struct RankBank{
 std::array<u16,CAT> id{};std::vector<Model> bank;
 std::vector<std::pair<u16,Vec>> meta;Vec base;
 Vec serialize()const{Vec v=base;a16(v,u16(meta.size()));for(auto&k:meta){a16(v,k.first);v.insert(v.end(),k.second.begin(),k.second.end());}return v;}
};
static RankBank rank_train(const std::vector<u16>&cl,const Vec&rank){
 RankBank b;Hist all{};std::vector<Hist> h(CAT);
 for(size_t i=0;i<rank.size();++i){++all[rank[i]];++h[cl[i]][rank[i]];}
 if(rank.empty())all[ESC]=1;b.bank.push_back(normalize(all));b.base=model_bytes(b.bank[0]);
 for(unsigned c=0;c<CAT;++c){u32 n=std::accumulate(h[c].begin(),h[c].end(),u32(0));if(n<32)continue;
   Model m=normalize(h[c]);Vec s=model_bytes(m);
   if(cost_bits(h[c],b.bank[0])-cost_bits(h[c],m)>8*(s.size()+2)){b.id[c]=u16(b.bank.size());b.bank.push_back(std::move(m));b.meta.emplace_back(u16(c),std::move(s));}
 }return b;
}
static Vec rank_encode(const std::vector<u16>&cl,const Vec&rank,const RankBank&b){
 Vec rev;std::array<u32,4>x{RANS_L,RANS_L,RANS_L,RANS_L};
 for(size_t i=rank.size();i>0;){--i;const Model&t=b.bank[b.id[cl[i]]];unsigned s=rank[i],f=t.f[s],c=t.start[s];u32&state=x[i&3];req(f,"rank freq");
   u32 lim=((RANS_L>>SCALE)<<8)*f;while(state>=lim){rev.push_back(u8(state));state>>=8;}u32 q=as14_div(state,f);state=(q<<SCALE)+(state-q*f)+c;
 }Vec out=b.serialize();for(u32 s:x)a32(out,s);out.insert(out.end(),rev.rbegin(),rev.rend());return out;
}
struct RankDecoder{
 Reader r;std::array<u16,CAT>ids{};std::vector<Model>bank;std::array<u32,4>x{};size_t j=0;
 RankDecoder(const u8*p,size_t n):r{p,n}{
  bank.push_back(read_model(r));unsigned count=r.get16();req(count<=CAT,"rank count");
  for(unsigned i=0;i<count;++i){unsigned c=r.get16();req(c<CAT&&ids[c]==0,"rank class");ids[c]=u16(bank.size());bank.push_back(read_model(r));}
  for(auto&s:x){s=r.get32();req(s>=RANS_L&&s<(RANS_L<<8),"rank state");}
 }
 unsigned next(unsigned cls){const Model&t=bank[ids[cls]];u32&state=x[j++&3];unsigned slot=state&MASK,s=t.sym[slot];
  state=u32(t.f[s])*(state>>SCALE)+slot-t.start[s];while(state<RANS_L)state=(state<<8)|r.byte();return s;}
 void finish(){for(u32 s:x)req(s==RANS_L,"rank terminal");req(r.pos==r.n,"rank trailing");}
};
static Vec encode_asp(const u8*d,size_t n,unsigned effort,unsigned level){
 req(n<=CAP&&effort<=2&&level>=2&&level<=PO,"ASP size");
 Vec body;unsigned selected=0;
 if(n>=64){
  Prediction p(level);Vec ranks(n),lit(n);std::vector<u16>cl(n);u64 recent=0;
  for(size_t i=0;i<n;++i){p.prepare(recent,i);unsigned rank=ESC;for(unsigned j=0;j<p.count;++j)if(p.cand[j]==d[i]){rank=j;break;}ranks[i]=u8(rank);lit[i]=rank==ESC;cl[i]=u16(p.cls);p.update(d[i],rank);recent=(recent<<8)|d[i];}
  auto b=rank_train(cl,ranks);Vec r=rank_encode(cl,ranks,b);
  auto lb=train(d,n,lit.data(),effort);Vec l=coded_literals(d,n,lit.data(),lb);
  if(r.size()+l.size()+4<n){a32(body,u32(r.size()));body.insert(body.end(),r.begin(),r.end());body.insert(body.end(),l.begin(),l.end());selected=1;}
 }
 if(!selected)body.assign(d,d+n);
 Vec out={'A','S','P','1',u8(selected),u8(level),0,0};a32(out,u32(n));a32(out,u32(body.size()));a32(out,crc(d,n));a32(out,crc(body.data(),body.size()));out.insert(out.end(),body.begin(),body.end());return out;
}
static Vec decode_asp(const u8*p,size_t len){
 req(len>=24&&std::memcmp(p,"ASP1",4)==0&&p[4]<=1&&p[5]>=2&&p[5]<=PO&&!p[6]&&!p[7],"ASP header");
 unsigned mode=p[4],level=p[5],n=ld32(p+8),size=ld32(p+12);req(n<=CAP&&size==len-24&&crc(p+24,size)==ld32(p+20),"ASP payload");
 Vec out;out.reserve(n);
 if(!mode){req(size==n,"ASP raw size");out.assign(p+24,p+len);}
 else{
    Reader r{p+24,size};u32 rs=r.get32();req(rs<=r.n-r.pos,"ASP rank length");RankDecoder rank(r.p+r.pos,rs);r.pos+=rs;LiteralDecoder literal(r.p+r.pos,r.n-r.pos);
    Prediction pred(level);u64 recent=0;
    for(size_t i=0;i<n;++i){pred.prepare(recent,i);unsigned k=rank.next(pred.cls);u8 c;
       if(k==ESC)c=literal.next(recent,i);else{req(k<pred.count,"ASP rank bound");c=pred.cand[k];}
       out.push_back(c);pred.update(c,k);recent=(recent<<8)|c;
    }
    rank.finish();literal.finish();
 }
 req(out.size()==n&&crc(out.data(),out.size())==ld32(p+16),"ASP output CRC");return out;
}
ASC_EXPORT int64_t asp_encode(const u8*p,size_t n,u8*out,size_t cap,int effort,int level){
 try{req(p&&out,"null");auto v=encode_asp(p,n,effort,level);req(v.size()<=cap,"buffer");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}
ASC_EXPORT int64_t asp_decode(const u8*p,size_t n,u8*out,size_t cap){
 try{req(p&&out,"null");auto v=decode_asp(p,n);req(v.size()<=cap,"buffer");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}



/* ASB1: offline cyclic-context sorting, static rank/run models + native inverse.
   BWT and MTF are established transforms; this is independent implementation. */
static Vec bwt_encode_legacy(const u8*d,u32 n,u32&primary,std::vector<u32>* context_order=nullptr){
 req(n>0&&n<=CAP,"BWT size");
 std::vector<u32> order(n),cl(n),neworder(n),newcl(n),count(std::max(n,256u));
 for(u32 i=0;i<n;++i)++count[d[i]];
 for(unsigned i=1;i<256;++i)count[i]+=count[i-1];
 for(u32 i=n;i>0;){--i;order[--count[d[i]]]=i;}
 u32 classes=1;cl[order[0]]=0;
 for(u32 i=1;i<n;++i){if(d[order[i]]!=d[order[i-1]])++classes;cl[order[i]]=classes-1;}
 for(u32 span=1;span<n&&classes<n;span*=2){
   for(u32 i=0;i<n;++i)neworder[i]=order[i]>=span?order[i]-span:order[i]+n-span;
   std::fill(count.begin(),count.begin()+classes,0);for(u32 i=0;i<n;++i)++count[cl[neworder[i]]];
   for(u32 i=1;i<classes;++i)count[i]+=count[i-1];
   for(u32 i=n;i>0;){--i;u32 j=neworder[i];order[--count[cl[j]]]=j;}
   u32 next=1;newcl[order[0]]=0;
   for(u32 i=1;i<n;++i){u32 a=order[i],b=order[i-1],a2=a+span,b2=b+span;if(a2>=n)a2-=n;if(b2>=n)b2-=n;
      if(cl[a]!=cl[b]||cl[a2]!=cl[b2])++next;newcl[a]=next-1;}
   cl.swap(newcl);classes=next;
 }
 Vec out(n);primary=0;
 for(u32 i=0;i<n;++i){u32 p=order[i];out[i]=d[p?p-1:n-1];if(!p)primary=i;}
 if(context_order)*context_order=std::move(order);
 return out;
}
/* Cyclic induced sorting, independently implemented from L/S induction idea.
   For periodic strings sort the primitive ring and reconstruct the historical tie index.
   No sentinel or 2x duplicated input.  Each recursive alphabet has <= n/2
   items; a repeated reduced string is marked ambiguous and unwinds. */
template<class Symbol>
static bool cyclic_induce(const Symbol* d,u32 n,u32 alphabet,std::vector<u32>& sa){
 const u32 missing=~u32(0);
 sa.resize(n);
 if(n==1){sa[0]=0;return true;}
 u32 boundary=n-1;
 while(d[boundary]==d[(boundary+1==n)?0:boundary+1]){
   if(!boundary)return false;
   --boundary;
 }
 std::vector<u8> type(n);
 type[boundary]=d[boundary]<d[boundary+1==n?0:boundary+1];
 // Traverse backwards once around the ring. At an equal pair, inherit type.
 u32 next=boundary;
 for(u32 k=1;k<n;++k){
   u32 i=next?next-1:n-1;
   type[i]=(d[i]==d[next])?type[next]:d[i]<d[next];next=i;
 }
 std::vector<u32> start(alphabet+1);
 std::vector<u32> lms; lms.reserve(n/2);
 for(u32 i=0;i<n;++i){
   ++start[u32(d[i])+1];
   if(type[i]&&!type[i?i-1:n-1]){lms.push_back(i);type[i]|=2;}
 }
 for(u32 i=1;i<=alphabet;++i)start[i]+=start[i-1];
 std::vector<u32> cursor(alphabet);
 auto induce=[&](const std::vector<u32>& seed){
   std::fill(sa.begin(),sa.end(),missing);
   std::copy(start.begin()+1,start.end(),cursor.begin());
   for(u32 i=u32(seed.size());i;){u32 j=seed[--i];sa[--cursor[d[j]]]=j;}
   std::copy(start.begin(),start.end()-1,cursor.begin());
   for(u32 i=0;i<n;++i){
     u32 j=sa[i];if(j==missing)continue;
     u32 p=j?j-1:n-1;
     if(!type[p])sa[cursor[d[p]]++]=p;
   }
   std::copy(start.begin()+1,start.end(),cursor.begin());
   for(u32 i=n;i;){
     u32 j=sa[--i];if(j==missing)continue;
     u32 p=j?j-1:n-1;
     if(type[p])sa[--cursor[d[p]]]=p;
   }
 };
 if(lms.size()==1){induce(lms);return true;}
 induce(lms);
 u32 m=u32(lms.size());std::unique_ptr<u32[]> labels(new u32[(n+1)/2]);std::vector<u32> reduced(m),ranks;
 for(u32 i=0;i<m;++i)labels[lms[i]>>1]=i;
 // Compare inclusive LMS substrings. Interior equality implies equal L/S
 // transitions; each substring appears in at most two comparisons.
 auto equal_lms=[&](u32 a,u32 b){
   for(u32 k=0;k<n;++k){
     if(d[a]!=d[b]||type[a]!=type[b])return false;
     if(k&&((type[a]|type[b])&2))return (type[a]&type[b]&2)!=0;
     if(++a==n)a=0;if(++b==n)b=0;
   }return true;
 };
 u32 name=0,previous=missing,seen=0;
 for(u32 p:sa){
   if(p==missing||!(type[p]&2))continue;
   if(previous!=missing&&!equal_lms(previous,p))++name;
   reduced[labels[p>>1]]=name;previous=p;++seen;
 }
 req(seen==m,"induced LMS coverage");
 if(name+1==m){
   ranks.resize(m);for(u32 i=0;i<m;++i)ranks[reduced[i]]=i;
 }else if(!cyclic_induce(reduced.data(),m,name+1,ranks))return false;
 for(u32&i:ranks)i=lms[i];
 induce(ranks);
 return true;
}
static Vec bwt_encode(const u8*d,u32 n,u32&primary,std::vector<u32>* context_order=nullptr,bool* unique=nullptr){
 if(unique)*unique=true;
 req(n>0&&n<=CAP,"BWT size");
 std::vector<u32> order;
 // Reduce only if the induced recursion detects periodic ambiguity.
 if(!cyclic_induce(d,n,256,order)){
   if(unique)*unique=false;
   std::vector<u32> prefix(n);
   for(u32 i=1;i<n;++i){u32 k=prefix[i-1];while(k&&d[k]!=d[i])k=prefix[k-1];prefix[i]=k+(d[k]==d[i]);}
   const u32 period=n-prefix[n-1];
   if(period==n||n%period||!cyclic_induce(d,period,256,order))return bwt_encode_legacy(d,n,primary,context_order);
   const u32 copies=n/period;
   // Legacy stable prefix-doubling shifts equal rotations by -(1+2+4+...),
   // i.e. -(nextpow2(n)-1), from their starting ascending indexes. Within
   // the group equivalent to rotation zero, rank is floor((shift%n)/period).
   u32 pow2=1;while(pow2<n)pow2*=2;
   const u32 tie=((pow2-1)%n)/period;
   Vec out(n);primary=0;
   if(context_order)context_order->resize(n);
   for(u32 i=0;i<period;++i){
     u32 p=order[i];req(p<period,"induced BWT coverage");
     std::fill_n(out.begin()+i*copies,copies,d[p?p-1:period-1]);
     if(context_order)for(u32 j=0;j<copies;++j)(*context_order)[i*copies+j]=p+j*period;
     if(!p)primary=i*copies+tie;
   }
   return out;
 }
 Vec out(n);primary=0;
 for(u32 i=0;i<n;++i){u32 p=order[i];req(p<n,"induced BWT coverage");out[i]=d[p?p-1:n-1];if(!p)primary=i;}
 if(context_order)*context_order=std::move(order);
 return out;
}

static u32* bwt_lf_scratch(u32 n){
 thread_local std::vector<u32> tl_lf;
 if(tl_lf.size()<n)tl_lf.resize(n);
 return tl_lf.data();
}
static Vec bwt_decode(const Vec&b,u32 primary,u8*dest=nullptr){
 u32 n=u32(b.size());req(n&&n<=CAP&&primary<n,"BWT primary");
 std::array<u32,256> count{},base{};for(u8 c:b)++count[c];
 for(unsigned i=1;i<256;++i)base[i]=base[i-1]+count[i-1];count=base;
 u32* lf=bwt_lf_scratch(n);for(u32 i=0;i<n;++i)lf[i]=(u32(b[i])<<24)|count[b[i]]++;
 Vec out;if(!dest){out.resize(n);dest=out.data();}u32 row=primary;
 for(u32 i=n;i>0;){--i;u32 x=lf[row];dest[i]=u8(x>>24);row=x&((1u<<24)-1);}
 return out;
}
#ifndef AS5_LF_BITS
#define AS5_LF_BITS 24
#endif
/* ASB1 header byte 5 can now hold the number of independent LF chains.
   Zero retains legacy format. Checkpoint rows follow primary row, covered
   by existing payload CRC. No threading or second LF table is required. */
#ifndef AS5_MIN_BLOCK
#define AS5_MIN_BLOCK (128*1024)
#endif
#ifndef AS5_LF_BITS
#define AS5_LF_BITS 22
#endif
static_assert(AS5_LF_BITS<=24&&AS5_LF_BITS>=20,"LF index width");
static constexpr unsigned CHECK_MIN=AS5_MIN_BLOCK;
#ifndef AS5_CHAINS
#define AS5_CHAINS 8
#endif
static void bwt_checkrows(const std::vector<u32>&order,u32 n,u32 primary,unsigned k,std::vector<u32>&rows){
 rows.clear();if(k<2||n<k||order.size()!=n)return;
 rows.assign(k,~u32(0));rows[0]=primary;u32 span=n/k;
 bool pow2=(span&(span-1))==0;
 for(u32 i=0;i<n;++i){
   const u32 p=order[i];if(!p)continue;const u32 step=n-p;
   if(step<span||step>=span*k)continue;
   if(pow2?(step&(span-1))==0:step%span==0)rows[step/span]=i;
 }
 for(u32 j:rows)req(j<n,"missing LF checkpoint");
}
static void bwt_append_checkrows(Vec&body,const std::vector<u32>&rows){
 if(rows.empty())return;Vec meta;for(size_t i=1;i<rows.size();++i)a32(meta,rows[i]);
 body.insert(body.begin()+4,meta.begin(),meta.end());
}
template<unsigned K>
static Vec bwt_decode_chains(const Vec&b,const std::vector<u32>&rows,u8*dest=nullptr,const std::array<u32,256>*precount=nullptr){
 const u32 n=u32(b.size()),span=n/K,mask=(1u<<AS5_LF_BITS)-1;
 req(n>=K&&n<=u32(1u<<AS5_LF_BITS)&&rows.size()==K,"BWT chain geometry");
 std::array<u32,256> count{},base{};
 if(precount){count=*precount;}
 else{
   const u8* bp=b.data();u32 i=0;
   for(;i+4<=n;i+=4){++count[bp[i]];++count[bp[i+1]];++count[bp[i+2]];++count[bp[i+3]];}
   for(;i<n;++i)++count[bp[i]];
 }
 for(unsigned i=1;i<256;++i)base[i]=base[i-1]+count[i-1];count=base;
 u32* lfw=bwt_lf_scratch(n);
 {
   const u8* bp=b.data();u32 i=0;
   for(;i+4<=n;i+=4){
     u8 c0=bp[i],c1=bp[i+1],c2=bp[i+2],c3=bp[i+3];
     lfw[i]=(u32(c0)<<AS5_LF_BITS)|count[c0]++;
     lfw[i+1]=(u32(c1)<<AS5_LF_BITS)|count[c1]++;
     lfw[i+2]=(u32(c2)<<AS5_LF_BITS)|count[c2]++;
     lfw[i+3]=(u32(c3)<<AS5_LF_BITS)|count[c3]++;
   }
   for(;i<n;++i){u8 c=bp[i];lfw[i]=(u32(c)<<AS5_LF_BITS)|count[c]++;}
 }
 std::array<u32,K>r{};std::array<u8*,K>wp{};Vec out;if(!dest){out.resize(n);dest=out.data();}
 for(unsigned j=0;j<K;++j){req(rows[j]<n,"BWT chain row");r[j]=rows[j];wp[j]=dest+(n-j*span);}
 const u32* lfp=lfw;
 for(unsigned j=0;j<K;++j){__builtin_prefetch(lfp+r[j],0,1);}
 for(u32 i=0;i<span;++i){
   #pragma unroll
   for(unsigned j=0;j<K;++j){
     u32 x=lfp[r[j]];
     *(--wp[j])=u8(x>>AS5_LF_BITS);
     u32 nxt=x&mask;
     r[j]=nxt;
     __builtin_prefetch(lfp+nxt,0,1);
   }
 }
 for(u32 i=span*K;i<n;++i){u32 x=lfp[r[K-1]];dest[n-1-i]=u8(x>>AS5_LF_BITS);r[K-1]=x&mask;}
 for(unsigned j=0;j<K;++j)req(r[j]==rows[(j+1)%K],"BWT checkpoint links");
 return out;
}
static Vec bwt_decode_checkpoint(const Vec&b,const std::vector<u32>&rows,u8*dest=nullptr,const std::array<u32,256>*precount=nullptr){
 switch(rows.size()){case 4:return bwt_decode_chains<4>(b,rows,dest,precount);case 8:return bwt_decode_chains<8>(b,rows,dest,precount);case 16:return bwt_decode_chains<16>(b,rows,dest,precount);default:throw std::runtime_error("BWT checkpoint count");}
}


// Pure MTF update: scalar small ranks, portable x64 SSE2 for large ranks.
// pos values < rank increase by one; other symbols unchanged.
static inline void as17_mtf(std::array<u8,256>&a,std::array<u8,256>&pos,unsigned rank,u8 c){
 if(!rank)return;
 #if defined(__SSE2__) || defined(_M_X64)
 if(rank>=40){
   const __m128i flip=_mm_set1_epi8(char(0x80)),key=_mm_set1_epi8(char(rank^128));
   for(unsigned j=0;j<256;j+=16){
     __m128i x=_mm_loadu_si128(reinterpret_cast<const __m128i*>(pos.data()+j));
     __m128i m=_mm_cmpgt_epi8(key,_mm_xor_si128(x,flip));
     _mm_storeu_si128(reinterpret_cast<__m128i*>(pos.data()+j),_mm_sub_epi8(x,m));
   }
   std::memmove(a.data()+1,a.data(),rank);a[0]=c;pos[c]=0;return;
 }
 #elif defined(__ARM_NEON) || defined(__aarch64__) || defined(_M_ARM64)
 if(rank>=40){
   const uint8x16_t key=vdupq_n_u8(u8(rank));
   for(unsigned j=0;j<256;j+=16){
     uint8x16_t x=vld1q_u8(pos.data()+j);
     uint8x16_t m=vcltq_u8(x,key);
     vst1q_u8(pos.data()+j,vsubq_u8(x,m));
   }
   std::memmove(a.data()+1,a.data(),rank);a[0]=c;pos[c]=0;return;
 }
 #endif
 for(unsigned i=rank;i>0;--i){a[i]=a[i-1];pos[a[i]]=u8(i);}a[0]=c;pos[c]=0;
}
static Vec mtf_encode(const Vec&b){
 std::array<u8,256>a{},pos{};for(unsigned i=0;i<256;++i)a[i]=pos[i]=u8(i);Vec ranks;ranks.reserve(b.size());
 for(u8 c:b){unsigned r=pos[c];ranks.push_back(u8(r));as17_mtf(a,pos,r,c);}
 return ranks;
}
static Vec mtf_decode(const Vec&ranks){
 std::array<u8,256>a{};for(unsigned i=0;i<256;++i)a[i]=u8(i);Vec b;b.reserve(ranks.size());
 for(u8 r:ranks){u8 c=a[r];b.push_back(c);if(r){std::memmove(a.data()+1,a.data(),r);a[0]=c;}}
 return b;
}
static Vec stream_pack(const Vec&data,unsigned effort){
 Vec out;a32(out,u32(data.size()));
 if(data.empty()){a32(out,0x80000000U);return out;}
 auto b=train(data.data(),data.size(),nullptr,effort);Vec enc=coded_literals(data.data(),data.size(),nullptr,b);
 bool raw=enc.size()>=data.size();auto&src=raw?data:enc;a32(out,u32(src.size())|(raw?0x80000000U:0));out.insert(out.end(),src.begin(),src.end());return out;
}
static Vec stream_unpack(Reader&r,size_t cap){
 unsigned n=r.get32(),size=r.get32();bool raw=size>>31;size&=0x7fffffffU;
 req(n<=cap&&size<=r.n-r.pos,"ASB stream bounds");const u8*p=r.p+r.pos;r.pos+=size;
 if(raw){req(size==n,"ASB raw stream");return Vec(p,p+size);}
 req(n>0,"ASB empty stream");LiteralDecoder dec(p,size);Vec d;d.reserve(n);u64 recent=0;
 for(unsigned i=0;i<n;++i){u8 c=dec.next(recent,i);d.push_back(c);recent=(recent<<8)|c;}dec.finish();return d;
}

// Compile local distribution breakpoints by minimum estimated description length.
// Partition the symbol stream on 4KiB boundaries. Encoder chooses model ranges,
// decoder simply reads the saved ranges and runs static rANS.
static Vec piece_pack(const Vec&v){
 const size_t stride=4096, chunks=(v.size()+stride-1)/stride;
 Vec out;a32(out,u32(v.size()));if(!chunks){a16(out,0);return out;}
 std::vector<Hist> hist(chunks);
 for(size_t i=0;i<v.size();++i)++hist[i/stride][v[i]];
 std::vector<double>dp(chunks+1,1e100);std::vector<u16>prev(chunks+1);dp[0]=0;
 for(size_t i=0;i<chunks;++i){
   Hist h{};
   for(size_t j=i;j<std::min(chunks,i+32);++j){
     for(unsigned s=0;s<256;++s)h[s]+=hist[j][s];
     size_t n=std::min(v.size(),(j+1)*stride)-i*stride;
     Model m=normalize(h);double cost=std::min<double>(n,cost_bits(h,m)/8+model_size(m)+16)+8;
     if(dp[i]+cost<dp[j+1]){dp[j+1]=dp[i]+cost;prev[j+1]=u16(i);}
   }
 }
 std::vector<size_t> ends;for(size_t j=chunks;j;){ends.push_back(j);j=prev[j];}std::reverse(ends.begin(),ends.end());
 a16(out,u16(ends.size()));size_t i=0;
 for(size_t j:ends){
   size_t a=i*stride,b=std::min(v.size(),j*stride);Vec part(v.begin()+a,v.begin()+b);
   Vec blob=stream_pack(part,0);out.insert(out.end(),blob.begin(),blob.end());i=j;
 }return out;
}
static Vec piece_unpack(Reader&r,size_t cap){
 u32 n=r.get32();unsigned count=r.get16();req(n<=cap&&count<=(u64(n)+4095)/4096&&((n==0)==(count==0)),"piece length");
 Vec out;out.reserve(n);
 for(unsigned i=0;i<count;++i){Vec part=stream_unpack(r,n-out.size());req(!part.empty(),"piece empty");out.insert(out.end(),part.begin(),part.end());}
 req(out.size()==n,"piece total");return out;
}


// Shared O0 model banks with compact frequency tables (ASB1 mode 6).
// Existing modes keep their original model formats.
static unsigned width16(unsigned x){unsigned k=0;while(x){++k;x>>=1;}return k;}
static Vec compact_model(const Model&m){
 Vec best=model_bytes(m);unsigned active=0,omit=0,max_other=0;
 for(unsigned i=0;i<256;++i)if(m.f[i]){++active;if(m.f[i]>m.f[omit])omit=i;}
 req(active>0,"empty compact model");
 for(unsigned i=0;i<256;++i)if(i!=omit&&m.f[i])max_other=std::max(max_other,unsigned(m.f[i]));
 unsigned width=width16(max_other?max_other-1:0);
 auto bits=[&](Vec&v,bool dense,unsigned k){u32 q=0;unsigned b=0;
   for(unsigned i=0;i<256;++i)if(i!=omit&&(dense||m.f[i])){
     unsigned x=dense?m.f[i]:m.f[i]-1;q|=x<<b;b+=k;
     while(b>=8){v.push_back(u8(q));q>>=8;b-=8;}
   }if(b)v.push_back(u8(q));
 };
 // Bitmap: compact varints, largest frequency implied.
 Vec bm(33,0);bm[0]=2;
 for(unsigned i=0;i<256;++i)if(m.f[i])bm[1+(i>>3)]|=u8(1<<(i&7));
 bm.push_back(u8(omit));for(unsigned i=0;i<256;++i)if(i!=omit&&m.f[i])var(bm,m.f[i]);
 if(bm.size()<best.size())best=std::move(bm);
 // Bitmap / explicit active list with fixed-width packed positive freqs.
 for(unsigned mode:{3u,4u,5u}){
   Vec v;v.push_back(u8(mode));
   if(mode==3){v.resize(33,0);for(unsigned i=0;i<256;++i)if(m.f[i])v[1+(i>>3)]|=u8(1<<(i&7));}
   else if(mode==4){a16(v,u16(active));for(unsigned i=0;i<256;++i)if(m.f[i])v.push_back(u8(i));}
   unsigned k=mode==5?width16(max_other):width;
   v.push_back(u8(omit));v.push_back(u8(k));bits(v,mode==5,k);
   if(v.size()<best.size())best=std::move(v);
 }return best;
}
static Model read_compact_model(Reader&r){
 unsigned mode=r.byte();if(mode<2){--r.pos;return read_model(r);}
 req(mode<=5,"bad compact model mode");
 std::array<bool,256>a{};if(mode==2||mode==3){
   for(unsigned j=0;j<32;++j){unsigned v=r.byte();for(unsigned i=0;i<8;++i)a[j*8+i]=(v>>i)&1;}
 }else if(mode==4){
   unsigned n=r.get16();req(n>=1&&n<=256,"compact active count");int prev=-1;for(unsigned i=0;i<n;++i){unsigned x=r.byte();req(int(x)>prev,"compact active order");prev=x;a[x]=true;}
 }else a.fill(true);
 unsigned omit=r.byte();req(a[omit],"invalid omitted freq");
 unsigned k=mode==2?0:r.byte();req(k<=12,"compact width");
 Model m;unsigned sum=0,bits=0;u32 q=0;
 for(unsigned i=0;i<256;++i)if(a[i]&&i!=omit){
   unsigned f;
   if(mode==2)f=r.var();else{
     while(bits<k){q|=u32(r.byte())<<bits;bits+=8;}
     f=q&((1u<<k)-1);q>>=k;bits-=k;if(mode!=5)++f;
   }
   req((mode==5||f>0)&&sum+f<TOT,"compact frequency sum");m.f[i]=u16(f);sum+=f;
 }
 req(q==0,"compact padding");m.f[omit]=u16(TOT-sum);m.finish(true);return m;
}
struct PieceCluster{Hist h;Model m;double bits;Vec meta;};
static constexpr size_t PIECE_STRIDE=4096;
static Vec shared_piece_pack(const Vec&v){
 req(v.size()<=CAP*5,"shared piece cap");
 const size_t chunks=(v.size()+PIECE_STRIDE-1)/PIECE_STRIDE;
 Vec out;a32(out,u32(v.size()));
 if(!chunks){a16(out,0);return out;}
 // IDs are 16-bit in wire so bounded 5MiB auxiliary streams can use >256 models.
 // Low cost on ordinary <=1MiB streams; use 1 byte if bank has <=256 entries.
 std::vector<Hist> hs(chunks);for(size_t i=0;i<v.size();++i)++hs[i/PIECE_STRIDE][v[i]];
 std::vector<PieceCluster> bank;std::vector<u16> ids;bank.reserve(chunks);ids.reserve(chunks);
 for(Hist& h:hs){
   Model m=normalize(h);double local=cost_bits(h,m);Vec meta=compact_model(m);
   // Find up to four closest support/distribution candidates by L1 distance
   // over normalized histograms. Exact merge MDL decides from these.
   std::array<std::pair<unsigned,unsigned>,4> nearest;
   nearest.fill({~0u,~0u});
   for(unsigned j=0;j<bank.size();++j){
     unsigned d=0;for(unsigned s=0;s<256;++s)d+=unsigned(std::abs(int(m.f[s])-int(bank[j].m.f[s])));
     std::pair<unsigned,unsigned> cand{d,j};if(cand<nearest.back()){nearest.back()=cand;std::sort(nearest.begin(),nearest.end());}
   }
   unsigned best=~0u;double best_gain=0;
   PieceCluster merged{};
   for(auto q:nearest)if(q.second!=~0u){
     auto&old=bank[q.second];Hist combined=old.h;for(unsigned s=0;s<256;++s)combined[s]+=h[s];
     Model mm=normalize(combined);double cb=cost_bits(combined,mm);auto cm=compact_model(mm);
     // Model sharing trades the entropy loss for table bytes saved.
     double gain=(old.bits+local-cb)+8.0*(double(old.meta.size())+double(meta.size())-double(cm.size()));
     if(gain>best_gain){best_gain=gain;best=q.second;merged={combined,std::move(mm),cb,std::move(cm)};}
   }
   if(best==~0u){ids.push_back(u16(bank.size()));bank.push_back({h,std::move(m),local,std::move(meta)});}
   else{ids.push_back(u16(best));bank[best]=std::move(merged);}
 }
 req(bank.size()<=65535,"shared model count");
 a16(out,u16(bank.size()));
 for(auto& c:bank)out.insert(out.end(),c.meta.begin(),c.meta.end());
 for(u16 id:ids){if(bank.size()<=256)out.push_back(u8(id));else a16(out,id);}
 std::array<u32,4>x{RANS_L,RANS_L,RANS_L,RANS_L};Vec rev;rev.reserve(v.size());
 for(size_t i=v.size();i>0;){--i;auto&m=bank[ids[i/PIECE_STRIDE]].m;unsigned s=v[i],f=m.f[s],c=m.start[s];u32&state=x[i&3];
   req(f,"shared zero freq");u32 lim=((RANS_L>>SCALE)<<8)*f;while(state>=lim){rev.push_back(u8(state));state>>=8;}
   u32 q=as14_div(state,f);state=(q<<SCALE)+(state-q*f)+c;
 }
 for(u32 state:x)a32(out,state);out.insert(out.end(),rev.rbegin(),rev.rend());
 if(out.size()>=v.size()+6){out.clear();a32(out,u32(v.size()));a16(out,0);out.insert(out.end(),v.begin(),v.end());}
 return out;
}
static Vec shared_piece_unpack(Reader&r,size_t cap){
 u32 n=r.get32();unsigned count=r.get16();req(n<=cap&&n<=CAP*5,"shared piece bounds");
 size_t chunks=(n+PIECE_STRIDE-1)/PIECE_STRIDE;
 if(!count){req(n<=r.n-r.pos,"shared raw truncated");Vec out(r.p+r.pos,r.p+r.pos+n);r.pos+=n;return out;}
 req(count<=chunks&&chunks<=(CAP*5+PIECE_STRIDE-1)/PIECE_STRIDE,"shared bank count");
 std::vector<Model> bank;bank.reserve(count);for(unsigned i=0;i<count;++i)bank.push_back(read_compact_model(r));
 std::vector<u16> ids;ids.reserve(chunks);
 for(size_t i=0;i<chunks;++i){unsigned id=count<=256?r.byte():r.get16();req(id<count,"shared model id");ids.push_back(u16(id));}
 std::array<u32,4>x{};for(auto&s:x){s=r.get32();req(s>=RANS_L&&s<(RANS_L<<8),"shared state");}
 Vec out(n);
 for(size_t i=0;i<n;++i){
   auto&m=bank[ids[i/PIECE_STRIDE]];u32&state=x[i&3];unsigned slot=state&MASK,s=m.sym[slot];
   req(m.f[s]>0&&slot>=m.start[s]&&slot<m.start[s]+m.f[s],"shared slot");
   state=u32(m.f[s])*(state>>SCALE)+slot-m.start[s];while(state<RANS_L)state=(state<<8)|r.byte();out[i]=u8(s);
 }
 for(auto state:x)req(state==RANS_L,"shared terminal");
 return out;
}
ASC_EXPORT int64_t shared_piece_encode(const u8*p,size_t n,u8*out,size_t cap){
 try{req(p&&out&&n<=CAP,"shared piece input");auto v=shared_piece_pack(Vec(p,p+n));req(v.size()<=cap,"shared piece output");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}
ASC_EXPORT int64_t shared_piece_decode(const u8*p,size_t n,u8*out,size_t cap){
 try{req(p&&out&&n<=CAP+6&&cap<=CAP,"shared piece input");Reader r{p,n};auto v=shared_piece_unpack(r,cap);req(r.pos==r.n&&v.size()<=cap,"shared piece output");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}




// Context-aligned partitions of the actual sorted cyclic rotation order.
// Segment model selection is encoder-only. Decode needs lengths and tables.
struct CtxSeg{u32 a,b;Hist h;double cost;};
struct ContextPlan {
 const Vec&v;const u8*d;u32 n;const std::vector<u32>&order;const std::vector<u32>*positions;
 size_t minlen;unsigned maxdepth;bool share;
 u8 symbol_at(size_t i,unsigned depth)const{
   u32 p=order[positions?(*positions)[i]:i]+depth;if(p>=n)p-=n;
   return d[p];
 }
 CtxSeg segment(u32 a,u32 b)const{
   Hist h{};for(u32 i=a;i<b;++i)++h[v[i]];
   return make(a,b,h);
 }
 CtxSeg make(u32 a,u32 b,const Hist&h)const{
   Model m=normalize(h);double bits=cost_bits(h,m);
   // Each leaf pays actual compact table bytes plus conservative segment
   // length/id overhead; encoder ultimately compares actual byte length.
   return {a,b,h,bits+8.0*(compact_model(m).size()+4)};
 }
 CtxSeg combine(const CtxSeg&a,const CtxSeg&b)const{
   Hist h=a.h;for(unsigned j=0;j<256;++j)h[j]+=b.h[j];return make(a.a,b.b,h);
 }
 void append(std::vector<CtxSeg>&out,CtxSeg s) const{
   while(!out.empty()){
     auto joined=combine(out.back(),s);
     if(joined.cost>=out.back().cost+s.cost)break;
     out.pop_back();s=std::move(joined);
   }out.push_back(std::move(s));
 }
 std::vector<CtxSeg> split(u32 a,u32 b,unsigned depth)const{
   auto whole=segment(a,b);
   if(depth>=maxdepth||b-a<2*minlen)return {std::move(whole)};
   std::vector<std::pair<u32,u32>> groups;
   for(u32 p=a;p<b;){
     u8 c=symbol_at(p,depth);u32 q=p+1;while(q<b&&symbol_at(q,depth)==c)++q;
     groups.emplace_back(p,q);p=q;
   }
   if(groups.size()==1)return split(a,b,depth+1);
   std::vector<CtxSeg> result;
   for(size_t j=0;j<groups.size();){
     auto [l,r]=groups[j];
     if(r-l>=minlen){
       auto sub=split(l,r,depth+1);for(auto&x:sub)append(result,std::move(x));++j;
     }else{
       ++j;while(j<groups.size()&&groups[j].second-groups[j].first<minlen&&r-l<minlen){r=groups[j].second;++j;}
       append(result,segment(l,r));
     }
   }
   double subtotal=0;for(auto&x:result)subtotal+=x.cost;
   if(subtotal>=whole.cost)return {std::move(whole)};
   return result;
 }
};
static Vec context_piece_pack(const Vec&v,const u8*d,u32 n,const std::vector<u32>&order,const std::vector<u32>*positions=nullptr,unsigned maxdepth=5,bool share=true,unsigned floor=128){
 req(v.size()<=CAP*5&&order.size()==n&&(!positions||positions->size()==v.size()),"context input");
 Vec out;a32(out,u32(v.size()));
 if(v.empty()){a16(out,0);return out;}
 const size_t minlen=std::max<size_t>(floor,(v.size()+8191)/8192);
 ContextPlan plan{v,d,n,order,positions,minlen,maxdepth,share};
 auto seg=plan.split(0,u32(v.size()),0);
 if(seg.size()>8192){seg.clear();seg.push_back(plan.segment(0,u32(v.size())));}
 std::vector<PieceCluster>bank;std::vector<u16>ids;
 bank.reserve(seg.size());ids.reserve(seg.size());
 for(auto& part:seg){
   auto&h=part.h;Model m=normalize(h);double local=cost_bits(h,m);Vec meta=compact_model(m);
   std::array<std::pair<unsigned,unsigned>,4> nearest;nearest.fill({~0u,~0u});
   if(share)for(unsigned j=0;j<bank.size();++j){
     unsigned diff=0;for(unsigned s=0;s<256;++s)diff+=unsigned(std::abs(int(m.f[s])-int(bank[j].m.f[s])));
     std::pair<unsigned,unsigned>cand{diff,j};if(cand<nearest.back()){nearest.back()=cand;std::sort(nearest.begin(),nearest.end());}
   }
   unsigned best=~0u;double best_gain=0;PieceCluster merged{};
   for(auto q:nearest)if(q.second!=~0u){
     auto&old=bank[q.second];Hist h2=old.h;for(unsigned s=0;s<256;++s)h2[s]+=h[s];
     Model mm=normalize(h2);double cb=cost_bits(h2,mm);auto cm=compact_model(mm);
     double gain=old.bits+local-cb+8.0*(double(old.meta.size())+double(meta.size())-double(cm.size()));
     if(gain>best_gain){best_gain=gain;best=q.second;merged={h2,std::move(mm),cb,std::move(cm)};}
   }
   if(best==~0u){ids.push_back(u16(bank.size()));bank.push_back({h,std::move(m),local,std::move(meta)});}
   else{ids.push_back(u16(best));bank[best]=std::move(merged);}
 }
 a16(out,u16(bank.size()));for(auto&c:bank)out.insert(out.end(),c.meta.begin(),c.meta.end());
 // Consecutive segments with the same final model require just one length.
 std::vector<std::pair<u32,u16>> spans;
 for(size_t j=0;j<seg.size();++j){u32 len=seg[j].b-seg[j].a;
   if(!spans.empty()&&spans.back().second==ids[j])spans.back().first+=len;else spans.push_back({len,ids[j]});
 }
 a16(out,u16(spans.size()));for(auto q:spans){var32(out,q.first);if(bank.size()>256)a16(out,q.second);else out.push_back(u8(q.second));}
 std::array<u32,4>x{RANS_L,RANS_L,RANS_L,RANS_L};Vec rev;rev.reserve(v.size());
 size_t j=seg.size()-1;
 for(size_t i=v.size();i;){--i;while(i<seg[j].a)--j;auto&m=bank[ids[j]].m;
   unsigned s=v[i],f=m.f[s],c=m.start[s];u32&state=x[i&3];req(f,"context zero frequency");
   u32 lim=((RANS_L>>SCALE)<<8)*f;while(state>=lim){rev.push_back(u8(state));state>>=8;}
   u32 q=as14_div(state,f);state=(q<<SCALE)+(state-q*f)+c;
 }
 for(auto s:x)a32(out,s);out.insert(out.end(),rev.rbegin(),rev.rend());
 if(out.size()>=v.size()+6){out.clear();a32(out,u32(v.size()));a16(out,0);out.insert(out.end(),v.begin(),v.end());}
 return out;
}
static Vec context_piece_unpack(Reader&r,size_t cap){
 u32 n=r.get32();unsigned count=r.get16();req(n<=cap&&n<=CAP*5,"context piece bounds");
 if(!count){req(n<=r.n-r.pos,"context raw truncated");Vec out(r.p+r.pos,r.p+r.pos+n);r.pos+=n;return out;}
 req(count<=8192&&count<=n,"context bank count");
 std::vector<Model>bank;bank.reserve(count);for(unsigned i=0;i<count;++i)bank.push_back(read_compact_model(r));
 unsigned segs=r.get16();req(segs>=1&&segs<=8192&&segs<=n,"context segments");
 std::vector<std::pair<u32,u16>>spans;spans.reserve(segs);u32 sum=0;
 for(unsigned i=0;i<segs;++i){
   u32 len=getvar32(r);unsigned id=count<=256?r.byte():r.get16();req(len>0&&len<=n-sum&&id<count,"context span");sum+=len;spans.push_back({sum,u16(id)});
 }
 req(sum==n,"context span sum");
 std::array<u32,4>x{};for(auto&s:x){s=r.get32();req(s>=RANS_L&&s<(RANS_L<<8),"context state");}
 Vec out(n);size_t j=0;
 for(size_t i=0;i<n;++i){
   if(i==spans[j].first)++j;
   auto&m=bank[spans[j].second];u32&state=x[i&3];unsigned slot=state&MASK,s=m.sym[slot];
   req(m.f[s]>0&&slot>=m.start[s]&&slot<m.start[s]+m.f[s],"context slot");
   state=u32(m.f[s])*(state>>SCALE)+slot-m.start[s];while(state<RANS_L)state=(state<<8)|r.byte();out[i]=u8(s);
 }
 for(auto s:x)req(s==RANS_L,"context terminal");return out;
}



static Vec force_context(const u8*d,size_t n,unsigned mode,unsigned floor,unsigned depth){
 req(n>=64&&n<=CAP&&mode>=7&&mode<=9&&floor>=16&&floor<=256&&depth<=8,"context probe input");
 u32 primary;bool unique=false;std::vector<u32>order,rows;Vec b=bwt_encode(d,u32(n),primary,&order,&unique);Vec body;a32(body,primary);
 auto append=[&](Vec v){body.insert(body.end(),v.begin(),v.end());};
 if(mode==7)append(context_piece_pack(b,d,u32(n),order,nullptr,depth,true,floor));
 else{
  Vec symbols,lens;std::vector<u32>sp,lp;
  if(mode==8){
    Vec ranks=mtf_encode(b);
    for(size_t i=0;i<ranks.size();){sp.push_back(u32(i));if(ranks[i])symbols.push_back(ranks[i++]);else{
       size_t j=i+1;while(j<ranks.size()&&!ranks[j])++j;symbols.push_back(0);size_t old=lens.size();var32(lens,u32(j-i));lp.insert(lp.end(),lens.size()-old,u32(i));i=j;}}
  }else for(size_t i=0;i<b.size();){
     size_t j=i+1;while(j<b.size()&&b[j]==b[i])++j;symbols.push_back(b[i]);sp.push_back(u32(i));size_t old=lens.size();var32(lens,u32(j-i-1));lp.insert(lp.end(),lens.size()-old,u32(i));i=j;
  }
  append(context_piece_pack(symbols,d,u32(n),order,&sp,depth,true,floor));
  append(context_piece_pack(lens,d,u32(n),order,&lp,depth,true,floor));
 }
 if(unique&&n>=CHECK_MIN&&body.size()+4*(AS5_CHAINS-1)<n){bwt_checkrows(order,u32(n),primary,AS5_CHAINS,rows);bwt_append_checkrows(body,rows);}
 Vec out={'A','S','B','1',u8(mode),u8(rows.size()),0,0};a32(out,u32(n));a32(out,u32(body.size()));a32(out,crc(d,n));a32(out,crc(body.data(),body.size()));out.insert(out.end(),body.begin(),body.end());return out;
}
ASC_EXPORT int64_t asb_context_probe(const u8*p,size_t n,u8*out,size_t cap,int mode,int floor,int depth){
 try{req(p&&out,"null");auto v=force_context(p,n,mode,floor,depth);req(v.size()<=cap,"probe buffer");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}
// Mode 10: one MTF rank + logarithmic length per BWT run.
// Separate context tables selected by description cost. Length suffixes are raw bits.
static unsigned rrclass(unsigned r){return r==0?0:r==1?1:r<=3?2:r<=7?3:r<=15?4:5;}
static unsigned rrlog(unsigned x){unsigned k=0;while(x>>=1)++k;return k;}
struct RRBits {
 Vec data;u32 q=0;unsigned b=0;
 void put(u32 x,unsigned k){q|=x<<b;b+=k;while(b>=8){data.push_back(u8(q));q>>=8;b-=8;}}
 void finish(){if(b)data.push_back(u8(q));}
};
struct RRReadBits {
 const u8*p;size_t n,pos=0;u32 q=0;unsigned b=0;
 u32 get(unsigned k){while(b<k){req(pos<n,"run suffix truncated");q|=u32(p[pos++])<<b;b+=8;}u32 v=q&((1u<<k)-1);q>>=k;b-=k;return v;}
 void finish(){req(pos==n&&q==0,"run suffix trailing");}
};
static constexpr unsigned RRCTX=6;
struct RRBank {
 std::vector<Model> m;std::array<u8,RRCTX> ids{};Vec meta;
};
static RRBank rrbank(const std::array<Hist,RRCTX>& h){
 Hist all{};for(auto& x:h)for(unsigned j=0;j<256;++j)all[j]+=x[j];
 RRBank bank;bank.m.push_back(normalize(all));bank.meta=compact_model(bank.m[0]);

 // deterministic greedily peel contexts; remaining contexts share one table
 Hist rem=all;std::vector<unsigned> chosen;
 for(unsigned c=0;c<RRCTX;++c){
  unsigned total=std::accumulate(h[c].begin(),h[c].end(),0u);if(total<64)continue;
  Hist rr=rem;for(unsigned j=0;j<256;++j)rr[j]-=h[c][j];
  if(!std::accumulate(rr.begin(),rr.end(),0u))continue;
  Model part=normalize(h[c]),rest=normalize(rr),prev=normalize(rem);
  double gain=cost_bits(rem,prev)+8*compact_model(prev).size()-cost_bits(rr,rest)-cost_bits(h[c],part)-8*(compact_model(rest).size()+compact_model(part).size());
  if(gain>8){chosen.push_back(c);rem=rr;}
 }
 bank.m.clear();bank.meta.clear();bank.m.push_back(normalize(rem));
 auto cm=compact_model(bank.m[0]);bank.meta.insert(bank.meta.end(),cm.begin(),cm.end());
 for(unsigned c:chosen){bank.ids[c]=u8(bank.m.size());bank.m.push_back(normalize(h[c]));cm=compact_model(bank.m.back());bank.meta.insert(bank.meta.end(),cm.begin(),cm.end());}
 Vec header{u8(bank.m.size())};header.insert(header.end(),bank.ids.begin(),bank.ids.end());header.insert(header.end(),bank.meta.begin(),bank.meta.end());bank.meta=std::move(header);return bank;
}
static void rrpush(Vec& rev,u32& state,const Model&m,unsigned s){
 unsigned f=m.f[s],c=m.start[s];req(f,"rr zero freq");u32 lim=((RANS_L>>SCALE)<<8)*f;
 while(state>=lim){rev.push_back(u8(state));state>>=8;}u32 q=as14_div(state,f);state=(q<<SCALE)+(state-q*f)+c;
}
static Vec rrpack(const Vec& ranks){
 Vec rs,ls,cs;rs.reserve(ranks.size()/2);ls.reserve(rs.capacity());cs.reserve(rs.capacity());
 std::array<Hist,RRCTX> rh{},lh{};RRBits suffix;
 unsigned ctx=0;
 for(size_t i=0;i<ranks.size();){
  unsigned r=ranks[i++];size_t j=i;while(i<ranks.size()&&!ranks[i])++i;
  unsigned run=u32(i-j+1),k=rrlog(run);
  rs.push_back(u8(r));ls.push_back(u8(k));cs.push_back(u8(ctx));
  ++rh[ctx][r];++lh[rrclass(r)][k];suffix.put(run-(1u<<k),k);ctx=rrclass(k);
 }
 suffix.finish();auto rb=rrbank(rh),lb=rrbank(lh);Vec rev;std::array<u32,4>x{RANS_L,RANS_L,RANS_L,RANS_L};
 for(size_t i=rs.size();i--;){unsigned r=rs[i],k=ls[i];rrpush(rev,x[(i*2+1)&3],lb.m[lb.ids[rrclass(r)]],k);rrpush(rev,x[(i*2)&3],rb.m[rb.ids[cs[i]]],r);}
 Vec out;a32(out,u32(rs.size()));a32(out,u32(suffix.data.size()));
 out.insert(out.end(),rb.meta.begin(),rb.meta.end());out.insert(out.end(),lb.meta.begin(),lb.meta.end());
 for(u32 s:x)a32(out,s);a32(out,u32(rev.size()));out.insert(out.end(),rev.rbegin(),rev.rend());out.insert(out.end(),suffix.data.begin(),suffix.data.end());return out;
}
struct RRDecodeBank{
 std::array<u8,RRCTX> ids{};std::vector<std::array<u32,TOT>> tables;
 explicit RRDecodeBank(Reader&r){
  unsigned count=r.byte();req(count>=1&&count<=RRCTX,"rr bank count");for(auto& id:ids){id=u8(r.byte());req(id<count,"rr bank id");}
  tables.resize(count);
  for(auto& t:tables){Model m=read_compact_model(r);
    for(unsigned slot=0;slot<TOT;++slot){unsigned s=m.sym[slot];t[slot]=((u32(m.f[s])-1)<<20)|((slot-m.start[s])<<8)|s;}
  }
 }
 unsigned get(Reader&r,u32&state,unsigned ctx)const{
   u32 v=tables[ids[ctx]][state&MASK];state=((v>>20)+1)*(state>>SCALE)+((v>>8)&MASK);
   while(state<RANS_L)state=(state<<8)|r.byte();return v&255;
 }
};
static Vec rrunpack(Reader&r,size_t n){
 unsigned count=r.get32(),suffix_n=r.get32();req(count&&count<=n&&suffix_n<=n*3,"rr sizes");
 RRDecodeBank rb(r),lb(r);std::array<u32,4>x{};for(auto& s:x){s=r.get32();req(s>=RANS_L&&s<(RANS_L<<8),"rr state");}
 unsigned enc_n=r.get32();req(enc_n<=r.n-r.pos&&suffix_n==r.n-r.pos-enc_n,"rr lengths");
 Reader enc{r.p+r.pos,enc_n};RRReadBits suffix{r.p+r.pos+enc_n,suffix_n};r.pos=r.n;
 Vec b;b.reserve(n);std::array<u8,256>a{};for(unsigned i=0;i<256;++i)a[i]=u8(i);
 unsigned ctx=0;
 for(size_t i=0;i<count;++i){
  unsigned rank=rb.get(enc,x[(2*i)&3],ctx),k=lb.get(enc,x[(2*i+1)&3],rrclass(rank));req(k<=24&&(!i||rank),"rr event");
  unsigned run=(1u<<k)+suffix.get(k);req(run<=n-b.size(),"rr run cap");
  u8 c=a[rank];if(rank){std::memmove(a.data()+1,a.data(),rank);a[0]=c;}
  b.insert(b.end(),run,c);ctx=rrclass(k);
 }
 req(b.size()==n&&enc.pos==enc.n,"rr terminal");for(u32 s:x)req(s==RANS_L,"rr state terminal");suffix.finish();return b;
}




// Fast standalone native selector: same ABI as asb_encode, raw fallback.
static Vec rrframe(const u8*d,size_t n,bool forced){
 req(n<=CAP,"rr cap");Vec body;unsigned mode=0;
 if(n>=64){u32 primary;Vec b=bwt_encode(d,u32(n),primary);Vec rr=rrpack(mtf_encode(b));
 if(forced||rr.size()+4<n){mode=10; a32(body,primary);body.insert(body.end(),rr.begin(),rr.end());}}
 if(!mode)body.assign(d,d+n);
 Vec out={'A','S','B','1',u8(mode),0,0,0};a32(out,u32(n));a32(out,u32(body.size()));a32(out,crc(d,n));a32(out,crc(body.data(),body.size()));out.insert(out.end(),body.begin(),body.end());return out;
}
ASC_EXPORT int64_t rr_probe(const u8*d,size_t n,u8*out,size_t cap){
 try{req(d&&out,"rr probe");auto v=rrframe(d,n,true);req(v.size()<=cap,"rr output");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}
ASC_EXPORT int64_t asb_rr_encode(const u8*d,size_t n,u8*out,size_t cap,int,int){
 try{req(d&&out,"rr encode");auto v=rrframe(d,n,false);req(v.size()<=cap,"rr output");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}
ASC_EXPORT int rr_selftest(unsigned n){
 try{req(n>=1&&n<=16u*1024*1024,"rr selftest cap");Vec ranks(n,0);ranks[0]=123;auto v=rrpack(ranks);Reader r{v.data(),v.size()};auto b=rrunpack(r,n);req(b.size()==n&&r.pos==r.n,"rr selftest size");for(u8 x:b)req(x==123,"rr selftest byte");return 1;}catch(...){return -1;}
}

#include <type_traits>
// Mode 11: adaptive binary arithmetic range coder for BWT MTF run events.
// Independent implementation of conventional interval coding; no external codec.
struct ARRangeOut{static constexpr bool dec=false;
 u64 low=0;u32 range=0xffffffffu;u8 pending=0;size_t pending_count=1;Vec data;
 void emit(){
   const u32 lo=u32(low);const unsigned carry=unsigned(low>>32);
   if(lo<0xff000000u||carry){
     data.push_back(u8(unsigned(pending)+carry));
     while(--pending_count)data.push_back(u8(255+carry));
     pending=u8(lo>>24);
   }
   ++pending_count;low=u32(lo<<8);
 }
 void bit(unsigned b,unsigned p){
   u32 split=(range>>12)*p;
   if(b){low+=split;range-=split;}else range=split;
   while(range<0x01000000u){range<<=8;emit();}
 }
 void finish(){for(unsigned i=0;i<5;++i)emit();}
};
struct ARRangeIn{static constexpr bool dec=true;
 Reader r;u32 code=0,range=0xffffffffu;
 ARRangeIn(const u8*p,size_t n):r{p,n}{req(r.byte()==0,"ar initial");for(unsigned i=0;i<4;++i)code=(code<<8)|r.byte();}
 unsigned bit(unsigned p){
   u32 split=(range>>12)*p;unsigned b=code>=split;
   if(b){code-=split;range-=split;}else range=split;
   while(range<0x01000000u){range<<=8;code=(code<<8)|r.byte();}return b;
 }
 void finish(){req(r.pos==r.n&&code==0,"ar terminal");}
};

// Binary rANS backend, same event order and exact same adaptive probability model.
struct ARAnsOut{
 static constexpr bool dec=false;std::vector<u16>bits;Vec data;
 void bit(unsigned b,unsigned p){bits.push_back(u16((p<<1)|b));}
 void finish(){Vec rev;std::array<u32,4>x{RANS_L,RANS_L,RANS_L,RANS_L};for(size_t i=bits.size();i--;){unsigned t=bits[i],p=t>>1,b=t&1,f=b?TOT-p:p,c=b?p:0;u32&s=x[i&3];u32 limit=((RANS_L>>SCALE)<<8)*f;
  while(s>=limit){rev.push_back(u8(s));s>>=8;}u32 q=as14_div(s,f);s=(q<<SCALE)+(s-q*f)+c;}
  for(u32 v:x)a32(data,v);data.insert(data.end(),rev.rbegin(),rev.rend());
 }
};
struct ARAnsIn{
 static constexpr bool dec=true;Reader r;std::array<u32,4>x{};size_t j=0;
 ARAnsIn(const u8*p,size_t n):r{p,n}{for(auto&s:x){s=r.get32();req(s>=RANS_L&&s<(RANS_L<<8),"ar ans state");}}
 unsigned bit(unsigned p){u32&s=x[j++&3];unsigned i=s&MASK,b=i>=p,f=b?TOT-p:p,c=b?p:0;s=f*(s>>SCALE)+i-c;while(s<RANS_L)s=(s<<8)|r.byte();return b;}
 void finish(){req(r.pos==r.n,"ar ans trailing");for(u32 s:x)req(s==RANS_L,"ar ans terminal");}
};
static unsigned arclass(unsigned x){return x==0?0:x==1?1:x<=3?2:x<=7?3:x<=15?4:5;}
static unsigned arlog(unsigned x){unsigned k=0;while(x>>=1)++k;return k;}
struct ARModels{
 unsigned cfg,rate;size_t events=0;
 // Each rank value uses unary exponent and binary suffix tree. Long run suffix
 // bits use a compact per-exponent/position bank rather than exponential tree.
 std::array<u16,264> gp{};std::vector<u16> rp;
 std::array<u16,25> gl{};std::vector<u16> lp;
 std::array<u16,25*25> gs{};std::vector<u16> sp;
 ARModels(unsigned c):cfg(c),rate(c==2?4:5),rp(264*(c?36:6),2048),lp(25*36,2048),sp(25*25*6,2048){
  gp.fill(2048);gl.fill(2048);gs.fill(2048);
 }
 static void upd(u16& p,unsigned b,unsigned shift){
  if(b)p=u16(p-((p-1+(1u<<shift)-1)>>shift));
  else p=u16(p+((4095-p+(1u<<shift)-1)>>shift));
 }
 template<class IO> unsigned process(IO&io,unsigned b,u16&g,u16&l){
  unsigned p=cfg?(unsigned(g)+3u*l+2)>>2:l;
  if constexpr(IO::dec)b=io.bit(p);else io.bit(b,p);
  if(cfg!=3||events<16384){upd(l,b,rate);if(cfg)upd(g,b,rate+1);}return b;
 }
 template<class IO> unsigned rank(IO& io,unsigned x,unsigned pc,unsigned lc){
   constexpr bool dec=IO::dec;unsigned k=dec?0:arlog(x+1);
   unsigned ctx=cfg?pc*6+lc:lc;
   for(unsigned j=0;j<8;++j){
    unsigned b=process(io,j<k,gp[j],rp[ctx*264+j]);if(!b){if constexpr(dec)k=j;break;}if constexpr(dec)k=j+1;
   }
   if(k==8)return 255;unsigned tree=1;
   for(unsigned j=k;j>0;--j){
     unsigned pos=8+(1u<<k)-1+tree-1;req(pos<264,"ar rank tree");
     unsigned b=process(io,((x+1)>>(j-1))&1,gp[pos],rp[ctx*264+pos]);tree=2*tree+b;
   }
   unsigned v=tree-1;req(v<=255,"ar rank value");return v;
 }
 template<class IO> unsigned run(IO&io,unsigned x,unsigned rc,unsigned lc){
  constexpr bool dec=IO::dec;unsigned k=dec?0:arlog(x),ctx=rc*6+lc;
  for(unsigned j=0;j<24;++j){
    unsigned b=process(io,j<k,gl[j],lp[ctx*25+j]);if(!b){if constexpr(dec)k=j;break;}if constexpr(dec)k=j+1;
  }
  if(k==24)return 1u<<24;u32 v=1;
  for(unsigned j=k;j;--j){
    unsigned pos=k*25+j-1;
    unsigned b=process(io,(x>>(j-1))&1,gs[pos],sp[rc*625+pos]);v=v*2+b;
  }
  req(v&&v<=(1u<<24),"ar run value");return v;
 }
};
static Vec arpack(const Vec&ranks,unsigned cfg){
 req(cfg<=3&&!ranks.empty(),"ar config");ARRangeOut rc;ARModels m(cfg);unsigned pc=0,lc=0;
 for(size_t i=0;i<ranks.size();){
  unsigned r=ranks[i++];size_t j=i;while(i<ranks.size()&&!ranks[i])++i;unsigned run=u32(i-j+1);
  m.rank(rc,r,pc,lc);m.run(rc,run,arclass(r),lc);pc=arclass(r);lc=arclass(arlog(run));++m.events;
 }
 rc.finish();Vec out{u8(cfg)};out.insert(out.end(),rc.data.begin(),rc.data.end());return out;
}
// Optional future-rank transform: scan BWT runs backward, seed decoder MTF
// order with final state; decoder knows current front symbol before rank.
static unsigned arsymbolclass(u8 c){return c==0?0:c<=31?1:c<=64?2:c<=90?3:c<=127?4:5;}
template<class Out> static Vec arfuturepack_backend(const Vec&b){
 req(!b.empty(),"ar future empty");std::array<u8,256>a{},pos{};for(unsigned i=0;i<256;++i)a[i]=pos[i]=u8(i);
 Vec ranks,symbols;std::vector<u32>lens;std::array<bool,256>seen{};unsigned used=0;
 for(size_t end=b.size();end;){
  size_t start=end-1;u8 c=b[start];while(start&&b[start-1]==c)--start;
  if(!seen[c]){seen[c]=true;++used;}
  unsigned r=pos[c];ranks.push_back(u8(r));symbols.push_back(c);lens.push_back(u32(end-start));
  as17_mtf(a,pos,r,c);end=start;
 }
 Out rc;ARModels m(4);unsigned lc=0;
 for(size_t i=ranks.size();i--;){unsigned r=ranks[i],run=lens[i],sc=arsymbolclass(symbols[i]);m.rank(rc,r,sc,lc);m.run(rc,run,sc,lc);lc=arclass(arlog(run));++m.events;}
 rc.finish();Vec out{4,u8(used-1)};out.insert(out.end(),a.begin(),a.begin()+used);out.insert(out.end(),rc.data.begin(),rc.data.end());return out;
}
template<class In> static Vec arfutureunpack_backend(Reader&r,size_t n){
 unsigned used=r.byte()+1;std::array<u8,256>a{};std::array<bool,256>seen{};
 for(unsigned i=0;i<used;++i){unsigned c=r.byte();req(!seen[c],"ar future alphabet");seen[c]=true;a[i]=u8(c);}
 unsigned j=used;for(unsigned i=0;i<256;++i)if(!seen[i])a[j++]=u8(i);
 In rc(r.p+r.pos,r.n-r.pos);r.pos=r.n;ARModels m(4);unsigned lc=0;Vec b;b.reserve(n);
 while(b.size()<n){
  u8 c=a[0];unsigned sc=arsymbolclass(c),rank=m.rank(rc,0,sc,lc),run=m.run(rc,1,sc,lc);
  req(run<=n-b.size()&&(b.empty()||b.back()!=c),"ar future run");
  b.insert(b.end(),run,c);if(rank){std::memmove(a.data(),a.data()+1,rank);a[rank]=c;}lc=arclass(arlog(run));++m.events;
 }
 rc.finish();for(unsigned i=0;i<256;++i)req(a[i]==i,"ar future terminal alphabet");return b;
}


static Vec arfuturepack(const Vec& b){return arfuturepack_backend<ARRangeOut>(b);}
static Vec arfutureunpack(Reader&r,size_t n){return arfutureunpack_backend<ARRangeIn>(r,n);}
static Vec arans_unpack(Reader&r,size_t n){req(r.byte()==4,"ar ans cfg");return arfutureunpack_backend<ARAnsIn>(r,n);}
static Vec arans_frame(const u8*d,size_t n,bool forced){
 req(n<=CAP,"ar ans size");Vec body;std::vector<u32>rows;unsigned mode=0;
 if(n>=64){u32 primary;bool unique=false;std::vector<u32>order;Vec b=bwt_encode(d,u32(n),primary,n>=CHECK_MIN?&order:nullptr,&unique);
  Vec enc=arfuturepack_backend<ARAnsOut>(b);
  if(forced||enc.size()+4<n){mode=15;a32(body,primary);body.insert(body.end(),enc.begin(),enc.end());
   if(unique&&n>=CHECK_MIN&&body.size()+4*(AS5_CHAINS-1)<n){bwt_checkrows(order,u32(n),primary,AS5_CHAINS,rows);bwt_append_checkrows(body,rows);}}
 }
 if(!mode)body.assign(d,d+n);Vec out={'A','S','B','1',u8(mode),u8(rows.size()),0,0};a32(out,u32(n));a32(out,u32(body.size()));a32(out,crc(d,n));a32(out,crc(body.data(),body.size()));out.insert(out.end(),body.begin(),body.end());return out;
}
ASC_EXPORT int64_t arans_probe(const u8*d,size_t n,u8*out,size_t cap){try{req(d&&out,"ar ans ptr");auto v=arans_frame(d,n,true);req(v.size()<=cap,"ar ans cap");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}}
static Vec arunpack(Reader&r,size_t n){
 unsigned cfg=r.byte();req(cfg<=4&&n>0&&n<=CAP,"ar config");if(cfg==4)return arfutureunpack(r,n);ARRangeIn rc(r.p+r.pos,r.n-r.pos);r.pos=r.n;ARModels m(cfg);
 Vec b;b.reserve(n);std::array<u8,256>a{};for(unsigned i=0;i<256;++i)a[i]=u8(i);unsigned pc=0,lc=0;
 while(b.size()<n){
  unsigned rank=m.rank(rc,0,pc,lc),run=m.run(rc,1,arclass(rank),lc);req((b.empty()||rank)&&run<=n-b.size(),"ar run cap");
  u8 c=a[rank];if(rank){std::memmove(a.data()+1,a.data(),rank);a[0]=c;}b.insert(b.end(),run,c);pc=arclass(rank);lc=arclass(arlog(run));++m.events;
 }
 rc.finish();return b;
}





static Vec arframe(const u8*d,size_t n,unsigned cfg,bool forced){
 req(n<=CAP&&cfg<=4,"ar frame args");Vec body;std::vector<u32>rows;unsigned mode=0;
 if(n>=64){
  u32 primary;bool unique=false;std::vector<u32>order;Vec b=bwt_encode(d,u32(n),primary,n>=CHECK_MIN?&order:nullptr,&unique);
  Vec enc=cfg==4?arfuturepack(b):arpack(mtf_encode(b),cfg);
  if(forced||enc.size()+4<n){mode=11;a32(body,primary);body.insert(body.end(),enc.begin(),enc.end());
   if(unique&&n>=CHECK_MIN&&body.size()+4*(AS5_CHAINS-1)<n){bwt_checkrows(order,u32(n),primary,AS5_CHAINS,rows);bwt_append_checkrows(body,rows);}
  }
 }
 if(!mode)body.assign(d,d+n);
 Vec out={'A','S','B','1',u8(mode),u8(rows.size()),0,0};a32(out,u32(n));a32(out,u32(body.size()));a32(out,crc(d,n));a32(out,crc(body.data(),body.size()));out.insert(out.end(),body.begin(),body.end());return out;
}
ASC_EXPORT int64_t ar_probe(const u8*d,size_t n,u8*out,size_t cap,int cfg){
 try{req(d&&out,"ar probe");Vec v=arframe(d,n,cfg,true);req(v.size()<=cap,"ar output");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}
ASC_EXPORT int64_t asb_ar_encode(const u8*d,size_t n,u8*out,size_t cap,int cfg,int){
 try{req(d&&out,"ar encode");Vec v=arframe(d,n,cfg,false);req(v.size()<=cap,"ar output");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}
ASC_EXPORT int ar_selftest(unsigned n,unsigned cfg){
 try{req(n>=1&&n<=CAP,"ar selftest");Vec ranks(n,0);ranks[0]=255;Vec v=cfg==4?arfuturepack(Vec(n,255)):arpack(ranks,cfg);Reader r{v.data(),v.size()};Vec b=arunpack(r,n);req(b.size()==n,"ar selftest size");for(u8 x:b)req(x==255,"ar selftest byte");return 1;}catch(...){return -1;}
}

/* ASB mode 12: independent static run-event rANS with learned context
   separation. Exact short run lengths instead of raw uniform suffix bits;
   high rank optional token split; per-symbol previous run class. */
static unsigned r12_lclass(unsigned n){return n==1?0:n==2?1:n<=4?2:n<=8?3:n<=16?4:5;}
struct R12Config{
 unsigned variant,rankctx,lenctx,limit;bool split_rank,reverse;
 explicit R12Config(unsigned v):variant(v),rankctx(v==4?216:v==5?49:v==6?147:v==7?256:36),lenctx(v==0?36:v==3||v==6?252:42),limit(v==3||v==6?32:16),split_rank(v==2),reverse(v>=5){req(v<=7,"r12 variant");}
 unsigned rc(unsigned r,unsigned l,unsigned rr,unsigned c=0,unsigned sr=0,unsigned sl=0)const{
   if(variant==5)return sr*7+sl;
   if(variant==6)return (sr*7+sl)*3+(r<2?0:r<4?1:2);
   if(variant==7)return c;
   return (variant==4?rr*36:0)+r*6+l;
 }
 unsigned lc(unsigned rank,unsigned prior,unsigned last)const{
   unsigned r=rrclass(rank);
   return variant==0?r*6+prior:(variant==3||variant==6)?r*42+last*6+prior:r*7+last;
 }
};
struct R12Bank{std::vector<Model> model;std::vector<u8> ids;Vec header;};
static R12Bank r12_bank(const std::vector<Hist>& hs){
 Hist rem{};for(const auto& h:hs)for(unsigned j=0;j<256;++j)rem[j]+=h[j];
 unsigned total=std::accumulate(rem.begin(),rem.end(),0u);req(total,"r12 empty bank");
 R12Bank b;b.ids.resize(hs.size());std::vector<unsigned> chosen;
 Model pooled=normalize(rem);double poolcost=cost_bits(rem,pooled)+8*compact_model(pooled).size();
 // Greedily allocate a private table only when the saved bits exceed its
 // exact serialized table and one-byte context ID. Others share one model.
 for(unsigned i=0;i<hs.size();++i){
   const auto& h=hs[i];unsigned n=std::accumulate(h.begin(),h.end(),0u);
   if(n<48||n>=total||chosen.size()>=254)continue;
   Model m=normalize(h);double privatecost=cost_bits(h,m)+8*(compact_model(m).size()+1);
   if(cost_bits(h,pooled)<=privatecost+16)continue;
   Hist left=rem;for(unsigned j=0;j<256;++j)left[j]-=h[j];
   Model next=normalize(left);double nextcost=cost_bits(left,next)+8*compact_model(next).size();
   if(poolcost-nextcost-privatecost>16){chosen.push_back(i);rem=left;total-=n;pooled=std::move(next);poolcost=nextcost;}
 }
 b.model.push_back(std::move(pooled));for(unsigned i:chosen){b.ids[i]=u8(b.model.size());b.model.push_back(normalize(hs[i]));}
 req(b.model.size()<=255,"r12 bank cap");b.header.push_back(u8(b.model.size()));
 for(unsigned i:chosen)b.header.push_back(u8(i));
 for(auto&m:b.model){Vec v=compact_model(m);b.header.insert(b.header.end(),v.begin(),v.end());}
 return b;
}
struct R12Decoder{
 std::vector<u8>ids;std::vector<std::array<u32,TOT>>tab;
 R12Decoder(Reader&r,unsigned contexts):ids(contexts){
  unsigned count=r.byte();req(count&&count<=contexts+1&&count<=255,"r12 model count");
  unsigned prev=0;
  for(unsigned i=1;i<count;++i){unsigned j=r.byte();req(j<contexts&&(i==1||j>prev),"r12 model id");ids[j]=u8(i);prev=j;}
  tab.resize(count);for(auto&t:tab){Model m=read_compact_model(r);for(unsigned q=0;q<TOT;++q){unsigned s=m.sym[q];t[q]=((u32(m.f[s])-1)<<20)|((q-m.start[s])<<8)|s;}}
 }
 inline unsigned get(Reader&r,u32&state,unsigned ctx)const{
   u32 v=tab[ids[ctx]][state&MASK];state=((v>>20)+1)*(state>>SCALE)+((v>>8)&MASK);
   if(__builtin_expect(state<RANS_L,0)){
     if(__builtin_expect(r.pos+2<=r.n,1)){
       state=(state<<8)|r.p[r.pos++];
       if(state<RANS_L)state=(state<<8)|r.p[r.pos++];
     }else{
       while(state<RANS_L)state=(state<<8)|r.byte();
     }
   }
   return v&255;
 }
};
struct R12Event{u8 r,l,rc,lc;};
static unsigned r12_rank_token(unsigned rank,bool split,RRBits&suffix){
 if(!split||rank<16)return rank;
 unsigned k=rrlog(rank);suffix.put(rank-(1u<<k),k);return 16+k-4;
}
static unsigned r12_get_rank(unsigned token,bool split,RRReadBits&suffix){
 if(!split||token<16)return token;
 req(token<=19,"r12 rank token");unsigned k=token-12;return (1u<<k)+suffix.get(k);
}
static unsigned r12_len_token(unsigned run,unsigned limit,RRBits&suffix){
 if(run<=limit)return run-1;
 unsigned k=rrlog(run),lo=rrlog(limit);suffix.put(run-(1u<<k),k);return limit+k-lo;
}
static unsigned r12_get_len(unsigned token,unsigned limit,RRReadBits&suffix){
 if(token<limit)return token+1;
 unsigned k=token-limit+rrlog(limit);req(k<=24,"r12 length token");unsigned len=(1u<<k)+suffix.get(k);req(len>limit,"r12 noncanonical length");return len;
}
static Vec r12_pack(const Vec& b,unsigned variant){
 req(!b.empty()&&b.size()<=CAP,"r12 size");R12Config cfg(variant);
 std::vector<Hist> rh(cfg.rankctx),lh(cfg.lenctx);std::vector<R12Event>ev;ev.reserve(b.size()/2);
 std::array<u8,256>a{},pos{},last{},last_rank{};last.fill(6);last_rank.fill(6);for(unsigned i=0;i<256;++i)a[i]=pos[i]=u8(i);
 Vec rev_rank,initial;
 if(cfg.reverse){
   Vec runs;for(size_t i=0;i<b.size();){u8 c=b[i];runs.push_back(c);do{++i;}while(i<b.size()&&b[i]==c);}
   rev_rank.resize(runs.size());std::array<bool,256>seen{};unsigned active=0;
   for(size_t i=runs.size();i--;){
     u8 c=runs[i];if(!seen[c]){seen[c]=true;++active;}unsigned rank=pos[c];rev_rank[i]=u8(rank);
     as17_mtf(a,pos,rank,c);
   }
   initial.assign(a.begin(),a.begin()+active);for(unsigned i=0;i<256;++i)a[i]=pos[i]=u8(i);
 }
 RRBits suffix;unsigned pr=0,pl=0,ppr=0;
 for(size_t i=0;i<b.size();){
   u8 c=b[i];size_t j=i+1;while(j<b.size()&&b[j]==c)++j;u32 len=u32(j-i);i=j;
   unsigned rank;
   if(cfg.reverse)rank=rev_rank[ev.size()];
   else{rank=pos[c];as17_mtf(a,pos,rank,c);}
   unsigned rc=cfg.rc(pr,pl,ppr,c,last_rank[c],last[c]),lc=cfg.lc(rank,pl,last[c]);
   unsigned rt=r12_rank_token(rank,cfg.split_rank,suffix),lt=r12_len_token(len,cfg.limit,suffix);
   ev.push_back({u8(rt),u8(lt),u8(rc),u8(lc)});++rh[rc][rt];++lh[lc][lt];
   ppr=pr;pr=rrclass(rank);pl=r12_lclass(len);last[c]=u8(pl);last_rank[c]=u8(pr);
 }
 suffix.finish();auto rb=r12_bank(rh),lb=r12_bank(lh);Vec rev;std::array<u32,4>x{RANS_L,RANS_L,RANS_L,RANS_L};
 for(size_t i=ev.size();i--;){auto e=ev[i];rrpush(rev,x[(2*i+1)&3],lb.model[lb.ids[e.lc]],e.l);rrpush(rev,x[(2*i)&3],rb.model[rb.ids[e.rc]],e.r);}
 Vec out{u8(variant)};if(cfg.reverse){a16(out,u16(initial.size()));out.insert(out.end(),initial.begin(),initial.end());}a32(out,u32(ev.size()));a32(out,u32(suffix.data.size()));out.insert(out.end(),rb.header.begin(),rb.header.end());out.insert(out.end(),lb.header.begin(),lb.header.end());
 for(u32 s:x)a32(out,s);a32(out,u32(rev.size()));out.insert(out.end(),rev.rbegin(),rev.rend());out.insert(out.end(),suffix.data.begin(),suffix.data.end());return out;
}
template<bool REV>
static Vec r12_unpack_core(const R12Config&cfg,std::array<u8,256>&a,unsigned count,const R12Decoder&rb,const R12Decoder&lb,std::array<u32,4>&x,Reader&enc,RRReadBits&suffix,size_t n,std::array<u32,256>*hist=nullptr){
 std::array<u8,256>last{},last_rank{};last.fill(6);last_rank.fill(6);
 Vec b(n);u8*dst=b.data();size_t written=0;
 unsigned pr=0,pl=0,ppr=0;
 for(size_t i=0;i<count;++i){
   u8 c=REV?a[0]:0;
   unsigned rt=rb.get(enc,x[(2*i)&3],cfg.rc(pr,pl,ppr,c,last_rank[c],last[c]));
   unsigned rank=r12_get_rank(rt,cfg.split_rank,suffix);
   req(rank<256&&(REV?(i+1==count||rank):(!i||rank)),"r12 rank");
   if constexpr(REV){
     if(rank==1){a[0]=a[1];a[1]=c;}
     else if(rank<=7&&rank){
       u64 v;std::memcpy(&v,a.data(),8);
       u64 low=(1ULL<<(rank*8))-1ULL;
       u64 out=((v>>8)&low)|(u64(c)<<(rank*8))|(v&((~low)<<8));
       std::memcpy(a.data(),&out,8);
     }else if(rank<=15&&rank){
       u64 lo,hi;std::memcpy(&lo,a.data(),8);std::memcpy(&hi,a.data()+8,8);
       u64 new_lo=(lo>>8)|((hi&0xFFULL)<<56);
       unsigned r2=rank-8;
       u64 low=(r2?((1ULL<<(r2*8))-1ULL):0ULL);
       u64 new_hi=((hi>>8)&low)|(u64(c)<<(r2*8))|(hi&((~low)<<8));
       std::memcpy(a.data(),&new_lo,8);std::memcpy(a.data()+8,&new_hi,8);
     }else if(rank){std::memmove(a.data(),a.data()+1,rank);a[rank]=c;}
   }else{
     c=a[rank];
     if(rank==1){a[1]=a[0];a[0]=c;}
     else if(rank<=7&&rank){
       u64 v;std::memcpy(&v,a.data(),8);
       u64 low=(1ULL<<(rank*8))-1ULL;
       u64 out=u64(c)|((v&low)<<8)|(v&((~low)<<8));
       std::memcpy(a.data(),&out,8);
     }else if(rank<=15&&rank){
       u64 lo,hi;std::memcpy(&lo,a.data(),8);std::memcpy(&hi,a.data()+8,8);
       u64 new_lo=u64(c)|(lo<<8);
       unsigned r2=rank-8;
       u64 low=(r2?((1ULL<<(r2*8))-1ULL):0ULL);
       u64 new_hi=(lo>>56)|((hi&low)<<8)|(hi&((~low)<<8));
       std::memcpy(a.data(),&new_lo,8);std::memcpy(a.data()+8,&new_hi,8);
     }else if(rank){std::memmove(a.data()+1,a.data(),rank);a[0]=c;}
   }
   unsigned lt=lb.get(enc,x[(2*i+1)&3],cfg.lc(rank,pl,last[c]));
   unsigned len=r12_get_len(lt,cfg.limit,suffix);
   req(len<=n-written,"r12 run cap");
   if(hist)(*hist)[c]+=len;
   if(len==1){dst[written++]=c;}
   else if(len<=8&&written+8<=n){u64 rep=u64(c)*0x0101010101010101ULL;std::memcpy(dst+written,&rep,8);written+=len;}
   else if(len<=8){for(unsigned k=0;k<len;++k)dst[written+k]=c;written+=len;}
   else{std::memset(dst+written,c,len);written+=len;}
   ppr=pr;pr=rrclass(rank);pl=r12_lclass(len);last[c]=u8(pl);last_rank[c]=u8(pr);
 }
 if constexpr(REV)for(unsigned i=0;i<256;++i)req(a[i]==i,"r12 reverse alphabet terminal");
 req(written==n&&enc.pos==enc.n,"r12 terminal");for(u32 s:x)req(s==RANS_L,"r12 state terminal");suffix.finish();return b;
}
static constexpr std::array<u8,256> make_rr_class(){
 std::array<u8,256> t{};
 for(unsigned r=0;r<256;++r)t[r]=u8(r==0?0:r==1?1:r<=3?2:r<=7?3:r<=15?4:5);
 return t;
}
static constexpr auto R12_RR_LUT=make_rr_class();
static inline unsigned r12_lclass_fast(unsigned n){
 return n<=16?(n==1?0:n==2?1:n<=4?2:n<=8?3:4):5;
}
static Vec r12_unpack_v5(std::array<u8,256>&a,unsigned count,const R12Decoder&rb,const R12Decoder&lb,std::array<u32,4>&x,Reader&enc,RRReadBits&suffix,size_t n,std::array<u32,256>*hist){
 std::array<u8,256>last{},last_rank{};last.fill(6);last_rank.fill(6);
 Vec b(n);u8*dst=b.data();size_t written=0;
 const u8*ep=enc.p+enc.pos;const u8*const eend=enc.p+enc.n;
 const u8*sp=suffix.p+suffix.pos;const u8*const send=suffix.p+suffix.n;
 u32 sq=suffix.q;unsigned sb=suffix.b;
 u32 x0=x[0],x1=x[1],x2=x[2],x3=x[3];
 const u8*const r_ids=rb.ids.data();
 const u8*const l_ids=lb.ids.data();
 const auto*const r_tab=rb.tab.data();
 const auto*const l_tab=lb.tab.data();
 auto get_r=[&](u32&st,unsigned ctx)->unsigned{
   u32 v=r_tab[r_ids[ctx]][st&MASK];
   st=((v>>20)+1)*(st>>SCALE)+((v>>8)&MASK);
   if(__builtin_expect(st<RANS_L,0)){
     if(__builtin_expect(ep+2<=eend,1)){
       st=(st<<8)|*ep++;
       if(st<RANS_L)st=(st<<8)|*ep++;
     }else{
       while(st<RANS_L){req(ep<eend,"truncated stream");st=(st<<8)|*ep++;}
     }
   }
   return v&255;
 };
 auto get_l=[&](u32&st,unsigned ctx)->unsigned{
   u32 v=l_tab[l_ids[ctx]][st&MASK];
   st=((v>>20)+1)*(st>>SCALE)+((v>>8)&MASK);
   if(__builtin_expect(st<RANS_L,0)){
     if(__builtin_expect(ep+2<=eend,1)){
       st=(st<<8)|*ep++;
       if(st<RANS_L)st=(st<<8)|*ep++;
     }else{
       while(st<RANS_L){req(ep<eend,"truncated stream");st=(st<<8)|*ep++;}
     }
   }
   return v&255;
 };
 auto get_suf=[&](unsigned k)->unsigned{
   while(sb<k){req(sp<send,"run suffix truncated");sq|=u32(*sp++)<<sb;sb+=8;}
   u32 v=sq&((1u<<k)-1);sq>>=k;sb-=k;return v;
 };
 auto step=[&](size_t idx,u32&rx,u32&lx){
   const u8 c=a[0];
   const unsigned lc_prev=last[c];
   const unsigned rank=get_r(rx,unsigned(last_rank[c])*7u+lc_prev);
   if(__builtin_expect(rank==0,0)){req(idx+1==count,"r12 rank");}
   else if(rank==1){a[0]=a[1];a[1]=c;}
   else if(rank<=7){
     u64 v;std::memcpy(&v,a.data(),8);
     u64 low=(1ULL<<(rank*8))-1ULL;
     u64 out=((v>>8)&low)|(u64(c)<<(rank*8))|(v&((~low)<<8));
     std::memcpy(a.data(),&out,8);
   }else if(rank<=15){
     u64 lo,hi;std::memcpy(&lo,a.data(),8);std::memcpy(&hi,a.data()+8,8);
     u64 new_lo=(lo>>8)|((hi&0xFFULL)<<56);
     unsigned r2=rank-8;
     u64 low=(r2?((1ULL<<(r2*8))-1ULL):0ULL);
     u64 new_hi=((hi>>8)&low)|(u64(c)<<(r2*8))|(hi&((~low)<<8));
     std::memcpy(a.data(),&new_lo,8);std::memcpy(a.data()+8,&new_hi,8);
   }else{std::memmove(a.data(),a.data()+1,rank);a[rank]=c;}
   const unsigned rcls=R12_RR_LUT[rank];
   const unsigned lt=get_l(lx,rcls*7u+lc_prev);
   unsigned len;
   if(__builtin_expect(lt<16,1)){len=lt+1;}
   else{unsigned k=lt-12;req(k<=24,"r12 length token");len=(1u<<k)+get_suf(k);req(len>16,"r12 noncanonical length");}
   req(len<=n-written,"r12 run cap");
   if(hist)(*hist)[c]+=len;
   if(len==1){dst[written++]=c;}
   else if(len<=8&&written+8<=n){u64 rep=u64(c)*0x0101010101010101ULL;std::memcpy(dst+written,&rep,8);written+=len;}
   else if(len<=8){for(unsigned k=0;k<len;++k)dst[written+k]=c;written+=len;}
   else{std::memset(dst+written,c,len);written+=len;}
   last[c]=u8(r12_lclass_fast(len));
   last_rank[c]=u8(rcls);
 };
 size_t i=0;
 for(;i+2<=count;i+=2){
   step(i,x0,x1);
   step(i+1,x2,x3);
 }
 if(i<count){step(i,x0,x1);}
 enc.pos=size_t(ep-enc.p);
 suffix.pos=size_t(sp-suffix.p);suffix.q=sq;suffix.b=sb;
 x[0]=x0;x[1]=x1;x[2]=x2;x[3]=x3;
 for(unsigned k=0;k<256;++k)req(a[k]==k,"r12 reverse alphabet terminal");
 req(written==n&&enc.pos==enc.n,"r12 terminal");for(u32 s:x)req(s==RANS_L,"r12 state terminal");suffix.finish();return b;
}
static Vec r12_unpack(Reader&r,size_t n,std::array<u32,256>*hist=nullptr){
 R12Config cfg(r.byte());std::array<u8,256>a{};
 if(cfg.reverse){unsigned active=r.get16();req(active&&active<=256,"r12 reverse alphabet");std::array<bool,256>seen{};for(unsigned i=0;i<active;++i){unsigned c=r.byte();req(!seen[c],"r12 alphabet duplicate");a[i]=u8(c);seen[c]=true;}unsigned k=active;for(unsigned i=0;i<256;++i)if(!seen[i])a[k++]=u8(i);}
 else for(unsigned i=0;i<256;++i)a[i]=u8(i);
 unsigned count=r.get32(),suf=r.get32();req(count&&count<=n&&suf<=3*n,"r12 sizes");
 R12Decoder rb(r,cfg.rankctx),lb(r,cfg.lenctx);std::array<u32,4>x{};for(auto& s:x){s=r.get32();req(s>=RANS_L&&s<(RANS_L<<8),"r12 state");}
 unsigned enc_n=r.get32();req(enc_n<=r.n-r.pos&&suf==r.n-r.pos-enc_n,"r12 lengths");
 Reader enc{r.p+r.pos,enc_n};RRReadBits suffix{r.p+r.pos+enc_n,suf};r.pos=r.n;
 if(cfg.variant==5)return r12_unpack_v5(a,count,rb,lb,x,enc,suffix,n,hist);
 return cfg.reverse?r12_unpack_core<true>(cfg,a,count,rb,lb,x,enc,suffix,n,hist):r12_unpack_core<false>(cfg,a,count,rb,lb,x,enc,suffix,n,hist);
}
static Vec r12_frame(const u8*d,size_t n,unsigned variant,bool forced){
 req(n<=CAP,"r12 cap");Vec body;unsigned mode=0;std::vector<u32>rows;
 if(n>=64){
   u32 primary;bool unique=false;std::vector<u32>order;
   Vec b=bwt_encode(d,u32(n),primary,n>=CHECK_MIN?&order:nullptr,&unique);Vec v=r12_pack(b,variant);
   if(forced||v.size()+4<n){mode=12;a32(body,primary);body.insert(body.end(),v.begin(),v.end());
    const unsigned r12_chains=n>=(256u<<10)?16u:AS5_CHAINS;
    if(unique&&n>=CHECK_MIN&&body.size()+4*(r12_chains-1)<n){bwt_checkrows(order,u32(n),primary,r12_chains,rows);bwt_append_checkrows(body,rows);}
   }
 }
 if(!mode)body.assign(d,d+n);
 Vec out={'A','S','B','1',u8(mode),u8(rows.size()),0,0};a32(out,u32(n));a32(out,u32(body.size()));a32(out,crc(d,n));a32(out,crc(body.data(),body.size()));out.insert(out.end(),body.begin(),body.end());return out;
}
ASC_EXPORT int64_t r12_probe(const u8*d,size_t n,u8*out,size_t cap,int variant,int forced){
 try{req(d&&out,"r12 args");Vec f=r12_frame(d,n,unsigned(variant),forced!=0);req(f.size()<=cap,"r12 output");std::memcpy(out,f.data(),f.size());return f.size();}catch(...){return -1;}
}

/* Future-position run predictor; own adaptive binary probability model.
   Two backends consume IDENTICAL forward model probabilities and decisions.
   rANS encodes the recorded forward probability trace backwards. */
namespace mat6 {
static unsigned lg(u32 v){
 #if defined(__GNUC__) || defined(__clang__)
 return 31u-unsigned(__builtin_clz(v|1u));
 #else
 unsigned k=0;while(v>>=1)++k;return k;
 #endif
}
static unsigned cls(unsigned v){return std::min(v,7u);}
template<unsigned Fixed=999> struct Predict {
 std::array<u16,32768> a{},b{}; std::array<u8,256> rankmem{},runmem{};
 unsigned prev_rank=0,prev_run=0,cfg=0;
 Predict(unsigned c=0):cfg(c){a.fill(2048);b.fill(2048);}
 static unsigned hash(u32 v){v^=v>>16;v*=0x7feb352d;v^=v>>15;return v&32767;}
 static void upd(u16& v,unsigned bit,unsigned rate){int q=v;int e=int((1u-bit)<<12)-q;int delta=e>>rate;delta+=(delta==0);v=u16(std::max(1,std::min(4095,q+delta)));}
 template<class IO> unsigned bit(IO& io,unsigned tag,unsigned c,unsigned local,unsigned global,unsigned prefix,unsigned value){
  unsigned idx1=hash(tag*0x5bd1e995u+c*131u+local*65537u+prefix*8191u);
  unsigned idx2=hash(tag*0x9e3779b9u+global*65537u+prefix*8191u);
  const unsigned mode=Fixed==999?cfg:Fixed;unsigned av=a[idx1],bv=b[idx2],p=(av+bv+1)>>1;
  if(mode==1||mode==5)p=(2*av+bv+1)/3;
  if(mode==2)p=(3*av+bv+2)>>2;
  if(mode==3)p=(av+2*bv+1)/3;
  if(mode==8)p=(av+3*bv+2)>>2;
  unsigned x=io.bit(p,value);upd(a[idx1],x,mode==6?4:mode==7?6:5);upd(b[idx2],x,mode==6?6:5);return x;
 }
 template<class IO> u32 positive(IO& io,unsigned tag,unsigned c,unsigned local,unsigned global,u32 value,unsigned limit){
  const unsigned mode=Fixed==999?cfg:Fixed;unsigned target=IO::write?lg(value):0,k=0;
  while(k<limit){unsigned one=bit(io,tag,c,local,global,k,IO::write?(k<target):0);if(!one)break;++k;}
  u32 v=1;
  for(unsigned j=k;j>0;--j){unsigned prefix=(k<<5)|j;if((mode==4||mode==5)&&((tag==2&&k<=7)||(tag==0&&k<=5)))prefix=(k<<8)|v;unsigned x=bit(io,tag+1,c,local,global,prefix,IO::write?((value>>(j-1))&1):0);v=(v<<1)|x;}
  return v;
 }
 template<class IO> void event(IO& io,unsigned c,u32& run,u32& rank,bool more,unsigned remaining){
  run=positive(io,0,c,runmem[c],(prev_run<<3)|prev_rank,run,lg(remaining));req(run<=remaining&&run,"matched run cap");
  runmem[c]=u8(cls(lg(run)));prev_run=runmem[c];
  if(run<remaining){rank=positive(io,2,c,rankmem[c],(prev_rank<<3)|prev_run,rank,7);req(rank>=1&&rank<=255,"matched rank cap");rankmem[c]=u8(cls(lg(rank)));prev_rank=rankmem[c];}
  else rank=0;
 }
};
struct AnsEnc {
 static constexpr bool write=true;std::vector<u16> trace;
 unsigned bit(unsigned p,unsigned v){trace.push_back(u16((p<<1)|v));return v;}
 Vec finish(){Vec rev;std::array<u32,4>x{RANS_L,RANS_L,RANS_L,RANS_L};for(size_t i=trace.size();i--;){unsigned t=trace[i],p=t>>1,v=t&1,f=v?TOT-p:p,c=v?p:0;u32&s=x[i&3];u32 limit=((RANS_L>>SCALE)<<8)*f;while(s>=limit){rev.push_back(u8(s));s>>=8;}u32 q=as14_div(s,f);s=(q<<SCALE)+(s-q*f)+c;}Vec out;for(u32 s:x)a32(out,s);out.insert(out.end(),rev.rbegin(),rev.rend());return out;}
};
struct AnsDec {
 static constexpr bool write=false;Reader&r;std::array<u32,4>x{};size_t i=0;
 AnsDec(Reader&rr):r(rr){for(auto& s:x){s=r.get32();req(s>=RANS_L&&s<(RANS_L<<8),"matched ans state");}}
 unsigned bit(unsigned p,unsigned){u32&s=x[i++&3];unsigned slot=s&MASK,v=slot>=p,f=v?TOT-p:p,c=v?p:0;s=f*(s>>SCALE)+slot-c;while(s<RANS_L)s=(s<<8)|r.byte();return v;}
 void finish(){for(auto s:x)req(s==RANS_L,"matched ans terminal");req(r.pos==r.n,"matched ans trailing");}
};
struct RangeEnc {
 static constexpr bool write=true;u64 low=0;u32 range=0xffffffffu;unsigned cache=0;size_t pending=1;Vec out;
 void shift(){u32 lo=u32(low);u32 hi=u32(low>>32);if(lo<0xff000000u||hi){unsigned temp=cache;do{out.push_back(u8(temp+hi));temp=255;}while(--pending);cache=lo>>24;}++pending;low=u64(lo<<8);}
 unsigned bit(unsigned p,unsigned v){u32 split=(range>>12)*p;if(v){low+=split;range-=split;}else range=split;while(range<(1u<<24)){range<<=8;shift();}return v;}
 Vec finish(){for(int i=0;i<5;++i)shift();return std::move(out);}
};
struct RangeDec {
 static constexpr bool write=false;Reader&r;u32 code=0,range=0xffffffffu;
 RangeDec(Reader&rr):r(rr){req(r.byte()==0,"matched range initial");for(int i=0;i<4;++i)code=(code<<8)|r.byte();}
 inline unsigned bit(unsigned p,unsigned){
  u32 split=(range>>12)*p;unsigned v=code>=split;u32 mask=0u-v;
  code-=split&mask;range=split+((range-split-split)&mask);
  if(__builtin_expect(range<(1u<<24),0)){
   if(__builtin_expect(r.pos+2<=r.n,1)){
    range<<=8;code=(code<<8)|r.p[r.pos++];
    if(__builtin_expect(range<(1u<<24),0)){range<<=8;code=(code<<8)|r.p[r.pos++];}
   }else{
    while(range<(1u<<24)){range<<=8;code=(code<<8)|r.byte();}
   }
  }
  return v;
 }
 void finish(){req(r.pos==r.n,"matched range trailing");}
};
struct Event{u8 sym;u8 rank;u32 len;};
static std::vector<Event> events(const Vec& b,std::array<u8,256>&a){
 for(unsigned i=0;i<256;++i)a[i]=u8(i);std::array<u8,256> pos=a;std::vector<Event> e; e.reserve(b.size()/2);
 for(size_t end=b.size();end;){size_t j=end-1;u8 c=b[j];while(j&&b[j-1]==c)--j;unsigned rank=pos[c];e.push_back({c,u8(rank),u32(end-j)});as17_mtf(a,pos,rank,c);end=j;}
 std::reverse(e.begin(),e.end());return e;
}
template<class IO,unsigned Fixed> static Vec pack_impl(const Vec& b,unsigned cfg){
 std::array<u8,256>a{};auto e=events(b,a);Vec out(a.begin(),a.end());IO io;Predict<Fixed> model(cfg);unsigned rem=u32(b.size());
 for(auto row:e){u32 len=row.len,rank=row.rank;model.event(io,row.sym,len,rank,true,rem);rem-=len;}
 req(rem==0,"matched rem");Vec v=io.finish();out.insert(out.end(),v.begin(),v.end());return out;
}
template<class IO> static Vec pack(const Vec& b,unsigned cfg=0){
 if(cfg==0)return pack_impl<IO,0>(b,cfg);if(cfg==6)return pack_impl<IO,6>(b,cfg);return pack_impl<IO,999>(b,cfg);
}
template<class IO,unsigned Fixed> static Vec unpack_impl(Reader&r,size_t n,unsigned cfg,std::array<u32,256>*hist=nullptr){
 std::array<u8,256>a{};std::array<bool,256>seen{};for(auto& x:a){x=u8(r.byte());req(!seen[x],"matched alphabet");seen[x]=true;}
 IO io(r);Predict<Fixed> model(cfg);Vec out(n);u8*dst=out.data();size_t pos=0;
 while(pos<n){
  u8 c=a[0];u32 len=0,rank=0;
  model.event(io,c,len,rank,true,u32(n-pos));
  if(hist)(*hist)[c]+=len;
  if(len==1){dst[pos++]=c;}
  else if(len<=8&&pos+8<=n){u64 rep=u64(c)*0x0101010101010101ULL;std::memcpy(dst+pos,&rep,8);pos+=len;}
  else if(len<=8){for(unsigned k=0;k<len;++k)dst[pos+k]=c;pos+=len;}
  else{std::memset(dst+pos,c,len);pos+=len;}
  if(pos<n){
   if(rank==1){a[0]=a[1];a[1]=c;}
   else if(rank<=7){
    u64 v;std::memcpy(&v,a.data(),8);
    u64 low=(1ULL<<(rank*8))-1ULL;
    u64 o=((v>>8)&low)|(u64(c)<<(rank*8))|(v&((~low)<<8));
    std::memcpy(a.data(),&o,8);
   }else if(rank<=15){
    u64 lo,hi;std::memcpy(&lo,a.data(),8);std::memcpy(&hi,a.data()+8,8);
    u64 new_lo=(lo>>8)|((hi&0xFFULL)<<56);
    unsigned r2=rank-8;
    u64 low=(r2?((1ULL<<(r2*8))-1ULL):0ULL);
    u64 new_hi=((hi>>8)&low)|(u64(c)<<(r2*8))|(hi&((~low)<<8));
    std::memcpy(a.data(),&new_lo,8);std::memcpy(a.data()+8,&new_hi,8);
   }else{std::memmove(a.data(),a.data()+1,rank);a[rank]=c;}
  }
 }
 io.finish();return out;
}
template<class IO> static Vec unpack(Reader&r,size_t n,unsigned cfg=0,std::array<u32,256>*hist=nullptr){
 if(cfg==0)return unpack_impl<IO,0>(r,n,cfg,hist);if(cfg==6)return unpack_impl<IO,6>(r,n,cfg,hist);return unpack_impl<IO,999>(r,n,cfg,hist);
}
static Vec frame(const u8*d,size_t n,unsigned mode,unsigned cfg=0){
 req(n>0&&n<=CAP,"matched n");u32 primary;bool unique=false;std::vector<u32>order,rows;Vec b=bwt_encode(d,u32(n),primary,n>=CHECK_MIN?&order:nullptr,&unique);
 Vec body;a32(body,primary);Vec packed=mode==13?pack<AnsEnc>(b):pack<RangeEnc>(b,cfg);if(mode==16)body.push_back(u8(cfg));
 body.insert(body.end(),packed.begin(),packed.end());if(unique&&n>=CHECK_MIN){bwt_checkrows(order,u32(n),primary,AS5_CHAINS,rows);bwt_append_checkrows(body,rows);}
 Vec out={'A','S','B','1',u8(mode),u8(rows.size()),0,0};a32(out,u32(n));a32(out,u32(body.size()));a32(out,crc(d,n));a32(out,crc(body.data(),body.size()));out.insert(out.end(),body.begin(),body.end());return out;
}
static Vec tuned_unpack(Reader&r,size_t n,std::array<u32,256>*hist=nullptr){unsigned cfg=r.byte();req(cfg<=8,"mat6 config");return unpack<RangeDec>(r,n,cfg,hist);}
}
ASC_EXPORT int64_t mat6_probe(const u8*p,size_t n,u8*out,size_t cap,int mode){
 try{req(p&&out&&(mode==13||mode==14),"match mode");Vec v=mat6::frame(p,n,mode);req(v.size()<=cap,"match output cap");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}

#ifndef AS6_POLICY
#define AS6_POLICY 4
#endif
#ifndef AS6_TUNE
#define AS6_TUNE 6
#endif

ASC_EXPORT int64_t tune6_probe(const u8*p,size_t n,u8*out,size_t cap,int cfg){
 try{req(p&&out&&cfg>=0&&cfg<=8,"tune cfg");auto v=mat6::frame(p,n,16,unsigned(cfg));req(v.size()<=cap,"tune cap");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}
static Vec encode_asb_base(const u8*d,size_t n,unsigned effort){
 req(n<=CAP&&effort<=2,"ASB size");Vec body;unsigned selected=0;std::vector<u32>rows;
 if(n>=64){
   u32 primary;bool unique=false;std::vector<u32>order;Vec b=bwt_encode(d,u32(n),primary,n>=CHECK_MIN?&order:nullptr,&unique);
   Vec ranks=mtf_encode(b),symbols,runlen;symbols.reserve(n/2);runlen.reserve(n/8);
   for(size_t i=0;i<ranks.size();){if(ranks[i])symbols.push_back(ranks[i++]);else{size_t j=i+1;while(j<ranks.size()&&!ranks[j])++j;symbols.push_back(0);var32(runlen,u32(j-i));i=j;}}
   auto sc=stream_pack(symbols,effort);auto rc=stream_pack(runlen,0);
   if(sc.size()+rc.size()+4<(selected?body.size():n)){body.clear();a32(body,primary);body.insert(body.end(),sc.begin(),sc.end());body.insert(body.end(),rc.begin(),rc.end());selected=2;}
   // Represent each context-sorted symbol run explicitly instead of a zero marker.
   // Select the representation by its encoded bytes, including all tables.
   Vec ps=piece_pack(symbols),pr=piece_pack(runlen);
   if(ps.size()+pr.size()+4<(selected?body.size():n)){body.clear();a32(body,primary);body.insert(body.end(),ps.begin(),ps.end());body.insert(body.end(),pr.begin(),pr.end());selected=5;}
   Vec ns=shared_piece_pack(symbols),nr=shared_piece_pack(runlen);
   if(ns.size()+nr.size()+4<(selected?body.size():n)){body.clear();a32(body,primary);body.insert(body.end(),ns.begin(),ns.end());body.insert(body.end(),nr.begin(),nr.end());selected=6;}



   if(selected&&unique&&n>=CHECK_MIN&&body.size()+4*(AS5_CHAINS-1)<n){bwt_checkrows(order,u32(n),primary,AS5_CHAINS,rows);bwt_append_checkrows(body,rows);}
 }
 if(!selected)body.assign(d,d+n);
 Vec out={'A','S','B','1',u8(selected),u8(rows.size()),0,0};a32(out,u32(n));a32(out,u32(body.size()));a32(out,crc(d,n));a32(out,crc(body.data(),body.size()));out.insert(out.end(),body.begin(),body.end());return out;
}

/* Asym7 automatic bounded BWT-event routing.
   Single full cyclic sort; compare coders on dispersed BWT slices.
   No path/extension/content labels; existing wire modes 12/14/16 only. */
#ifndef AS7_PROFILE
#define AS7_PROFILE 20
#endif
#ifndef AS7_SAMPLE
#define AS7_SAMPLE (16u<<10)
#endif
#ifndef AS7_MIN
#define AS7_MIN (256u<<10)
#endif
struct AS7Info {
 u32 raw=0,events=0,sample=0,static4=0,static5=0,adaptive=0,mode=0,variant=0,bytes=0,fallback=0,small=0,chosen_profile=0;
};
static thread_local AS7Info as7_last;
static Vec as7_sample_bwt(const Vec& b){
 if(b.size()<=AS7_SAMPLE)return b;
 // Eight evenly spaced windows, centered in equal-sized strata.
 // Deterministic and bounded; retain local run/context structure.
 Vec s;s.reserve(AS7_SAMPLE);
 const size_t windows=8,k=AS7_SAMPLE/windows;
 for(size_t j=0;j<windows;++j){
   size_t lo=b.size()*j/windows,hi=b.size()*(j+1)/windows,start=lo+(hi-lo-k)/2;
   s.insert(s.end(),b.begin()+start,b.begin()+start+k);
 }
 return s;
}
static Vec as7_adaptive_pack(const Vec& b){
 if(AS7_PROFILE==10){
 #ifdef AS6_TUNE
   Vec v=mat6::pack<mat6::RangeEnc>(b,AS6_TUNE);v.insert(v.begin(),u8(AS6_TUNE));return v;
 #else
   Vec v=mat6::pack<mat6::RangeEnc>(b,6);v.insert(v.begin(),u8(6));return v;
 #endif
 }
 return mat6::pack<mat6::RangeEnc>(b);
}
static Vec as7_make_asb(const u8*d,size_t n,u32 primary,bool unique,const std::vector<u32>&order,Vec packed,unsigned mode){
 Vec body;std::vector<u32>rows;
 if(packed.size()+4<n){
   a32(body,primary);body.insert(body.end(),packed.begin(),packed.end());
   unsigned chains=n>=(256u<<10)?16u:AS5_CHAINS;
   if(unique&&n>=CHECK_MIN&&body.size()+4*(chains-1)<n){bwt_checkrows(order,u32(n),primary,chains,rows);bwt_append_checkrows(body,rows);}
 }else{mode=0;body.assign(d,d+n);}
 Vec out={'A','S','B','1',u8(mode),u8(rows.size()),0,0};a32(out,u32(n));a32(out,u32(body.size()));a32(out,crc(d,n));a32(out,crc(body.data(),body.size()));out.insert(out.end(),body.begin(),body.end());return out;
}
static Vec as7_small_pack(const Vec&b){
 Vec v=mat6::pack<mat6::RangeEnc>(b,6);v.insert(v.begin(),u8(6));return v;
}
static Vec as7_auto_bwt(const u8*d,size_t n,unsigned effort,u32 primary,bool unique,const std::vector<u32>&order,const Vec&b,AS7Info info){
 Vec sample=as7_sample_bwt(b);info.sample=u32(sample.size());
 Vec fas=r12_pack(sample,5),bal=mat6::pack<mat6::RangeEnc>(sample),small;
 info.static5=u32(fas.size());info.adaptive=u32(bal.size());info.small=u32(small.size());
 const bool dense=info.events*100ull>=n*85ull;
 const unsigned fmargin=dense?1010u:975u;
 unsigned mode=14; // balanced baseline unless evidence is decisive.
 if(fas.size()*1000ull<=bal.size()*fmargin)mode=12;
 const size_t current=mode==12?fas.size():bal.size();
 // No third sample coder; neither M nor N selected mode16.
 info.chosen_profile=mode==12?1:mode==14?4:10;
 bool whole=sample.size()==b.size();
 Vec packed=mode==12?(whole?std::move(fas):r12_pack(b,5)):mode==14?(whole?std::move(bal):mat6::pack<mat6::RangeEnc>(b)):(whole?std::move(small):as7_small_pack(b));
 Vec out=as7_make_asb(d,n,primary,unique,order,std::move(packed),mode);
 // One chosen full coder; the legacy fallback only when that one expands.
 if(!out[4]&&info.events*100ull<n*99ull){Vec old=encode_asb_base(d,n,effort);if(old.size()<out.size()){out.swap(old);info.fallback=2;}}
 info.mode=out[4];info.variant=out[4]==12?5:0;info.bytes=u32(out.size());as7_last=info;return out;
}
static Vec as7_encode_asb(const u8*d,size_t n,unsigned effort){
 req(n>=64&&n<=CAP,"Asym7 block");AS7Info info;info.raw=u32(n);
 u32 primary;bool unique=false;std::vector<u32>order;Vec b=bwt_encode(d,u32(n),primary,n>=CHECK_MIN?&order:nullptr,&unique);
 // Global event density cheaply estimates dependency-heavy decoder work.
 u32 events=1;for(size_t i=1;i<b.size();++i)events+=b[i]!=b[i-1];info.events=events;
 if(AS7_PROFILE==20)return as7_auto_bwt(d,n,effort,primary,unique,order,b,info);
 bool fast=AS7_PROFILE==1;
 // Low event counts are a cheap signal: adaptive probability updates are
 // affordable and typically offer stronger size. For fast, only probe
 // alternate static ranks in sparse-run regions where a strong gain can
 // justify sample work. Small nested/sample blocks retain old policy.
 bool probe=fast?events*100ull<n*35ull:(n>=512*1024&&events*100ull>=n*85ull);
 if(!probe){
   unsigned mode=fast?12:AS7_PROFILE==10?16:14;
   Vec packed=fast?r12_pack(b,5):as7_adaptive_pack(b);
   Vec out=as7_make_asb(d,n,primary,unique,order,std::move(packed),mode);
   if(!out[4]&&!fast){Vec old=encode_asb_base(d,n,effort);if(old.size()<out.size()){out.swap(old);info.fallback=2;}}
   info.mode=out[4];info.variant=out[4]==12?5:0;info.bytes=u32(out.size());as7_last=info;return out;
 }
 Vec sample=as7_sample_bwt(b);info.sample=u32(sample.size());
 Vec s5=r12_pack(sample,5),s4;
 info.static5=u32(s5.size());unsigned variant=5;
 // Static forward candidate is worthwhile when MTF ranks are frequent;
 // choose it only with a meaningful predicted byte win.
 if(AS7_PROFILE==1||events*100ull>=n*45ull){
   s4=r12_pack(sample,4);info.static4=u32(s4.size());
   if(s4.size()*1000ull<s5.size()*(fast?970ull:985ull))variant=4;
 }
 size_t ssize=variant==4?s4.size():s5.size();
 Vec adapt;bool use_adapt=false;
 if(AS7_PROFILE==4||AS7_PROFILE==10){
   adapt=as7_adaptive_pack(sample);info.adaptive=u32(adapt.size());
   // Sparse events favor adaptive's stronger probability model. When
   // most adjacent BWT bytes differ, permit static if predicted sizes
   // are essentially tied: adaptive requires more serial work per byte.
   bool dense=events*100ull>=n*85ull;
   bool middle=events*100ull>=n*70ull;
   // A short stratified sample underestimates the strength of large
   // adaptive models (training/reset cost). Require a strong margin on
   // ordinary blocks; near-uniform high event density gets latency credit.
   unsigned tolerance=dense?(AS7_PROFILE==4?1000u:995u):middle?(AS7_PROFILE==4?960u:950u):(AS7_PROFILE==4?940u:930u);
   use_adapt=ssize*1000ull>adapt.size()*tolerance;
 }
 unsigned amode=AS7_PROFILE==10?16:14,mode=use_adapt?amode:12;
 Vec packed;
 bool whole=sample.size()==b.size();
 if(use_adapt)packed=whole?std::move(adapt):as7_adaptive_pack(b);
 else packed=whole?(variant==4?std::move(s4):std::move(s5)):r12_pack(b,variant);
 // If chosen coder expands, try the other only for a size-oriented
 // profile; do not throw away actual useful compression.
 if(packed.size()+4>=n&&(AS7_PROFILE==4||AS7_PROFILE==10)){
   Vec alternate=use_adapt?(whole?(variant==4?std::move(s4):std::move(s5)):r12_pack(b,variant)):(whole?std::move(adapt):as7_adaptive_pack(b));
   if(alternate.size()<packed.size()){packed.swap(alternate);mode=use_adapt?12:amode;info.fallback=1;}
 }
 Vec out=as7_make_asb(d,n,primary,unique,order,std::move(packed),mode);
 // Preserve older size-profile behavior for difficult expanding blocks.
 if(!out[4]&&(AS7_PROFILE==4||AS7_PROFILE==10)){
   Vec old=encode_asb_base(d,n,effort);if(old.size()<out.size()){out.swap(old);info.fallback=2;}
 }
 info.mode=out[4];info.variant=out[4]==12?variant:0;info.bytes=u32(out.size());as7_last=info;return out;
}
ASC_EXPORT int64_t as7_probe(const u8*d,size_t n,u8*out,size_t cap,u32*stats,unsigned stats_n){
 try{req(d&&out&&stats&&stats_n>=10,"Asym7 probe");Vec v=as7_encode_asb(d,n,0);req(v.size()<=cap,"Asym7 output");std::memcpy(out,v.data(),v.size());std::memcpy(stats,&as7_last,std::min<size_t>(sizeof(AS7Info),stats_n*sizeof(u32)));return v.size();}catch(...){return -1;}
}

static Vec encode_asb(const u8*d,size_t n,unsigned effort){
 if(n>=AS7_MIN&&(AS7_PROFILE==1||AS7_PROFILE==4||AS7_PROFILE==10||AS7_PROFILE==20))return as7_encode_asb(d,n,effort);
 if(n<64||AS6_POLICY==0)return encode_asb_base(d,n,effort);
 if(AS6_POLICY==1)return r12_frame(d,n,5,false);
 #ifdef AS6_TUNE
 if(AS6_POLICY==10){Vec v=mat6::frame(d,n,16,AS6_TUNE);if(v.size()<n+24)return v;return encode_asb_base(d,n,effort);}
 #endif
 if(AS6_POLICY==8)return arans_frame(d,n,false);
 if(AS6_POLICY==2)return arframe(d,n,4,false);
 if(AS6_POLICY==3||AS6_POLICY==4){Vec v=mat6::frame(d,n,AS6_POLICY==3?13:14);if(v.size()<n+24)return v;return encode_asb_base(d,n,effort);}
 if(AS6_POLICY==5||AS6_POLICY==6||AS6_POLICY==9){
   // Selection is based solely on a bounded sample, not a repeated full encode.
   size_t k=std::min<size_t>(64<<10,n),p=(n-k)/2;Vec old=encode_asb_base(d+p,k,effort),rn=r12_frame(d+p,k,5,false);
   if(AS6_POLICY==6||AS6_POLICY==9){Vec ar=AS6_POLICY==6?arframe(d+p,k,4,false):arans_frame(d+p,k,false);if(ar.size()*100<old.size()*95&&ar.size()*100<rn.size()*97)return AS6_POLICY==6?arframe(d,n,4,false):arans_frame(d,n,false);}
   if(rn.size()*100<=old.size()*101)return r12_frame(d,n,5,false);return encode_asb_base(d,n,effort);
 }
 if(AS6_POLICY==7){Vec a=encode_asb_base(d,n,effort),r=arframe(d,n,4,false);if(r.size()<a.size())return r;return a;}
 return encode_asb_base(d,n,effort);
}
static Vec decode_asb(const u8*p,size_t len,u8*dest=nullptr,size_t cap=0){
 req(len>=24&&std::memcmp(p,"ASB1",4)==0&&p[4]<=16&&(!p[5]||((p[5]==4||p[5]==8||p[5]==16)&&p[4]))&&!p[6]&&!p[7],"ASB header");
 unsigned mode=p[4],n=ld32(p+8),size=ld32(p+12);req(n<=CAP&&size==len-24&&crc(p+24,size)==ld32(p+20),"ASB payload");
 const u32 expected_crc=ld32(p+16);req(!dest||n<=cap,"ASB output cap");Vec out;
 if(!mode){req(n==size,"ASB raw");if(dest)std::memmove(dest,p+24,n);else out.assign(p+24,p+len);}
 else{
   Reader r{p+24,size};u32 primary=r.get32();req(n&&primary<n,"ASB primary");
   std::vector<u32>rows;if(p[5]){req(n>=p[5],"ASB checkpoint geometry");rows.push_back(primary);for(unsigned j=1;j<p[5];++j){u32 q=r.get32();req(q<n,"ASB checkpoint row");rows.push_back(q);}}
   std::array<u32,256> r12_hist{};bool has_hist=(mode==12||mode==14||mode==16);
  Vec b=mode==16?mat6::tuned_unpack(r,n,&r12_hist):mode==15?arans_unpack(r,n):mode==12?r12_unpack(r,n,&r12_hist):mode==11?arunpack(r,n):mode==13?mat6::unpack<mat6::AnsDec>(r,n):mode==14?mat6::unpack<mat6::RangeDec>(r,n,0,&r12_hist):mode==10?rrunpack(r,n):(mode==7||mode==8||mode==9)?context_piece_unpack(r,n):mode==6?shared_piece_unpack(r,n):mode==5?piece_unpack(r,n):stream_unpack(r,mode==4?6ull*n:n);
   if(mode==9){Vec lens=context_piece_unpack(r,5ull*n);Reader rr{lens.data(),lens.size()};Vec x;x.reserve(n);
     for(u8 c:b){u32 k=getvar32(rr);req(k<n-x.size(),"context run cap");x.insert(x.end(),k+1,c);}
     req(x.size()==n&&rr.pos==rr.n,"context run size");b=std::move(x);
   }
   if(mode==3||mode==4){Vec ranks;ranks.reserve(n);
       auto append=[&](u8 rank,u32 count){req(count<n-ranks.size(),"ASB explicit run cap");ranks.push_back(rank);ranks.insert(ranks.end(),count,0);};
       if(mode==3){Vec lens=stream_unpack(r,5ull*n);Reader lr{lens.data(),lens.size()};for(u8 rank:b)append(rank,getvar32(lr));req(lr.pos==lr.n,"ASB explicit length trailing");}
       else{Reader jr{b.data(),b.size()};while(jr.pos<jr.n){u8 rank=u8(jr.byte());append(rank,getvar32(jr));}}
       req(ranks.size()==n,"ASB explicit run size");b=mtf_decode(ranks);
   }
   if(mode==2||mode==5||mode==6||mode==8){Vec run=mode==8?context_piece_unpack(r,5ull*n):mode==6?shared_piece_unpack(r,5ull*n):mode==5?piece_unpack(r,5ull*n):stream_unpack(r,5ull*n);Reader rr{run.data(),run.size()};Vec ranks;ranks.reserve(n);
       for(u8 s:b){if(s){req(ranks.size()<n,"ASB rank cap");ranks.push_back(s);}else{u32 k=getvar32(rr);req(k&&k<=n-ranks.size(),"ASB run cap");ranks.insert(ranks.end(),k,0);}}
       req(ranks.size()==n&&rr.pos==rr.n,"ASB runs");b=mtf_decode(ranks);
   }
   req(b.size()==n&&r.pos==r.n,"ASB payload size");out=rows.empty()?bwt_decode(b,primary,dest):bwt_decode_checkpoint(b,rows,dest,has_hist?&r12_hist:nullptr);
 }
 req((dest||out.size()==n)&&crc(dest?dest:out.data(),n)==expected_crc,"ASB CRC");return out;
}
ASC_EXPORT int64_t asb_encode(const u8*p,size_t n,u8*out,size_t cap,int effort,int){
 try{req(p&&out,"null");auto v=encode_asb(p,n,effort);req(v.size()<=cap,"buffer");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}
ASC_EXPORT int64_t asb_decode(const u8*p,size_t n,u8*out,size_t cap){
 try{req(p&&out&&n>=24,"null");size_t k=ld32(p+8);decode_asb(p,n,out,cap);return k;}catch(...){return -1;}
}



/* ASX1 reversible byte-plane layout and modular/ XOR differencing.
   Encoder selects a representation by actual compressed size; decoder applies
   one elementary inverse, no search. */
static Vec transform_x(const u8*d,size_t n,unsigned w,unsigned op){
 req(w>=1&&w<=32&&op<=2,"ASX transform");
 Vec v(n);size_t pos=0;
 for(unsigned c=0;c<w;++c){
   u8 prev=0;
   for(size_t i=c;i<n;i+=w){u8 x=d[i];v[pos++]=op==0?x:op==1?u8(x-prev):u8(x^prev);prev=x;}
 }return v;
}
static Vec inverse_x(const Vec&v,unsigned w,unsigned op){
 req(w>=1&&w<=32&&op<=2,"ASX transform");
 Vec out(v.size());size_t pos=0;
 for(unsigned c=0;c<w;++c){u8 prev=0;for(size_t i=c;i<v.size();i+=w){u8 x=v[pos++];out[i]=op==0?x:op==1?u8(x+prev):u8(x^prev);prev=out[i];}}
 return out;
}
ASC_EXPORT int64_t asx_transform(const u8*p,size_t n,u8*out,size_t cap,int w,int op,int inverse){
 try{req(p&&out&&n<=CAP&&n<=cap,"ASX bounds");auto v=inverse?inverse_x(Vec(p,p+n),w,op):transform_x(p,n,w,op);std::memcpy(out,v.data(),n);return n;}catch(...){return -1;}
}




/* Native Asym selection wrapper. The existing encoder has already produced one
   valid optimum from its own candidates. Only probe exact-match static mode
   when the first representation still looks relatively expensive.
   We preserve the fast path without relying on filenames or corpus routing. */

// Context-run route tends to help high-entropy, recurrent binary streams.
// Quick, name-independent screening avoids expensive trial coding on text,
// random-like data and highly smooth simple data. The actual entropy-coded
// sample still decides; gate3 additionally keeps only a full-size improvement.
static bool likely_context_runs(const u8*p,size_t n){
 if(n<4096)return false;Hist h{};for(size_t i=0;i<n;++i)++h[p[i]];
 unsigned active=0;double entropy=0;for(auto c:h)if(c){++active;double q=double(c)/n;entropy-=q*std::log2(q);}
 if(active<128||entropy<6.0||entropy>7.90)return false;
 std::vector<u64> table(1<<16);size_t repeats=0,total=n/4;
 for(size_t i=0;i+4<=n;i+=4){u32 v=ld32(p+i);size_t j=hash64(v)&65535;u64 key=(1ull<<32)|v;if(table[j]==key)++repeats;table[j]=key;}
 return total&&repeats*100>=total*20;
}
static int64_t as3_pack_previous(const u8*p,size_t n,u8*out,size_t cap,int gate){
 try{
  req(p&&out&&n<=CAP&&gate>=0&&gate<=3,"as3 pack bounds");
  Vec context,sample_b,sample_c;bool selected=false,known_sample=false,asc_wins=false;
  size_t k=std::min<size_t>(n,32768),i=(n-k)/2;const bool whole=k==n;
  if(gate>=2&&n>=4096&&likely_context_runs(p+i,k)){
     Vec sb=encode_asb(p+i,k,0),sc=encode_asc(p+i,k,0,2);
     known_sample=true;asc_wins=sc.size()<sb.size();
     if(gate==2&&n>=65536&&sc.size()*100ull<sb.size()*94ull&&sc.size()*100ull<k*97ull){Vec direct=encode_asc(p,n,0,2);if(direct.size()<n&&direct.size()<=cap){std::memcpy(out,direct.data(),direct.size());return direct.size();}}
     size_t reference=sb.size()>=k*68/100?std::min(sb.size(),sc.size()):sb.size();
     Vec trial=force_context(p+i,k,9,128,5);
     if(trial.size()*1000<=reference*997){
       context=whole?std::move(trial):force_context(p,n,9,128,5);selected=context.size()<=n+24;
       if(selected&&gate==2){req(context.size()<=cap,"context cap");std::memcpy(out,context.data(),context.size());return context.size();}
     }
     if(whole){sample_b=std::move(sb);sample_c=std::move(sc);}
  }
  Vec b=known_sample&&whole?std::move(sample_b):encode_asb(p,n,0);
  if(n>=4096&&(!gate||b.size()>=size_t(n)*68/100)){
    if(!known_sample){
      if(whole){sample_c=encode_asc(p,n,0,2);asc_wins=sample_c.size()<b.size();}
      else{Vec sb=encode_asb(p+i,k,0),sc=encode_asc(p+i,k,0,2);asc_wins=sc.size()<sb.size();}
    }
    if(asc_wins){Vec v=whole?std::move(sample_c):encode_asc(p,n,0,2);if(v.size()<b.size())b.swap(v);}
  }
  if(selected&&context.size()<b.size())b.swap(context);
  req(b.size()<=cap,"as3 pack cap");std::memcpy(out,b.data(),b.size());return b.size();
 }catch(...){return -1;}
}
static int64_t as3_unpack_previous(const u8*p,size_t n,u8*out,size_t cap){
 try{
   req(p&&out&&n>=4,"as3 unpack bounds");Vec v;
   if(!std::memcmp(p,"ASC1",4))v=decode_asc(p,n);
   else if(!std::memcmp(p,"ASP1",4))v=decode_asp(p,n);
   else if(!std::memcmp(p,"ASB1",4)){req(n>=24,"ASB bounds");size_t k=ld32(p+8);decode_asb(p,n,out,cap);return k;}
   else return -1;
   req(v.size()<=cap,"as3 unpack cap");std::memcpy(out,v.data(),v.size());return v.size();
 }catch(...){return -1;}
}


/* ALP1: own-code LZP preprocessing, implicit reference from previous context,
   then existing Asym BWT/static entropy encoder. Independent format. */
struct AlpConfig{unsigned minlen,context,step,bits;};
struct AlpStats{u32 matches=0,covered=0;};
static inline u32 lzp_index(const u8*d,size_t pos,AlpConfig c,u32 mask){
 u64 key=0; // Little-endian context, only prior bytes.
 if(c.context==4)key=ld32(d+pos-4);
 else if(c.context==8)key=ld64(d+pos-8);
 else{key=ld32(d+pos-6)|(u64(ld16(d+pos-2))<<32);}
 return u32(hash64(key))&mask;
}
static bool alp_cfg(AlpConfig c){return c.minlen>=4&&c.minlen<=4096&&(c.context==4||c.context==6||c.context==8)&&c.step<=64&&c.bits>=14&&c.bits<=22;}
static Vec alp_transform(const u8*d,size_t n,AlpConfig c,u8&marker,AlpStats&st){
 req(alp_cfg(c)&&n<=CAP,"ALP params");
 Hist h{};for(size_t i=0;i<n;++i)++h[d[i]];
 unsigned m=0;for(unsigned i=1;i<256;++i)if(h[i]<h[m])m=i;marker=u8(m);
 std::vector<u32> table(1u<<c.bits);u32 mask=u32(table.size()-1);
 Vec out;out.reserve(n);size_t p=0;
 auto insert=[&](size_t i){if(i>=c.context)table[lzp_index(d,i,c,mask)]=u32(i+1);};
 while(p<n){
   size_t len=0,ref=0;
   if(p>=c.context){
      unsigned j=lzp_index(d,p,c,mask);u32 old=table[j];table[j]=u32(p+1);
      if(old&&n-p>=c.minlen){
       ref=old-1;req(ref<p,"ALP ref invariant");
       if(!std::memcmp(d+ref,d+p,c.minlen)){
        len=c.minlen;while(p+len+8<=n&&!std::memcmp(d+ref+len,d+p+len,8))len+=8;
        while(p+len<n&&d[ref+len]==d[p+len])++len;
       }
      }
   }
   if(len){
      out.push_back(marker);var32(out,u32(len-c.minlen+1));st.matches++;st.covered+=u32(len);
      if(c.step)for(size_t j=c.step;j<len;j+=c.step)insert(p+j);
      p+=len;
   }else{u8 b=d[p++];out.push_back(b);if(b==marker)out.push_back(0);}
 }
 return out;
}
static Vec alp_inverse(const u8*t,size_t n,size_t raw,AlpConfig c,u8 marker){
 req(alp_cfg(c)&&raw<=CAP&&n<=2*raw+16,"ALP bounds");
 std::vector<u32> table(1u<<c.bits);u32 mask=u32(table.size()-1);Vec d(raw);Reader r{t,n};size_t p=0;
 auto insert=[&](size_t i){if(i>=c.context)table[lzp_index(d.data(),i,c,mask)]=u32(i+1);};
 while(p<raw){
   u32 old=0;if(p>=c.context){unsigned j=lzp_index(d.data(),p,c,mask);old=table[j];table[j]=u32(p+1);}
   unsigned b=r.byte();if(b!=marker){d[p++]=u8(b);continue;}
   u32 v=getvar32(r);if(!v){d[p++]=marker;continue;}
   size_t len=size_t(v-1)+c.minlen;req(old&&old-1<p&&len<=raw-p,"ALP match geometry");
   size_t ref=old-1,dist=p-ref,first=std::min(dist,len);std::memcpy(d.data()+p,d.data()+ref,first);
   // Copy overlapping repetition by doubling the already decoded range.
   size_t made=first;while(made<len){size_t take=std::min(made,len-made);std::memcpy(d.data()+p+made,d.data()+p,take);made+=take;}
   if(c.step)for(size_t j=c.step;j<len;j+=c.step)insert(p+j);
   p+=len;
 }
 req(r.pos==r.n,"ALP trailing transform");return d;
}
static Vec alp_frame(const u8*d,size_t n,AlpConfig c,AlpStats*report=nullptr,size_t*trans_n=nullptr){
 u8 marker;AlpStats st;Vec trans=alp_transform(d,n,c,marker,st);
 if(report)*report=st;if(trans_n)*trans_n=trans.size();
 if(trans.size()>CAP)return {};
 // Strong existing block-coder; sorting is performed on the shorter stream.
 Vec inner=encode_asb(trans.data(),trans.size(),0);
 Vec out={'A','L','P','1',marker,u8(c.context),u8(c.step),u8(c.bits)};
 a32(out,u32(n));a32(out,u32(trans.size()));a32(out,crc(d,n));a32(out,u32(inner.size()));a32(out,crc(inner.data(),inner.size()));a16(out,u16(c.minlen));a16(out,0);
 out.insert(out.end(),inner.begin(),inner.end());return out;
}
static Vec alp_decode(const u8*p,size_t n){
 req(n>=32&&std::memcmp(p,"ALP1",4)==0&&!p[30]&&!p[31],"ALP header");
 AlpConfig c{ld16(p+28),p[5],p[6],p[7]};size_t raw=ld32(p+8),tn=ld32(p+12),size=ld32(p+20);
 req(alp_cfg(c)&&raw<=CAP&&tn<=CAP&&size==n-32&&crc(p+32,size)==ld32(p+24),"ALP frame");
 Vec trans=decode_asb(p+32,size);req(trans.size()==tn,"ALP inner length");
 Vec out=alp_inverse(trans.data(),trans.size(),raw,c,p[4]);req(crc(out.data(),out.size())==ld32(p+16),"ALP output CRC");return out;
}
ASC_EXPORT int64_t alp_probe(const u8*p,size_t n,u8*out,size_t cap,int minlen,int context,int step,int bits,u32*trans_n,u32*matches,u32*covered){
 try{
   req(p&&out&&trans_n&&matches&&covered,"ALP args");AlpStats st;size_t tn=0;
   auto v=alp_frame(p,n,{unsigned(minlen),unsigned(context),unsigned(step),unsigned(bits)},&st,&tn);
   *trans_n=u32(tn);*matches=st.matches;*covered=st.covered;
   if(v.empty())return 0;req(v.size()<=cap,"ALP output cap");std::memcpy(out,v.data(),v.size());return v.size();
 }catch(...){return -1;}
}
ASC_EXPORT int64_t alp_decode_probe(const u8*p,size_t n,u8*out,size_t cap){
 try{req(p&&out,"ALP decode args");Vec v=alp_decode(p,n);req(v.size()<=cap,"ALP decoded cap");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}



/* ALQ1: separate literal/run channels. The BWT sees only literals, so command
   marker bytes cannot pollute the remaining byte contexts. */
struct AlpSplit{Vec literal,gaps,lengths;AlpStats stats;};
static AlpSplit alp_split(const u8*d,size_t n,AlpConfig c){
 req(alp_cfg(c)&&n<=CAP,"ALQ params");
 std::vector<u32> table(1u<<c.bits);u32 mask=u32(table.size()-1);AlpSplit s;s.literal.reserve(n);size_t p=0,run=0;
 auto insert=[&](size_t i){if(i>=c.context)table[lzp_index(d,i,c,mask)]=u32(i+1);};
 while(p<n){
   size_t len=0,ref=0;
   if(p>=c.context){
      unsigned j=lzp_index(d,p,c,mask);u32 old=table[j];table[j]=u32(p+1);
      if(old&&n-p>=c.minlen){
       ref=old-1;req(ref<p,"ALQ ref invariant");
       if(!std::memcmp(d+ref,d+p,c.minlen)){
        len=c.minlen;while(p+len+8<=n&&!std::memcmp(d+ref+len,d+p+len,8))len+=8;
        while(p+len<n&&d[ref+len]==d[p+len])++len;
       }
      }
   }
   if(len){
      var32(s.gaps,u32(run));var32(s.lengths,u32(len-c.minlen));run=0;s.stats.matches++;s.stats.covered+=u32(len);
      if(c.step)for(size_t j=c.step;j<len;j+=c.step)insert(p+j);
      p+=len;
   }else{s.literal.push_back(d[p++]);++run;}
 }
 return s;
}
static Vec alq_from_split(const u8*d,size_t n,AlpConfig c,const AlpSplit&s,AlpStats*report=nullptr,size_t*trans_n=nullptr){
 if(report)*report=s.stats;if(trans_n)*trans_n=s.literal.size()+s.gaps.size()+s.lengths.size();
 Vec literal=encode_asb(s.literal.data(),s.literal.size(),0);
 Vec gaps=stream_pack(s.gaps,0),lens=stream_pack(s.lengths,0),body;a32(body,u32(literal.size()));body.insert(body.end(),literal.begin(),literal.end());body.insert(body.end(),gaps.begin(),gaps.end());body.insert(body.end(),lens.begin(),lens.end());
 Vec out={'A','L','Q','1',0,u8(c.context),u8(c.step),u8(c.bits)};a32(out,u32(n));a32(out,u32(s.literal.size()));a32(out,crc(d,n));a32(out,u32(body.size()));a32(out,crc(body.data(),body.size()));a16(out,u16(c.minlen));a16(out,0);out.insert(out.end(),body.begin(),body.end());return out;
}
static Vec alq_frame(const u8*d,size_t n,AlpConfig c,AlpStats*report=nullptr,size_t*trans_n=nullptr){
 auto s=alp_split(d,n,c);return alq_from_split(d,n,c,s,report,trans_n);
}
static Vec alq_decode(const u8*p,size_t n,u8*dest=nullptr,size_t cap=0){
 req(n>=32&&std::memcmp(p,"ALQ1",4)==0&&!p[4]&&!p[30]&&!p[31],"ALQ header");
 AlpConfig c{ld16(p+28),p[5],p[6],p[7]};size_t raw=ld32(p+8),literal_n=ld32(p+12),size=ld32(p+20);
 req(alp_cfg(c)&&raw<=CAP&&literal_n<=raw&&size==n-32&&crc(p+32,size)==ld32(p+24),"ALQ bounds");
 Reader r{p+32,size};size_t bytes=r.get32();req(bytes<=r.n-r.pos,"ALQ literal body");Vec literals=decode_asb(r.p+r.pos,bytes);r.pos+=bytes;req(literals.size()==literal_n,"ALQ literal size");
 Vec gaps=stream_unpack(r,5ull*raw),lens=stream_unpack(r,5ull*raw);req(r.pos==r.n,"ALQ trailing payload");
 Reader g{gaps.data(),gaps.size()},l{lens.data(),lens.size()};const u32 expected_crc=ld32(p+16);req(!dest||raw<=cap,"ALQ output cap");Vec out;if(!dest){out.resize(raw);dest=out.data();}
 std::vector<u32> table(1u<<c.bits);u32 mask=u32(table.size()-1);size_t pos=0,lp=0;
 auto insert=[&](size_t i){if(i>=c.context)table[lzp_index(dest,i,c,mask)]=u32(i+1);};
 auto copy_lit=[&](size_t count){req(count<=raw-pos&&count<=literal_n-lp,"ALQ literal run");if(count){std::memcpy(dest+pos,literals.data()+lp,count);const size_t end=pos+count;for(size_t j=std::max(pos,size_t(c.context));j<end;++j)insert(j);pos=end;lp+=count;}};
 while(g.pos<g.n){
   size_t run=getvar32(g),len=size_t(getvar32(l))+c.minlen;copy_lit(run);req(pos>=c.context&&len<=raw-pos,"ALQ match");
   unsigned j=lzp_index(dest,pos,c,mask);u32 old=table[j];table[j]=u32(pos+1);req(old&&old-1<pos,"ALQ reference");
   size_t ref=old-1,dist=pos-ref,first=std::min(dist,len);std::memcpy(dest+pos,dest+ref,first);
   size_t made=first;while(made<len){size_t take=std::min(made,len-made);std::memcpy(dest+pos+made,dest+pos,take);made+=take;}
   if(c.step)for(size_t j=c.step;j<len;j+=c.step)insert(pos+j);pos+=len;
 }
 req(l.pos==l.n,"ALQ trailing lengths");copy_lit(literal_n-lp);req(pos==raw&&crc(dest,raw)==expected_crc,"ALQ output CRC");return out;
}
ASC_EXPORT int64_t alq_probe(const u8*p,size_t n,u8*out,size_t cap,int minlen,int context,int step,int bits,u32*trans_n,u32*matches,u32*covered){
 try{req(p&&out&&trans_n&&matches&&covered,"ALQ args");AlpStats st;size_t tn=0;auto v=alq_frame(p,n,{unsigned(minlen),unsigned(context),unsigned(step),unsigned(bits)},&st,&tn);*trans_n=u32(tn);*matches=st.matches;*covered=st.covered;req(v.size()<=cap,"ALQ output cap");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}
ASC_EXPORT int64_t alq_decode_probe(const u8*p,size_t n,u8*out,size_t cap){
 try{req(p&&out&&n>=32,"ALQ decode args");size_t k=ld32(p+8);alq_decode(p,n,out,cap);return k;}catch(...){return -1;}
}



/* ALM1: two exact context lengths, last two positions per context.
   Encoder uses a two-bit rank rather than a distance; decoder computes
   the identical four reference candidates. Literal & command streams separate. */
struct AlpMultiEntry{u32 last=0,older=0;};
struct AlpMulti{
 AlpConfig c;u32 mask;std::vector<AlpMultiEntry> short4,long8;
 explicit AlpMulti(AlpConfig cfg):c(cfg),mask((1u<<cfg.bits)-1),short4(1u<<cfg.bits),long8(1u<<cfg.bits){}
 std::array<u32,4> candidates(const u8*d,size_t pos,bool update){
   std::array<u32,4> r{};
   auto visit=[&](auto&tab,unsigned ctx,unsigned offset){
    if(pos<ctx)return;
    AlpConfig x=c;x.context=ctx;auto&v=tab[lzp_index(d,pos,x,mask)];
    r[offset]=v.last;r[offset+1]=v.older;
    if(update){v.older=v.last;v.last=u32(pos+1);}
   };visit(short4,4,0);visit(long8,8,2);return r;
 }
};
static AlpSplit alm_split(const u8*d,size_t n,AlpConfig c){
 req(alp_cfg(c)&&n<=CAP,"ALM params");AlpMulti m(c);AlpSplit s;s.literal.reserve(n);
 size_t p=0,run=0;
 while(p<n){
   auto refs=m.candidates(d,p,true);size_t best=0;unsigned rank=0;
   if(n-p>=c.minlen)for(unsigned j=0;j<4;++j){
    if(!refs[j])continue;size_t ref=refs[j]-1;req(ref<p,"ALM invariant");
    if(j&&std::find(refs.begin(),refs.begin()+j,refs[j])!=refs.begin()+j)continue;
    size_t start=std::max<size_t>(c.minlen,best+1);if(start>n-p||std::memcmp(d+ref,d+p,start))continue;
    size_t len=start;while(p+len+8<=n&&!std::memcmp(d+ref+len,d+p+len,8))len+=8;while(p+len<n&&d[ref+len]==d[p+len])++len;
    if(len>best){best=len;rank=j;}
   }
   if(best){
     var32(s.gaps,u32(run));var32(s.lengths,(u32(best-c.minlen)<<2)|rank);run=0;
     s.stats.matches++;s.stats.covered+=u32(best);
     if(c.step)for(size_t j=c.step;j<best;j+=c.step)m.candidates(d,p+j,true);
     p+=best;
   }else{s.literal.push_back(d[p++]);++run;}
 }return s;
}
static Vec alm_frame(const u8*d,size_t n,AlpConfig c,AlpStats*report=nullptr,size_t*trans_n=nullptr){
 AlpSplit s=alm_split(d,n,c);if(report)*report=s.stats;if(trans_n)*trans_n=s.literal.size()+s.gaps.size()+s.lengths.size();
 Vec literal=encode_asb(s.literal.data(),s.literal.size(),0);
 Vec gaps=stream_pack(s.gaps,0),lens=stream_pack(s.lengths,0),body;a32(body,u32(literal.size()));body.insert(body.end(),literal.begin(),literal.end());body.insert(body.end(),gaps.begin(),gaps.end());body.insert(body.end(),lens.begin(),lens.end());
 Vec out={'A','L','M','1',0,8,u8(c.step),u8(c.bits)};a32(out,u32(n));a32(out,u32(s.literal.size()));a32(out,crc(d,n));a32(out,u32(body.size()));a32(out,crc(body.data(),body.size()));a16(out,u16(c.minlen));a16(out,0);out.insert(out.end(),body.begin(),body.end());return out;
}
static Vec alm_decode(const u8*p,size_t n){
 req(n>=32&&std::memcmp(p,"ALM1",4)==0&&!p[4]&&p[5]==8&&!p[30]&&!p[31],"ALM header");
 AlpConfig c{ld16(p+28),8,p[6],p[7]};size_t raw=ld32(p+8),literal_n=ld32(p+12),size=ld32(p+20);
 req(alp_cfg(c)&&raw<=CAP&&literal_n<=raw&&size==n-32&&crc(p+32,size)==ld32(p+24),"ALM bounds");
 Reader r{p+32,size};size_t bytes=r.get32();req(bytes<=r.n-r.pos,"ALM literal body");Vec literals=decode_asb(r.p+r.pos,bytes);r.pos+=bytes;req(literals.size()==literal_n,"ALM literal size");
 Vec gaps=stream_unpack(r,5ull*raw),lens=stream_unpack(r,5ull*raw);req(r.pos==r.n,"ALM trailing payload");
 Reader g{gaps.data(),gaps.size()},l{lens.data(),lens.size()};Vec out(raw);AlpMulti m(c);size_t pos=0,lp=0;
 auto copy_lit=[&](size_t count){req(count<=raw-pos&&count<=literal_n-lp,"ALM literal run");for(size_t j=0;j<count;++j){m.candidates(out.data(),pos,true);out[pos++]=literals[lp++];}};
 while(g.pos<g.n){
   size_t run=getvar32(g);u32 code=getvar32(l);size_t len=size_t(code>>2)+c.minlen;unsigned rank=code&3;copy_lit(run);
   req(len<=raw-pos,"ALM match geometry");
   auto refs=m.candidates(out.data(),pos,true);u32 old=refs[rank];req(old&&old-1<pos,"ALM reference");
   size_t ref=old-1,dist=pos-ref,first=std::min(dist,len);std::memcpy(out.data()+pos,out.data()+ref,first);
   size_t made=first;while(made<len){size_t take=std::min(made,len-made);std::memcpy(out.data()+pos+made,out.data()+pos,take);made+=take;}
   if(c.step)for(size_t j=c.step;j<len;j+=c.step)m.candidates(out.data(),pos+j,true);pos+=len;
 }
 req(l.pos==l.n,"ALM trailing lengths");copy_lit(literal_n-lp);req(pos==raw&&crc(out.data(),out.size())==ld32(p+16),"ALM output CRC");return out;
}
ASC_EXPORT int64_t alm_probe(const u8*p,size_t n,u8*out,size_t cap,int minlen,int context,int step,int bits,u32*trans_n,u32*matches,u32*covered){
 try{req(p&&out&&trans_n&&matches&&covered,"ALM args");AlpStats st;size_t tn=0;auto v=alm_frame(p,n,{unsigned(minlen),8,unsigned(step),unsigned(bits)},&st,&tn);*trans_n=u32(tn);*matches=st.matches;*covered=st.covered;req(v.size()<=cap,"ALM cap");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}
ASC_EXPORT int64_t alm_decode_probe(const u8*p,size_t n,u8*out,size_t cap){
 try{req(p&&out,"ALM decode args");Vec v=alm_decode(p,n);req(v.size()<=cap,"ALM decoded cap");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}



/* ALD1: long-match prefilter with explicit distance for repeats that do not
   have the same preceding context. Keeps command channels separate from BWT. */
struct AldSplit{Vec literal,gaps,lengths,dist;AlpStats stats;};
static AldSplit ald_split(const u8*d,size_t n,AlpConfig c){
 req(alp_cfg(c)&&n<=CAP,"ALD params");
 std::vector<AlpMultiEntry>tab(1u<<c.bits);u32 mask=u32(tab.size()-1);AldSplit s;s.literal.reserve(n);size_t p=0,run=0;
 auto entry=[&](size_t pos)->AlpMultiEntry*{return pos+8<=n?&tab[u32(hash64(ld64(d+pos)))&mask]:nullptr;};
 auto insert=[&](size_t pos){auto e=entry(pos);if(e){e->older=e->last;e->last=u32(pos+1);}};
 while(p<n){
  auto e=entry(p);std::array<u32,2> refs{};if(e){refs={e->last,e->older};e->older=e->last;e->last=u32(p+1);}
  size_t best=0,distance=0;
  if(n-p>=c.minlen)for(u32 old:refs){
   if(!old)continue;size_t ref=old-1;req(ref<p,"ALD ref");size_t need=std::max<size_t>(c.minlen,best+1);
   if(need>n-p||std::memcmp(d+ref,d+p,need))continue;size_t len=need;while(p+len+8<=n&&!std::memcmp(d+ref+len,d+p+len,8))len+=8;while(p+len<n&&d[ref+len]==d[p+len])++len;
   if(len>best){best=len;distance=p-ref;}
  }
  if(best){var32(s.gaps,u32(run));var32(s.lengths,u32(best-c.minlen));var32(s.dist,u32(distance));run=0;s.stats.matches++;s.stats.covered+=u32(best);
   if(c.step)for(size_t j=c.step;j<best;j+=c.step)insert(p+j);p+=best;
  }else{s.literal.push_back(d[p++]);++run;}
 }
 return s;
}
static Vec ald_frame(const u8*d,size_t n,AlpConfig c,AlpStats*report=nullptr,size_t*trans_n=nullptr){
 AldSplit s=ald_split(d,n,c);if(report)*report=s.stats;if(trans_n)*trans_n=s.literal.size()+s.gaps.size()+s.lengths.size()+s.dist.size();
 Vec literal=encode_asb(s.literal.data(),s.literal.size(),0);
 Vec gaps=stream_pack(s.gaps,0),lens=stream_pack(s.lengths,0),dist=stream_pack(s.dist,0),body;a32(body,u32(literal.size()));body.insert(body.end(),literal.begin(),literal.end());body.insert(body.end(),gaps.begin(),gaps.end());body.insert(body.end(),lens.begin(),lens.end());body.insert(body.end(),dist.begin(),dist.end());
 Vec out={'A','L','D','1',0,8,u8(c.step),u8(c.bits)};a32(out,u32(n));a32(out,u32(s.literal.size()));a32(out,crc(d,n));a32(out,u32(body.size()));a32(out,crc(body.data(),body.size()));a16(out,u16(c.minlen));a16(out,0);out.insert(out.end(),body.begin(),body.end());return out;
}
static Vec ald_decode(const u8*p,size_t n){
 req(n>=32&&std::memcmp(p,"ALD1",4)==0&&!p[4]&&p[5]==8&&!p[30]&&!p[31],"ALD header");
 AlpConfig c{ld16(p+28),8,p[6],p[7]};size_t raw=ld32(p+8),literal_n=ld32(p+12),size=ld32(p+20);
 req(alp_cfg(c)&&raw<=CAP&&literal_n<=raw&&size==n-32&&crc(p+32,size)==ld32(p+24),"ALD bounds");
 Reader r{p+32,size};size_t bytes=r.get32();req(bytes<=r.n-r.pos,"ALD literal body");Vec literals=decode_asb(r.p+r.pos,bytes);r.pos+=bytes;req(literals.size()==literal_n,"ALD literal size");
 Vec gaps=stream_unpack(r,5ull*raw),lens=stream_unpack(r,5ull*raw),dist=stream_unpack(r,5ull*raw);req(r.pos==r.n,"ALD trailing payload");
 Reader g{gaps.data(),gaps.size()},l{lens.data(),lens.size()},dd{dist.data(),dist.size()};Vec out(raw);size_t pos=0,lp=0;
 auto copy_lit=[&](size_t count){req(count<=raw-pos&&count<=literal_n-lp,"ALD literal run");if(count)std::memcpy(out.data()+pos,literals.data()+lp,count);pos+=count;lp+=count;};
 while(g.pos<g.n){size_t run=getvar32(g),len=size_t(getvar32(l))+c.minlen,distance=getvar32(dd);copy_lit(run);req(distance>0&&distance<=pos&&len<=raw-pos,"ALD match geometry");
  size_t first=std::min(distance,len);std::memcpy(out.data()+pos,out.data()+pos-distance,first);size_t made=first;while(made<len){size_t take=std::min(made,len-made);std::memcpy(out.data()+pos+made,out.data()+pos,take);made+=take;}pos+=len;
 }
 req(l.pos==l.n&&dd.pos==dd.n,"ALD trailing commands");copy_lit(literal_n-lp);req(pos==raw&&crc(out.data(),out.size())==ld32(p+16),"ALD output CRC");return out;
}
ASC_EXPORT int64_t ald_probe(const u8*p,size_t n,u8*out,size_t cap,int minlen,int context,int step,int bits,u32*trans_n,u32*matches,u32*covered){
 try{req(p&&out&&trans_n&&matches&&covered,"ALD args");AlpStats st;size_t tn=0;auto v=ald_frame(p,n,{unsigned(minlen),8,unsigned(step),unsigned(bits)},&st,&tn);*trans_n=u32(tn);*matches=st.matches;*covered=st.covered;req(v.size()<=cap,"ALD cap");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}
ASC_EXPORT int64_t ald_decode_probe(const u8*p,size_t n,u8*out,size_t cap){
 try{req(p&&out,"ALD decode args");Vec v=ald_decode(p,n);req(v.size()<=cap,"ALD decoded cap");std::memcpy(out,v.data(),v.size());return v.size();}catch(...){return -1;}
}




/* selector modes 0â€“3 preserve prior Asym3; 4 = selective LZP direct,
   5 = safe full comparison when sampled candidate promises improvement. */

// Cheap whole-block signature sampling finds distant repeats even if the
// central sample covers only one copy. On high-entropy blocks with no repeat
// evidence, avoid costly sorting; this is a heuristic fast-mode decision.
static double sample_duplicate8(const u8*d,size_t n){
 const size_t count=(n+255)/256;size_t sz=2;while(sz<count*2)sz*=2;
 std::vector<u64>keys(sz);std::vector<u8>used(sz);size_t repeats=0,total=0;
 for(size_t i=0;i+8<=n;i+=256){
  u64 x=ld64(d+i);size_t k=hash64(x)&(sz-1);while(used[k]&&keys[k]!=x)k=(k+1)&(sz-1);
  if(used[k])++repeats;else{used[k]=1;keys[k]=x;}++total;
 }
 return total?double(repeats)/total:0.0;
}
static double byte_entropy(const u8*d,size_t n){
 Hist h{};for(size_t j=0;j<n;++j)++h[d[j]];double ent=0;
 for(auto v:h)if(v){double q=double(v)/n;ent-=q*std::log2(q);}return ent;
}
static bool near_uniform(const u8*d,size_t n){
 for(size_t j=0;j<n;j+=65536){size_t k=std::min<size_t>(65536,n-j);if(k<4096||byte_entropy(d+j,k)<7.97)return false;}
 return true;
}
/* Conservative pre-sort bypass. Every test must pass. This is a heuristic,
   not an information-theoretic proof. Keep all wire modes unchanged. */
#ifndef AS8_RAW
#define AS8_RAW 0
#endif
struct AS8RawInfo {u32 n=0,stage=0,anchors=0,duplicates=0,sample_bytes=0,sample_static=0,sample_asc=0,pair_ratio_ppm=0;};
static thread_local AS8RawInfo as8_raw_info;
static bool as8_early_raw(const u8*d,size_t n){
 AS8RawInfo info;info.n=u32(n);
 auto done=[&](unsigned stage,bool yes){info.stage=stage;as8_raw_info=info;return yes;};
 if(n<64*1024)return done(1,false);
 // Require uniformity in every region (including short tail, merged with
 // the previous window). Near-uniform global histograms alone are unsafe.
 for(size_t i=0;i<n;){
   size_t rem=n-i,k=rem<2*65536?rem:65536;
   if(byte_entropy(d+i,k)<7.98)return done(2,false);i+=k;
 }
 // Pair collision excess exposes many high-entropy correlated streams.
 // Count all overlapping pairs; expected multinomial collision count
 // under uniform source is N*(N-1)/65536. Wide tolerance allows noise.
 std::vector<u32> pairs(65536);u64 collisions=0;
 for(size_t i=1;i<n;++i){u32 c=(u32(d[i-1])<<8)|d[i];collisions+=pairs[c]++;}
 const double expected=double(n-1)*double(n-2)/(2.0*65536.0);
 info.pair_ratio_ppm=u32(std::min(4294967295.0,1e6*collisions/expected));
 if(collisions>expected*1.035)return done(3,false);
 // Content-selected, unaligned 8-byte anchors. A repeated substring
 // selects the SAME anchors regardless of its absolute alignment.
 // Full exact 64-bit comparison prevents hash collisions causing bypass.
 size_t slots=2;while(slots<((n+63)/64)*4)slots*=2;
 std::vector<u64>keys(slots);std::vector<u8>used(slots);
 for(size_t i=0;i+8<=n;++i){
   u64 x=ld64(d+i),v=x^(x>>32);v^=v>>16;v^=v>>8;
   if((v&63)!=0)continue;
   ++info.anchors;size_t j=hash64(x)&(slots-1);
   while(used[j]&&keys[j]!=x)j=(j+1)&(slots-1);
   if(used[j]){++info.duplicates;return done(4,false);}
   used[j]=1;keys[j]=x;
   // Adversarial anchor pattern cannot fill the open-address table.
   if(info.anchors>=slots/2)return done(5,false);
 }
 // Cheap real compression sample guards against higher-order structure
 // that histograms and repeat anchors cannot reveal. Two separated windows.
 const size_t k=std::min<size_t>(16384,n/4),a=n/4-k/2,b=3*n/4-k/2;
 Vec sample;sample.reserve(2*k);sample.insert(sample.end(),d+a,d+a+k);sample.insert(sample.end(),d+b,d+b+k);
 info.sample_bytes=u32(sample.size());Vec s=r12_frame(sample.data(),sample.size(),5,false);
 info.sample_static=u32(s.size());
 if(s.size()*1000ull<sample.size()*997ull)return done(6,false);
 Vec l=encode_asc(sample.data(),sample.size(),0,2);info.sample_asc=u32(l.size());
 if(l.size()*1000ull<sample.size()*997ull)return done(7,false);
 return done(8,true);
}
ASC_EXPORT int as8_raw_probe(const u8*d,size_t n,u32*out,unsigned count){
 try{req(d&&out&&count>=8&&n<=CAP,"Asym8 raw probe");bool raw=as8_early_raw(d,n);std::memcpy(out,&as8_raw_info,sizeof(AS8RawInfo));return raw?1:0;}catch(...){return -1;}
}

static Vec raw_asb(const u8*d,size_t n){
 Vec out={'A','S','B','1',0,0,0,0};a32(out,u32(n));a32(out,u32(n));u32 c=crc(d,n);a32(out,c);a32(out,c);out.insert(out.end(),d,d+n);return out;
}
ASC_EXPORT int64_t as3_pack(const u8*d,size_t n,u8*out,size_t cap,int gate){
 try{
  req(d&&out&&n<=CAP&&gate>=0&&gate<=5,"Asym4 args");
  if(gate<=3)return as3_pack_previous(d,n,out,cap,gate);
  if(AS8_RAW&&gate==4&&as8_early_raw(d,n)){Vec v=raw_asb(d,n);req(v.size()<=cap,"Asym8 raw cap");std::memcpy(out,v.data(),v.size());return v.size();}
  Vec chosen,whole_reference;
  if(gate==4&&n>=512*1024){
    size_t k=std::min<size_t>(65536,n),start=(n-k)/2;double ent=byte_entropy(d+start,k);
    if(ent>=7.5){
      double dup=sample_duplicate8(d,n);
      if(dup>=.15){
        AlpConfig far{64,4,0,18};auto probe=alp_split(d,n,far);
        if(probe.stats.covered>=n*45/100&&probe.stats.matches&&probe.stats.covered/probe.stats.matches>=256){
           Vec v=alq_from_split(d,n,far,probe);
           if(v.size()<n&&v.size()<=cap){std::memcpy(out,v.data(),v.size());return v.size();}
        }
      }else if(!AS8_RAW&&dup<.001&&ent>=7.97&&near_uniform(d,n)){
        Vec v=raw_asb(d,n);req(v.size()<=cap,"raw cap");std::memcpy(out,v.data(),v.size());return v.size();
      }
    }
  }
  if(n>=4096){
    size_t k=std::min<size_t>(32<<10,n),i=(n-k)/2;const u8*sample=d+i;
    AlpConfig longcfg{64,4,0,18},shortcfg{16,4,0,18};
    // Filter unpromising blocks by a cheap prediction pass before any BWT.
    auto q=alp_split(sample,k,longcfg);
    bool try_long=q.stats.covered>=k*3/100;
    bool try_short=false;AlpStats shortstats;
    if(gate==5){u8 marker;auto x=alp_transform(sample,k,shortcfg,marker,shortstats);try_short=shortstats.covered>=k*2/100;}
    if(try_long||try_short){
      Vec reference(k+24);int64_t r=as3_pack_previous(sample,k,reference.data(),reference.size(),2);req(r>0,"Asym4 sample baseline");size_t base=size_t(r);
      if(k==n){reference.resize(base);whole_reference=std::move(reference);}
      bool long_win=false,short_win=false;size_t long_bytes=0,short_bytes=0;Vec long_sample;
      if(try_long){Vec f=alq_from_split(sample,k,longcfg,q);long_bytes=f.size();long_win=f.size()*1000<=base*998;if(k==n&&long_win)long_sample=std::move(f);}
      if(try_short){Vec f=alp_frame(sample,k,shortcfg);short_bytes=f.size();short_win=!f.empty()&&f.size()*1000<=base*998;}
      if(long_win||short_win){
        // For safe mode try both if sample supports them; retain only actual size win.
        if(long_win)chosen=k==n?std::move(long_sample):alq_frame(d,n,longcfg);
        if(short_win){Vec b=alp_frame(d,n,shortcfg);if(!b.empty()&&(chosen.empty()||b.size()<chosen.size()))chosen.swap(b);}
        if(gate==4&&!chosen.empty()&&chosen.size()<=cap&&chosen.size()<n){std::memcpy(out,chosen.data(),chosen.size());return chosen.size();}
      }
    }
  }
  // No competing candidate: previous codec can write directly to caller,
  // avoiding redundant staging allocation/copy. Whole input sample is
  // already the exact previous-codec output.
  if(chosen.empty()&&whole_reference.empty())return as3_pack_previous(d,n,out,cap,2);
  Vec base;
  if(!whole_reference.empty())base=std::move(whole_reference);
  else{base.resize(n+24);int64_t size=as3_pack_previous(d,n,base.data(),base.size(),2);req(size>0,"Asym4 base");base.resize(size_t(size));}
  if(!chosen.empty()&&chosen.size()<base.size())base.swap(chosen);req(base.size()<=cap,"Asym4 cap");std::memcpy(out,base.data(),base.size());return base.size();
 }catch(...){return -1;}
}
ASC_EXPORT int64_t as3_unpack(const u8*p,size_t n,u8*out,size_t cap){
 try{req(p&&out&&n>=4,"Asym4 decode");
   Vec v;
   if(!std::memcmp(p,"ALP1",4))v=alp_decode(p,n);
   else if(!std::memcmp(p,"ALQ1",4)){req(n>=32,"ALQ bounds");size_t k=ld32(p+8);alq_decode(p,n,out,cap);return k;}
   else if(!std::memcmp(p,"ALM1",4))v=alm_decode(p,n);
   else if(!std::memcmp(p,"ALD1",4))v=ald_decode(p,n);
   else return as3_unpack_previous(p,n,out,cap);
   req(v.size()<=cap,"Asym4 output cap");std::memcpy(out,v.data(),v.size());return v.size();
 }catch(...){return -1;}
}


