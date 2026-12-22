// Shader model 6: the lanes of a wave work together. Here they keep the values above a
// limit and move them together, without a loop and without shared memory.
StructuredBuffer<float>    values : register(t0);
RWStructuredBuffer<float2> kept   : register(u0);  // the value and its old place
RWStructuredBuffer<uint>   total  : register(u1);

cbuffer Input : register(b0)
{
    float limit = 0.45;
};

[numthreads(1, 1, 1)]
void Clear() { total[0] = 0; }

[numthreads(64, 1, 1)]
void Keep(uint3 id : SV_DispatchThreadID)
{
    kept[id.x] = -1;
    AllMemoryBarrierWithGroupSync();

    float value = values[id.x];
    bool keep = value > limit;

    // One lane takes the places for all lanes of its wave.
    uint count = WaveActiveCountBits(keep), first = 0;
    if (WaveIsFirstLane())
        InterlockedAdd(total[0], count, first);
    first = WaveReadLaneFirst(first);

    if (keep)
        kept[first + WavePrefixCountBits(keep)] = float2(value, id.x);
}
