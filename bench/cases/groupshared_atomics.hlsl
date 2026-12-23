//! # Interlocked functions on groupshared memory
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/interlockedadd
//! compute 1
//! buffer source: uint[32] = random(4,0,1000)
//! output result: uint[4] = 0
StructuredBuffer<uint> source : register(t0);
RWStructuredBuffer<uint> result : register(u0);
groupshared uint sum;
groupshared uint largest;
groupshared uint bits;
[numthreads(32, 1, 1)]
void main(uint i : SV_GroupIndex) {
    if (i == 0) { sum = 0; largest = 0; bits = 0; }
    GroupMemoryBarrierWithGroupSync();
    InterlockedAdd(sum, source[i]);
    InterlockedMax(largest, source[i]);
    InterlockedOr(bits, 1u << (i % 8));
    GroupMemoryBarrierWithGroupSync();
    if (i == 0) { result[0] = sum; result[1] = largest; result[2] = bits; }
}
