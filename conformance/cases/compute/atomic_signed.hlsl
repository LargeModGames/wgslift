//! # Signed minimum and maximum, and an atomic exchange in groupshared memory.
//! compute 1
//! buffer source: int[64] = random(9,-1000,1000)
//! output result: int[4] = 0
StructuredBuffer<int> source;
RWStructuredBuffer<int> result;
groupshared int low;
groupshared int high;
groupshared uint flags;
[numthreads(64, 1, 1)]
void main(uint i : SV_GroupIndex) {
    if (i == 0) { low = 100000; high = -100000; flags = 0; }
    GroupMemoryBarrierWithGroupSync();
    InterlockedMin(low, source[i]);
    InterlockedMax(high, source[i]);
    InterlockedOr(flags, 1u << (i % 32));
    GroupMemoryBarrierWithGroupSync();
    if (i == 0) { result[0] = low; result[1] = high; result[2] = (int)flags; }
}
