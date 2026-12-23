//! # An unsigned division by zero
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/udiv--sm4---asm-
//! compute 1
//! buffer a: uint[4] = 0 1 7 4294967295
//! buffer b: uint[4] = 0
//! output result: uint[8] = 0
StructuredBuffer<uint> a : register(t0);
StructuredBuffer<uint> b : register(t1);
RWStructuredBuffer<uint> result : register(u0);
[numthreads(4, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    result[id.x * 2] = a[id.x] / b[id.x];
    result[id.x * 2 + 1] = a[id.x] % b[id.x];
}
