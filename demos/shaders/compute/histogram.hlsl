// Counts the bytes of a buffer. A group counts 16 KiB in shared memory and then adds its bins to the result.

#define WORDS_PER_THREAD 16

cbuffer Params : register(b0)
{
    uint g_size;
};

ByteAddressBuffer   g_bytes : register(t0);
RWByteAddressBuffer g_bins  : register(u0);

groupshared uint gs_bins[256];

[numthreads(256, 1, 1)]
void csHistogram(uint3 id : SV_DispatchThreadID, uint index : SV_GroupIndex)
{
    gs_bins[index] = 0;
    GroupMemoryBarrierWithGroupSync();
    for (uint i = 0; i < WORDS_PER_THREAD; i++)
    {
        uint at = (id.x * WORDS_PER_THREAD + i) * 4;
        if (at >= g_size)
            break;
        uint word = g_bytes.Load(at);
        for (uint b = 0; b < min(g_size - at, 4); b++)
            InterlockedAdd(gs_bins[(word >> (b * 8)) & 255], 1);
    }
    GroupMemoryBarrierWithGroupSync();
    if (gs_bins[index] != 0)
        g_bins.InterlockedAdd(index * 4, gs_bins[index]);
}
