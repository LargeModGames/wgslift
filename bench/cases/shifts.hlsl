//! # Shifts use the lowest five bits of the amount
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/ishl--sm4---asm-
//! compute 1
//! buffer amount: uint[8] = 0 1 7 31 32 33 63 100
//! buffer value: uint[8] = 2147484417
//! output result: uint[24] = 0
StructuredBuffer<uint> amount : register(t0);
StructuredBuffer<uint> value : register(t1);
RWStructuredBuffer<uint> result : register(u0);
[numthreads(8, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint n = amount[id.x];
    uint v = value[id.x];
    result[id.x * 3] = v << n;
    result[id.x * 3 + 1] = v >> n;
    result[id.x * 3 + 2] = asuint(asint(v) >> (int)n);
}
