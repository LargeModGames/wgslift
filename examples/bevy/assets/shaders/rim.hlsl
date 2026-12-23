#include "common.hlsli"

cbuffer Rim : register(b0) {
    float4 color;
    float4 rim;
};

float4 main(Varying v) : SV_Target {
    // The faces that point away from the light get the color of the rim.
    float light = saturate(dot(normalize(v.normal), normalize(float3(1, 2, 3))));
    return lerp(rim, color, light);
}
