// A radix sort of key and value pairs, 4 bits of the key in each pass, from the lowest to the highest.
// csCount counts the digits of each block, csReduce and csScan turn the counts into places, csScatter moves the pairs.

#define BLOCK 256
#define DIGITS 16
#define WORDS (BLOCK / 32)

struct Pair
{
    uint key;
    uint value;
};

cbuffer Params : register(b0)
{
    uint g_count;
    uint g_shift;
    uint g_blocks;
};

StructuredBuffer<Pair>   g_in     : register(t0);
RWStructuredBuffer<Pair> g_out    : register(u0);
RWStructuredBuffer<uint> g_counts : register(u1); // by digit, then by block
RWStructuredBuffer<uint> g_sums   : register(u2); // the sum of each block of g_counts

groupshared uint gs_counts[DIGITS];
groupshared uint gs_scan[BLOCK];
groupshared uint gs_masks[DIGITS][WORDS]; // which threads of the block have the digit

uint digitOf(Pair pair)
{
    return (pair.key >> g_shift) & (DIGITS - 1);
}

uint bitCount(uint bits)
{
    bits -= (bits >> 1) & 0x55555555;
    bits = (bits & 0x33333333) + ((bits >> 2) & 0x33333333);
    bits = (bits + (bits >> 4)) & 0x0f0f0f0f;
    return (bits * 0x01010101) >> 24;
}

[numthreads(BLOCK, 1, 1)]
void csCount(uint3 id : SV_DispatchThreadID, uint3 block : SV_GroupID, uint index : SV_GroupIndex)
{
    if (index < DIGITS)
        gs_counts[index] = 0;
    GroupMemoryBarrierWithGroupSync();
    if (id.x < g_count)
        InterlockedAdd(gs_counts[digitOf(g_in[id.x])], 1);
    GroupMemoryBarrierWithGroupSync();
    if (index < DIGITS)
        g_counts[index * g_blocks + block.x] = gs_counts[index];
}

[numthreads(BLOCK, 1, 1)]
void csReduce(uint3 id : SV_DispatchThreadID, uint3 block : SV_GroupID, uint index : SV_GroupIndex)
{
    if (index == 0)
        gs_counts[0] = 0;
    GroupMemoryBarrierWithGroupSync();
    if (id.x < g_count)
        InterlockedAdd(gs_counts[0], g_counts[id.x]);
    GroupMemoryBarrierWithGroupSync();
    if (index == 0)
        g_sums[block.x] = gs_counts[0];
}

// Replaces each count by the sum of all counts before it. g_sums already has the sums before each block.
[numthreads(BLOCK, 1, 1)]
void csScan(uint3 id : SV_DispatchThreadID, uint3 block : SV_GroupID, uint index : SV_GroupIndex)
{
    uint value = id.x < g_count ? g_counts[id.x] : 0;
    gs_scan[index] = value;
    for (uint step = 1; step < BLOCK; step <<= 1)
    {
        GroupMemoryBarrierWithGroupSync();
        if (index & step)
            gs_scan[index] += gs_scan[(index | (step - 1)) - step];
    }
    if (id.x < g_count)
        g_counts[id.x] = g_sums[block.x] + gs_scan[index] - value;
}

[numthreads(BLOCK, 1, 1)]
void csScatter(uint3 id : SV_DispatchThreadID, uint3 block : SV_GroupID, uint index : SV_GroupIndex)
{
    if (index < DIGITS * WORDS)
        gs_masks[index / WORDS][index % WORDS] = 0;
    GroupMemoryBarrierWithGroupSync();
    Pair pair = g_in[id.x];
    uint digit = digitOf(pair);
    uint word = index / 32, bit = 1u << (index % 32);
    if (id.x < g_count)
        InterlockedOr(gs_masks[digit][word], bit);
    GroupMemoryBarrierWithGroupSync();
    if (id.x >= g_count)
        return;
    uint rank = bitCount(gs_masks[digit][word] & (bit - 1));
    for (uint i = 0; i < word; i++)
        rank += bitCount(gs_masks[digit][i]);
    g_out[g_counts[digit * g_blocks + block.x] + rank] = pair;
}
