//! compute 4
//! wgsl atomics.wgsl
//! buffer source: uint[256] = bits(3)
//! output totals: uint[4] = 0
//! output sums: uint[256] = 0
StructuredBuffer<uint> source;
RWStructuredBuffer<uint> totals;
RWStructuredBuffer<uint> sums;
groupshared uint local[64];
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID, uint index : SV_GroupIndex) {
    uint v = source[id.x];
    InterlockedAdd(totals[0], v);
    InterlockedMax(totals[1], v);
    InterlockedOr(totals[2], v & 0x01010101);
    InterlockedXor(totals[3], v);
    local[index] = v;
    GroupMemoryBarrierWithGroupSync();
    sums[id.x] = local[63 - index] + local[index];
}
