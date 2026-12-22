// Shader model 6: each wave moves the values above the
// threshold together. This needs the feature `subgroups`.
StructuredBuffer<float> values : register(t0);
RWStructuredBuffer<float> kept : register(u0);
// The lanes, the kept values, the first and the last index.
RWStructuredBuffer<uint4> waves : register(u1);

float threshold;

[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    float value = values[id.x];
    bool keep = value > threshold;

    uint count = WaveActiveCountBits(keep);
    uint place = WavePrefixCountBits(keep);
    uint first = WaveActiveMin(id.x);
    uint last = WaveActiveMax(id.x);
    if (keep)
        kept[first + place] = value;

    if (WaveIsFirstLane())
        waves[first / WaveGetLaneCount()] = uint4(WaveGetLaneCount(), count, first, last);
}
