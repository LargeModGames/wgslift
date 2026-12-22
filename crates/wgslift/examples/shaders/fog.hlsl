#include <camera.hlsli>
#include "varying.hlsli"

cbuffer Fog : register(b1) {
    float3 fog_color;
    float density;
};

Texture2D<float4> albedo : register(t0);
SamplerState linear_wrap : register(s0);

Varying vs(float3 position : POSITION, float2 uv : TEXCOORD0) {
    Varying v;
    v.position = mul(view_projection, float4(position, 1));
    v.uv = uv;
    v.depth = v.position.w;
    return v;
}

float4 ps(Varying v) : SV_Target {
    float4 color = albedo.Sample(linear_wrap, v.uv);
#ifdef FOG
    color.rgb = lerp(fog_color, color.rgb, exp(-density * v.depth));
#endif
    return color;
}
