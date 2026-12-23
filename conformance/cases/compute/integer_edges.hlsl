//! # Overflow wraps and a shift uses the low five bits of its count.
//! compute 4
//! buffer a: int[256] = bits(10)
//! buffer b: int[256] = bits(11)
//! output result: int4[256] = 0
//! output wide: uint4[256] = 0
StructuredBuffer<int> a;
StructuredBuffer<int> b;
RWStructuredBuffer<int4> result;
RWStructuredBuffer<uint4> wide;
[numthreads(64, 1, 1)]
void main(uint i : SV_DispatchThreadID) {
    int x = a[i];
    int y = b[i];
    uint u = x;
    uint v = y;
    result[i] = int4(x + y, x * y, x << y, x >> y);
    wide[i] = uint4(u >> v, v == 0 ? 7 : u / v, v == 0 ? 7 : u % v, countbits(u) + firstbithigh(v) * 64);
}
