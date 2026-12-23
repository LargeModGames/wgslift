//! # Bit fields: the bits in a buffer, signs, assignments and increments. HLSL 2021 only.
//! reference d3d12
//! compute 4
//! buffer source: uint[64] = bits(3)
//! output stored: uint2[64] = 0
//! output read: int4[64] = 0
//! output wrapped: uint4[64] = 0
struct Packed {
    uint low : 5;
    int middle : 11;
    uint high : 16;
    uint next : 20;
    int last : 7;
};
StructuredBuffer<uint> source : register(t0);
RWStructuredBuffer<Packed> stored : register(u0);
RWStructuredBuffer<int4> read : register(u1);
RWStructuredBuffer<uint4> wrapped : register(u2);

Packed split(uint bits) {
    Packed p;
    p.low = bits;
    p.middle = int(bits) >> 5;
    p.high = bits >> 16;
    p.next = bits * 7;
    p.last = int(bits) >> 25;
    return p;
}

[numthreads(16, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    Packed p = split(source[id.x]);
    read[id.x] = int4(p.low, p.middle, p.high, p.last);
    Packed q = p;
    q.low += 9;
    q.middle -= 1000;
    q.next = q.next << 3;
    uint before = q.last++;
    wrapped[id.x] = uint4(q.low, uint(q.middle), q.next, before);
    q.high ^= 0xffff;
    stored[id.x] = q;
}
