// The values, and a picture of both buffers.
cbuffer Frame : register(b0)
{
    float  time;
    float2 resolution;
};

RWStructuredBuffer<float> written : register(u0);

[numthreads(64, 1, 1)]
void Fill(uint3 id : SV_DispatchThreadID)
{
    float x = id.x * 0.21;
    written[id.x] = 0.5 + 0.27 * sin(x + time * 0.5) + 0.21 * sin(2.7 * x - time * 0.33);
}

StructuredBuffer<float>  values : register(t0);
StructuredBuffer<float2> kept   : register(t1);

cbuffer Input : register(b1)
{
    float limit = 0.45;
};

float3 colorOf(float place)
{
    return 0.5 + 0.45 * cos(6.2831853 * (place / 64 * 0.8 + float3(0.02, 0.32, 0.60)));
}

float bar(float2 p, float height, float2 pixel)
{
    float side = 0.5 - abs(frac(p.x) - 0.5) - 0.12;
    return saturate(side / pixel.x + 0.5) * saturate((height - p.y) / pixel.y + 0.5) * step(0, p.y);
}

float4 Chart(float4 position : SV_Position, float2 uv : TEXCOORD0) : SV_Target
{
    float3 color = lerp(float3(0.020, 0.026, 0.040), float3(0.036, 0.046, 0.070), uv.y);
    bool above = uv.y < 0.5;
    float2 p = float2((uv.x - 0.05) / 0.9, ((above ? 0.47 : 0.93) - uv.y) / 0.38);
    float2 pixel = float2(64 / 0.9, 1 / 0.38) / resolution;
    if (p.x >= 0 && p.x < 1)
    {
        uint index = (uint)(p.x * 64);
        float2 item = above ? float2(values[index], index) : kept[index];
        float inside = bar(float2(p.x * 64, p.y), item.x, pixel);
        float3 fill = item.x > limit ? pow(colorOf(item.y), 2.2) : 0.10;
        color = lerp(color, fill * (0.55 + 0.6 * p.y), inside);
        if (above)
            color += 0.5 * saturate(1 - abs(p.y - limit) / pixel.y);
    }
    return float4(pow(color, 1 / 2.2), 1);
}
