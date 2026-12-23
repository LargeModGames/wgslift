// One axis of a separable filter with a symmetric kernel. The border texels repeat.

cbuffer Params : register(b0)
{
    int2  g_axis;
    int   g_radius;
    float g_weights[9];
};

Texture2D<float4>   g_in  : register(t0);
RWTexture2D<float4> g_out : register(u0);

[numthreads(8, 8, 1)]
void csFilter(uint3 id : SV_DispatchThreadID)
{
    uint2 size;
    g_in.GetDimensions(size.x, size.y);
    float4 sum = g_in[id.xy] * g_weights[0];
    for (int i = 1; i <= g_radius; i++)
    {
        int2 low = max(int2(id.xy) - i * g_axis, 0);
        int2 high = min(int2(id.xy) + i * g_axis, int2(size) - 1);
        sum += (g_in[low] + g_in[high]) * g_weights[i];
    }
    g_out[id.xy] = sum;
}
