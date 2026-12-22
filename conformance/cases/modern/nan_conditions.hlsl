//! # A NaN as a condition, and `!=` on scalars and vectors.
//! compute 16
//! fxc ieee
//! dxc -Gis
//! buffer a: float[1024] = special_outer
//! buffer b: float[1024] = special
//! output flags: uint[1024] = 0
//! tolerance ulp=0
StructuredBuffer<float> a;
StructuredBuffer<float> b;
RWStructuredBuffer<uint> flags;
[numthreads(64, 1, 1)]
void main(uint i : SV_DispatchThreadID) {
    float x = a[i];
    float y = b[i];
    uint bits = 0;
    if (x) bits |= 1;
    bits |= (bool)x ? 2 : 0;
    bits |= x && y ? 4 : 0;
    bits |= !y ? 8 : 0;
    bits |= x != y ? 16 : 0;
    bits |= any(float2(x, y) != float2(y, x)) ? 32 : 0;
    bits |= y ? 128 : 0;
    flags[i] = bits;
}
