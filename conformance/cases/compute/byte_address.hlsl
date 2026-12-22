//! compute 1
//! buffer source: uint[64] = bits(4)
//! output target: uint[128] = 0
ByteAddressBuffer source;
RWByteAddressBuffer target;
[numthreads(16, 1, 1)]
void main(uint i : SV_DispatchThreadID) {
    uint at = i * 16;
    uint4 v = source.Load4(at);
    target.Store4(at, v.wzyx);
    target.Store(256 + i * 4, source.Load(at + 4) ^ v.x);
    target.Store2(320 + i * 8, source.Load3(at).zy + target.Load(at + 12));
}
