//! # Infinity, NaN, denormals and the largest value. FXC needs /Gis to keep NaN tests.
//! compute 16
//! fxc ieee
//! dxc -Gis
//! buffer a: float[1024] = special_outer
//! buffer b: float[1024] = special
//! output result: float4[1024] = 0
//! output flags: uint[1024] = 0
//! tolerance ulp=1 nan=equal
StructuredBuffer<float> a;
StructuredBuffer<float> b;
RWStructuredBuffer<float4> result;
RWStructuredBuffer<uint> flags;
[numthreads(64, 1, 1)]
void main(uint i : SV_DispatchThreadID) {
    float x = a[i];
    float y = b[i];
    result[i] = float4(x + y, x * y, max(x, y), min(x, y));
    flags[i] = (x < y) | (x == y) << 1 | (x != y) << 2 | (x >= y) << 3 | (isnan(x) ? 16 : 0) | (isinf(y) ? 32 : 0);
}
