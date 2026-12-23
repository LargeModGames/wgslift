//! # Typed loads and stores of byte address buffers need shader model 6.2 and up.
//! compute 1
//! reference d3d12
//! model 6_2
//! buffer source: float[64] = random(5,-1,1)
//! output target: float[64] = 0
struct Pair { float3 a; float b; };
ByteAddressBuffer source;
RWByteAddressBuffer target;
[numthreads(16, 1, 1)]
void main(uint i : SV_DispatchThreadID) {
    Pair p = source.Load<Pair>(i * 16);
    p.a = p.a.zxy;
    target.Store<Pair>(i * 16, p);
}
