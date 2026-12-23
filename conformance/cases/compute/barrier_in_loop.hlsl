//! # Barriers inside of loops, directly and in a function, with the loop limit of wgslift.
//! compute 4
//! loops 200
//! buffer source: uint[64] = random(7,0,100)
//! output sums: uint[64] = 0
//! output sorted: uint[64] = 0
StructuredBuffer<uint> source : register(t0);
RWStructuredBuffer<uint> sums : register(u0);
RWStructuredBuffer<uint> sorted : register(u1);
groupshared uint values[2][16];
groupshared uint keys[16];

void exchange(uint i, uint odd) {
    uint low = i - ((i + odd) & 1);
    uint a = low < 16 && low + 1 < 16 ? keys[low] : keys[i];
    uint b = low < 16 && low + 1 < 16 ? keys[low + 1] : keys[i];
    GroupMemoryBarrierWithGroupSync();
    keys[i] = i == low ? min(a, b) : max(a, b);
    GroupMemoryBarrierWithGroupSync();
}

[numthreads(16, 1, 1)]
void main(uint3 id : SV_DispatchThreadID, uint i : SV_GroupIndex) {
    values[0][i] = source[id.x];
    keys[i] = source[id.x];
    GroupMemoryBarrierWithGroupSync();
    uint from = 0;
    for (uint step = 1; step < 16; step *= 2) {
        uint sum = values[from][i];
        if (i >= step) sum += values[from][i - step];
        values[1 - from][i] = sum;
        from = 1 - from;
        GroupMemoryBarrierWithGroupSync();
    }
    sums[id.x] = values[from][i];
    for (uint turn = 0; turn < 16; turn++) exchange(i, turn & 1);
    sorted[id.x] = keys[i];
}
