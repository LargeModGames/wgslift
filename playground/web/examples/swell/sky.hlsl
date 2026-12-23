// The picture of the sky for the reflections, and the one behind the sea.
#include "common.hlsli"
#include "sky.hlsli"

RWTexture2D<float4> result : register(u0);

[numthreads(8, 8, 1)]
void Reflected(uint3 id : SV_DispatchThreadID)
{
    float2 size;
    result.GetDimensions(size.x, size.y);
    float2 uv = (id.xy + 0.5) / size;
    float4 cloud = clouds(skyDirection(uv), Tau / size.x);
    result[id.xy] = float4(clear.SampleLevel(linearSky, uv, 0).rgb * cloud.a + cloud.rgb, 1);
}

float4 Behind(float4 position : SV_Position, float2 uv : TEXCOORD0) : SV_Target
{
    float2 screen = (uv * 2 - 1) * float2(1, -resolution.y / resolution.x) * zoom;
    float3 d = normalize(mul(float3(screen, 1), camera));
    d.y = max(d.y, 0);
    float3 sun = sunDirection();
    float4 cloud = clouds(d, 2 * zoom / resolution.x);

    // The sun is half a degree wide, and darker at its edge.
    float off = length(cross(d, sun)) / 0.0050;
    float disc = dot(d, sun) > 0 ? sqrt(saturate(1 - off * off)) : 0;
    float3 light = clear.SampleLevel(linearSky, skyUv(d), 0).rgb;
    light += sunlight(0.01, d.y) * 60 * pow(disc, 0.6);
    return float4(light * cloud.a + cloud.rgb, 1);
}

// The next smaller copy of a table.
Texture2D<float4> larger : register(t0);

float4 Smaller(float4 position : SV_Position, float2 uv : TEXCOORD0) : SV_Target
{
    return larger.SampleLevel(linearClamp, uv, 0);
}
