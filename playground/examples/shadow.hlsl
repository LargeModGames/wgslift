// Direct3D 11: a shadow map, a comparison sampler and
// a filter of 5 x 5 texels.
Texture2D<float> shadowMap : register(t1);
SamplerComparisonState shadowSampler : register(s1);

float2 mouse;
float receiverDepth;
float softness;

float visibility(float2 uv, float depth)
{
    uint2 size;
    shadowMap.GetDimensions(size.x, size.y);
    float2 texel = softness * 4 / size;

    float sum = 0;
    for (int y = -2; y <= 2; y++)
        for (int x = -2; x <= 2; x++)
            sum += shadowMap.SampleCmpLevelZero(shadowSampler, uv + float2(x, y) * texel, depth);
    return sum / 25;
}

float4 main(float4 position : SV_Position, float2 uv : TEXCOORD0) : SV_Target
{
    float2 shift = (uv - mouse) * 0.15;
    float light = visibility(uv + shift, receiverDepth);
    float3 ground = lerp(float3(0.33, 0.42, 0.36), float3(0.42, 0.5, 0.4),
                         fmod(floor(uv.x * 16) + floor(uv.y * 9), 2));
    return float4(ground * lerp(0.25, 1.6, light), 1);
}
