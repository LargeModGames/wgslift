// Counts how often each brightness of red, green and blue is in a picture. Many threads
// add to the same counters, so the additions are atomic.
Texture2D<float4>   picture : register(t0);
RWByteAddressBuffer bins    : register(u0);

#include "common.hlsli"

[numthreads(64, 1, 1)]
void Clear(uint3 id : SV_DispatchThreadID)
{
    bins.Store3(id.x * 12, 0);
}

[numthreads(16, 16, 1)]
void Count(uint3 id : SV_DispatchThreadID)
{
    uint2 size;
    picture.GetDimensions(size.x, size.y);
    if (any(id.xy >= size))
        return;

    uint3 bin = (uint3)(adjust(picture[id.xy].rgb) * (Bins - 1) + 0.5);
    [unroll] for (uint channel = 0; channel < 3; channel++)
        bins.InterlockedAdd(4 * (3 * bin[channel] + channel), 1);
}
