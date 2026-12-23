//! # asint, asuint and asfloat of a literal keep its bits
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/dx-graphics-hlsl-asint
//! compute 1
//! output result: uint[4] = 0
RWStructuredBuffer<uint> result : register(u0);
[numthreads(1, 1, 1)]
void main() {
    result[0] = asuint(asint(5u));
    result[1] = asuint(asint(0x80000301u) >> 1);
    result[2] = asuint(1.5);
    result[3] = asuint(asfloat(0x40490fdbu) * 2);
}
