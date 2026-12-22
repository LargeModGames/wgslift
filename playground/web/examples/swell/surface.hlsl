// From the result of the transform to what the picture needs.
#include "common.hlsli"

Texture2DArray<float4>   waves  : register(t0);
Texture2DArray<float4>   before : register(t1);
RWTexture2DArray<float4> after  : register(u0);

struct Water
{
    float3 moved;    // where a piece of the surface goes
    float2 slope;
    float  room;     // below 1 the surface is pressed together, below 0 it breaks

    static Water load(uint3 id)
    {
        float4 a = waves[uint3(id.xy, 2 * id.z)], b = waves[uint3(id.xy, 2 * id.z + 1)];
        float2 stretch = 1 + choppy * b.zw;
        Water w;
        w.moved = float3(choppy * a.x, a.z, choppy * a.y);
        w.slope = b.xy / max(stretch, 0.25);
        w.room = stretch.x * stretch.y - choppy * choppy * a.w * a.w;
        return w;
    }
};

// Foam comes where a wave breaks, and stays for some seconds.
[numthreads(8, 8, 1)]
void Foam(uint3 id : SV_DispatchThreadID)
{
    static const float Life[PIECES] = { 5, 2.5, 0.8 };
    float fresh = saturate((lerp(0.6, 0.95, foamy) - Water::load(id).room) * 2.5);
    after[id] = max(before[id].x * exp(-delta / Life[id.z]), fresh);
}

[numthreads(8, 8, 1)]
void Shape(uint3 id : SV_DispatchThreadID)
{
    after[id] = float4(Water::load(id).moved, 0);
}

// The square of the slope goes along: in a smaller copy, it tells how rough the water is
// between the points that are left.
[numthreads(8, 8, 1)]
void Slope(uint3 id : SV_DispatchThreadID)
{
    float2 slope = Water::load(id).slope;
    after[id] = float4(slope, dot(slope, slope), before[id].x);
}

// The next smaller copy.
[numthreads(8, 8, 1)]
void Smaller(uint3 id : SV_DispatchThreadID)
{
    float4 sum = 0;
    [unroll] for (uint i = 0; i < 4; i++)
        sum += before[uint3(2 * id.xy + uint2(i & 1, i >> 1), id.z)];
    after[id] = sum / 4;
}
