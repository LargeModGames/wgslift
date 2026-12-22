// Runs once: a floor of stones, as a texture of colours and one of normals.
RWTexture2D<float4> colors  : register(u0);
RWTexture2D<float4> normals : register(u1);

static const int Cells = 7;

float2 random(int2 cell)
{
    cell = (cell % Cells + Cells) % Cells;  // so that the texture repeats
    return frac(sin(float2(dot(cell, float2(127.1, 311.7)), dot(cell, float2(269.5, 183.3)))) * 43758.5453);
}

struct Stone
{
    float  height;
    float  gap;     // how far the next stone is
    float2 kind;

    static Stone at(float2 p)
    {
        Stone s;
        float2 nearest = 1e3;
        for (int y = -1; y <= 1; y++)
            for (int x = -1; x <= 1; x++)
            {
                int2 cell = (int2)floor(p) + int2(x, y);
                float2 kind = random(cell);
                float far = length(p - cell - 0.5 - 0.38 * (kind - 0.5) * 2);
                if (far < nearest.x)
                {
                    nearest = float2(far, nearest.x);
                    s.kind = kind;
                }
                else
                    nearest.y = min(nearest.y, far);
            }
        s.gap = nearest.y - nearest.x;
        float rough = 0.5 + 0.25 * sin(p.x * 31 + 4 * sin(p.y * 19)) * sin(p.y * 37 + 4 * sin(p.x * 23));
        s.height = 0.30 * (1 - exp(-7 * max(0, s.gap - 0.06))) * (0.8 + 0.4 * s.kind.x) + 0.012 * rough;
        return s;
    }
};

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    float2 size;
    colors.GetDimensions(size.x, size.y);
    float2 p = (id.xy + 0.5) / size * Cells;

    static const float Step = 0.008;
    Stone stone = Stone::at(p);
    float2 slope = float2(Stone::at(p + float2(Step, 0)).height, Stone::at(p + float2(0, Step)).height) - stone.height;
    normals[id.xy] = float4(normalize(float3(-slope / Step, 1)) * 0.5 + 0.5, 1);

    float3 color = lerp(float3(0.36, 0.33, 0.31), float3(0.52, 0.42, 0.33), stone.kind.x) * (0.75 + 0.5 * stone.kind.y);
    colors[id.xy] = float4(lerp(float3(0.10, 0.09, 0.08), color, smoothstep(0.04, 0.16, stone.gap)), 1);
}
