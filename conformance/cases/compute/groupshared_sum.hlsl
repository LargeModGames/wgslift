//! # Each group adds its values and every thread reads the sums after a barrier.
//! compute 4
//! buffer source: uint[256] = random(7,0,1000)
//! output sums: uint[256] = 0
#define COUNT 64
StructuredBuffer<uint> source;
RWStructuredBuffer<uint> sums;
groupshared uint local[COUNT];
[numthreads(COUNT, 1, 1)]
void main(uint3 id : SV_DispatchThreadID, uint index : SV_GroupIndex) {
    local[index] = source[id.x];
    GroupMemoryBarrierWithGroupSync();
    for (uint step = 1; step < COUNT; step *= 2) {
        if ((index & step) != 0) local[index] += local[(index & ~(2 * step - 1)) + step - 1];
        GroupMemoryBarrierWithGroupSync();
    }
    sums[id.x] = local[index];
}
