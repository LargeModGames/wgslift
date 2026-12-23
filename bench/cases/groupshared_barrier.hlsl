//! # Threads of a group share memory after a barrier
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/groupmemorybarrierwithgroupsync
//! compute 4
//! buffer source: uint[64] = random(3,0,1000)
//! output result: uint[64] = 0
StructuredBuffer<uint> source : register(t0);
RWStructuredBuffer<uint> result : register(u0);
groupshared uint values[16];
[numthreads(16, 1, 1)]
void main(uint3 id : SV_DispatchThreadID, uint i : SV_GroupIndex) {
    values[i] = source[id.x];
    GroupMemoryBarrierWithGroupSync();
    uint sum = 0;
    for (uint k = 0; k <= i; k++) sum += values[k];
    result[id.x] = sum;
}
