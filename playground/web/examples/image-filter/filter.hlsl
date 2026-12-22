// A picture becomes a painting: each pixel takes the mean of the calmest of four squares
// around it, so areas get flat and edges stay. Then a line goes along each edge.
Texture2D<float4> source : register(t0);
[[vk::image_format("rgba8")]]
RWTexture2D<float4> result : register(u0);

cbuffer Filter : register(b0)
{
    float brush = 5;
    float ink = 0.45;
    float color = 1.3;
};

float brightness(float3 c) { return dot(c, float3(0.2126, 0.7152, 0.0722)); }

float3 load(int2 at)
{
    int2 size;
    source.GetDimensions(size.x, size.y);
    return source[clamp(at, 0, size - 1)].rgb;
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    int2 here = id.xy;
    int radius = clamp((int)brush, 1, 8);
    float3 best = 0;
    float calm = 1e9;
    for (int corner = 0; corner < 4; corner++)
    {
        int2 way = int2(corner % 2, corner / 2) * 2 - 1;
        float3 sum = 0, squares = 0;
        for (int y = 0; y <= radius; y++)
            for (int x = 0; x <= radius; x++)
            {
                float3 c = load(here + way * int2(x, y));
                sum += c;
                squares += c * c;
            }
        int count = (radius + 1) * (radius + 1);
        float3 mean = sum / count;
        float spread = dot(squares / count - mean * mean, 1);
        if (spread < calm)
        {
            calm = spread;
            best = mean;
        }
    }

    // The Sobel operator finds the edges.
    static const float Weights[3] = { 1, 2, 1 };
    float2 edge = 0;
    for (int i = -1; i <= 1; i++)
        edge += Weights[i + 1] * float2(
            brightness(load(here + int2(2, 2 * i))) - brightness(load(here + int2(-2, 2 * i))),
            brightness(load(here + int2(2 * i, 2))) - brightness(load(here + int2(2 * i, -2))));

    best = lerp(brightness(best), best, color);
    best *= 1 - saturate(smoothstep(0.15, 0.8, length(edge)) * ink * 2);
    result[id.xy] = float4(best, 1);
}
