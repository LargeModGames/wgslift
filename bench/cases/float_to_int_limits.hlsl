//! # A float outside the range of the integer
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/ftoi--sm4---asm-
//! compute 1
//! buffer source: float[8] = 3e9 -3e9 5e9 1e20 -1e20 0x7f800000 0xff800000 0x7fc00000
//! output result: int[8] = 0
//! output result_u: uint[8] = 0
StructuredBuffer<float> source : register(t0);
RWStructuredBuffer<int> result : register(u0);
RWStructuredBuffer<uint> result_u : register(u1);
[numthreads(8, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    result[id.x] = (int)source[id.x];
    result_u[id.x] = (uint)source[id.x];
}
