// Running totals of 64 values in shared memory. Each step
// doubles the distance, with a barrier between the steps.
StructuredBuffer<uint> values : register(t0);
RWStructuredBuffer<uint> totals : register(u0);

groupshared uint shared_[2][64];

void addFrom(uint distance, uint index, uint from, uint to)
{
    uint total = shared_[from][index];
    if (index >= distance)
        total += shared_[from][index - distance];
    shared_[to][index] = total;
    GroupMemoryBarrierWithGroupSync();
}

[numthreads(64, 1, 1)]
void main(uint3 group : SV_GroupID, uint index : SV_GroupIndex)
{
    uint slot = group.x * 64 + index;
    shared_[0][index] = values[slot];
    GroupMemoryBarrierWithGroupSync();

    addFrom(1, index, 0, 1);
    addFrom(2, index, 1, 0);
    addFrom(4, index, 0, 1);
    addFrom(8, index, 1, 0);
    addFrom(16, index, 0, 1);
    addFrom(32, index, 1, 0);

    totals[slot] = shared_[0][index];
}
