#include "common.hlsli"

#ifndef RADIUS
#define RADIUS 1
#endif

Texture2D<float4> image : register(t0);
SamplerState linear_clamp : register(s0);

// One triangle that covers the screen.
Varying vs(uint id : SV_VertexID) {
    Varying v;
    v.uv = float2((id << 1) & 2, id & 2);
    v.position = float4(v.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return v;
}

float4 ps(Varying v) : SV_Target {
    float4 color = image.Sample(linear_clamp, v.uv);
    float4 around = 0;
    [unroll] for (int i = -1; i <= 1; i += 2) {
        around += image.Sample(linear_clamp, v.uv + float2(i, 0) * RADIUS * texel);
        around += image.Sample(linear_clamp, v.uv + float2(0, i) * RADIUS * texel);
    }
    return color + (color - around / 4) * strength;
}
