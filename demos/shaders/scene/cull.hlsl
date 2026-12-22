#include "common.hlsli"

StructuredBuffer<Light>  g_lights     : register(t4);
RWStructuredBuffer<uint> g_tileLights : register(u0);

groupshared uint gs_mask[LIGHT_WORDS];

float planeDistance(float4 plane, float3 p)
{
    return dot(plane, float4(p, 1)) / length(plane.xyz);
}

// One group for each tile, one thread for each light: a bit is set when the light reaches the frustum of the tile.
[numthreads(MAX_LIGHTS, 1, 1)]
void csCull(uint3 tile : SV_GroupID, uint index : SV_GroupIndex)
{
    if (index < LIGHT_WORDS)
        gs_mask[index] = 0;
    GroupMemoryBarrierWithGroupSync();

    if (index < g_lightCount)
    {
        Light light = g_lights[index];
        float3 center = light.center(g_time);
        float2 low = tile.xy * TILE_SIZE / g_viewport * float2(2, -2) + float2(-1, 1);
        float2 high = (tile.xy + 1) * TILE_SIZE / g_viewport * float2(2, -2) + float2(-1, 1);
        float4 w = g_viewProj[3];
        float4 planes[5] = {
            g_viewProj[0] - low.x * w, high.x * w - g_viewProj[0],
            low.y * w - g_viewProj[1], g_viewProj[1] - high.y * w, w
        };
        bool visible = true;
        for (int i = 0; i < 5; i++)
            visible = visible && planeDistance(planes[i], center) > -light.radius;
        if (visible)
            InterlockedOr(gs_mask[index / 32], 1u << (index % 32));
    }
    GroupMemoryBarrierWithGroupSync();

    if (index < LIGHT_WORDS)
        g_tileLights[(tile.y * g_tiles.x + tile.x) * LIGHT_WORDS + index] = gs_mask[index];
}
