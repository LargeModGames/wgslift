// The fast Fourier transform turns the spectrum into the
// surface: first every row, then every column. A group
// works on one of them in its shared memory.
#include "common.hlsli"

Texture2DArray<float4>   source : register(t0);
RWTexture2DArray<float4> result : register(u0);

groupshared float4 values[SIZE];  // two complex numbers

float4 turned(float4 v, float angle)
{
    float s, c;
    sincos(angle, s, c);
    return v * c + float4(-v.y, v.x, -v.w, v.z) * s;
}

template<bool Columns>
uint3 placeOf(uint at, uint3 group)
{
    return Columns ? uint3(group.y, at, group.z)
                   : uint3(at, group.y, group.z);
}

template<bool Columns>
void transform(uint3 group, uint thread)
{
    for (uint i = 2 * thread; i < 2 * thread + 2; i++)
        values[reversebits(i) >> 24] =
            source[placeOf<Columns>(i, group)];

    // Each round joins pairs of short transforms to one of
    // twice the length.
    for (uint span = 1; span < SIZE; span *= 2)
    {
        GroupMemoryBarrierWithGroupSync();
        uint step = thread & (span - 1);
        uint at = 2 * (thread - step) + step;
        float4 a = values[at],
            b = turned(values[at + span], Pi * step / span);
        values[at] = a + b;
        values[at + span] = a - b;
    }

    GroupMemoryBarrierWithGroupSync();
    for (uint j = 2 * thread; j < 2 * thread + 2; j++)
        result[placeOf<Columns>(j, group)] = values[j];
}

[numthreads(SIZE / 2, 1, 1)]
void Rows(uint3 group : SV_GroupID, uint thread : SV_GroupIndex) { transform<false>(group, thread); }

[numthreads(SIZE / 2, 1, 1)]
void Columns(uint3 group : SV_GroupID, uint thread : SV_GroupIndex) { transform<true>(group, thread); }
