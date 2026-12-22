// The product of two matrices that are stored row by row: one thread for each element of the result.

cbuffer Params : register(b0)
{
    uint g_rows;
    uint g_inner;
    uint g_columns;
};

StructuredBuffer<float>   g_left   : register(t0);
StructuredBuffer<float>   g_right  : register(t1);
RWStructuredBuffer<float> g_result : register(u0);

[numthreads(8, 8, 1)]
void csMultiply(uint3 id : SV_DispatchThreadID)
{
    if (id.x >= g_columns || id.y >= g_rows)
        return;
    float sum = 0;
    for (uint i = 0; i < g_inner; i++)
        sum += g_left[id.y * g_inner + i] * g_right[i * g_columns + id.x];
    g_result[id.y * g_columns + id.x] = sum;
}
