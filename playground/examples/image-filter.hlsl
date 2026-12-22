// An image filter: few colors, and a line at each edge.
Texture2D<float4> source : register(t0);
[[vk::image_format("rgba8")]]
RWTexture2D<float4> result : register(u0);

cbuffer Filter : register(b0)
{
    float ink;
    float levels;
};

float brightness(int2 at)
{
    int2 size;
    source.GetDimensions(size.x, size.y);
    return dot(source[clamp(at, 0, size - 1)].rgb, float3(0.3, 0.59, 0.11));
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    static const float3 weights = float3(1, 2, 1);

    // The Sobel operator.
    float2 edge = 0;
    for (int i = -1; i <= 1; i++)
    {
        int2 at = int2(id.xy);
        edge.x += weights[i + 1] * (brightness(at + int2(1, i)) - brightness(at + int2(-1, i)));
        edge.y += weights[i + 1] * (brightness(at + int2(i, 1)) - brightness(at + int2(i, -1)));
    }

    float steps = 2 + round(levels * 8);
    float3 color = round(source[id.xy].rgb * steps) / steps;
    color *= 1 - saturate(length(edge) * ink * 6);
    result[id.xy] = float4(color, 1);
}
