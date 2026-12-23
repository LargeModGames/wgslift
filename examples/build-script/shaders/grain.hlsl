#include "noise.hlsli"

cbuffer Settings : register(b0) {
    float strength;
    uint frame;
};

Texture2D<float4> image : register(t0);

float4 main(float4 position : SV_Position) : SV_Target {
    uint2 pixel = uint2(position.xy);
    float grain = hash(pixel + frame * 7919u) - 0.5;
    return image.Load(uint3(pixel, 0)) + grain * strength;
}
