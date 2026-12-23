// Running totals: each value becomes the sum of all values up to it. A group of 64 threads
// does this in 6 steps in its shared memory, and each step reaches twice as far.
StructuredBuffer<uint>   values : register(t0);
RWStructuredBuffer<uint> totals : register(u0);

groupshared uint sums[2][64];

[numthreads(64, 1, 1)]
void Sum(uint3 group : SV_GroupID, uint index : SV_GroupIndex)
{
    uint slot = group.x * 64 + index;
    sums[0][index] = values[slot];

    uint from = 0;
    for (uint reach = 1; reach < 64; reach *= 2)
    {
        GroupMemoryBarrierWithGroupSync();
        uint total = sums[from][index];
        if (index >= reach)
            total += sums[from][index - reach];
        from = 1 - from;
        sums[from][index] = total;
    }
    totals[slot] = sums[from][index];
}
