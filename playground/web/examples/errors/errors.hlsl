// This shader has mistakes on purpose.
// Select a message to go to its place.
Texture2D image;
SamplerState linearClamp;

float4 blur(float2 uv, float2 step)
{
    float4 sum = 0;
    for (int i = -2; i <= 2; i++)
        sum += image.Sample(linearClamp, uv + i * stp);
    return sum / 5;
}

float4 main(float2 uv : TEXCOORD0) : SV_Target
{
    float3 weights = float3(0.3, 0.6);
    float4 color = blur(uv);
    return dot(color.rgb, weights) * float4(1, 0.9, 0.8, 1);
}
