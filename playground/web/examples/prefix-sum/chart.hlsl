// The values for the sum, and a picture of both.
cbuffer Frame : register(b0)
{
    float  time;
    float2 resolution;
};

cbuffer Input : register(b1)
{
    float speed = 1;
    float peaks = 3;
};

RWStructuredBuffer<uint> written : register(u0);

[numthreads(64, 1, 1)]
void Fill(uint3 id : SV_DispatchThreadID)
{
    float x = (id.x + 0.5) / 64;
    float wave = 0.5 + 0.5 * sin(6.2831853 * (x * peaks - 0.15 * speed * time));
    written[id.x] = (uint)(1 + 98 * pow(wave, 3));
}

StructuredBuffer<uint> values : register(t0);
StructuredBuffer<uint> totals : register(t1);

// 1 inside of a bar from the ground up to `height`, soft at its edges.
float bar(float2 p, float height, float2 pixel)
{
    float side = 0.5 - abs(frac(p.x) - 0.5) - 0.12;
    return saturate(side / pixel.x + 0.5) * saturate((height - p.y) / pixel.y + 0.5) * step(0, p.y);
}

float4 Chart(float4 position : SV_Position, float2 uv : TEXCOORD0) : SV_Target
{
    float2 p = (float2(uv.x, 1 - uv.y) - float2(0.05, 0.08)) / float2(0.9, 0.84);
    float2 pixel = 1 / (resolution * float2(0.9, 0.84));
    float3 color = lerp(float3(0.020, 0.026, 0.040), float3(0.036, 0.046, 0.070), uv.y);
    if (p.x >= 0 && p.x < 1)
    {
        uint index = (uint)(p.x * 64);
        float2 place = float2(p.x * 64, p.y);
        float2 size = float2(pixel.x * 64, pixel.y);
        float total = (float)totals[index] / max(totals[63], 1u);
        float line_ = saturate(1.5 - abs(frac(p.y * 4 + 0.5) - 0.5) / (4 * pixel.y));
        color += 0.03 * line_ * (p.y > -0.01 && p.y < 1.01);
        color = lerp(color, lerp(float3(0.02, 0.14, 0.30), float3(0.10, 0.48, 0.80), p.y), bar(place, total, size));
        color = lerp(color, float3(1.0, 0.42, 0.10), bar(place, values[index] / 99.0 * 0.28, size));
    }
    return float4(pow(color, 1 / 2.2), 1);
}
