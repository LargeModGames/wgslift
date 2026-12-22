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
    float3x3 toGrey = float3x3(0.3, 0.6, 0.1, 0.3, 0.6, 0.1, 0.3, 0.6, 0.1);
    float4 color = blur(uv);
    return mul(toGrey, color.rg);
}
