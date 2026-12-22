// HLSL 2021: structs with methods and a base.
// The distance to each shape gives the color.
struct Placed
{
    float2 center;
    float2 local(float2 p) { return p - center; }
};

struct Disc : Placed
{
    float radius;
    float distance(float2 p) { return length(local(p)) - radius; }
};

struct Box : Placed
{
    float2 size;
    float distance(float2 p)
    {
        float2 d = abs(local(p)) - size;
        return length(max(d, 0)) + min(max(d.x, d.y), 0);
    }
};

cbuffer Frame
{
    float  time;
    float2 resolution;
    float  blend;
};

float smoothUnion(float a, float b, float k)
{
    float h = saturate(0.5 + 0.5 * (b - a) / k);
    return lerp(b, a, h) - k * h * (1 - h);
}

float4 main(float4 position : SV_Position) : SV_Target
{
    float2 p = (position.xy * 2 - resolution) / resolution.y;

    Disc disc;
    disc.center = float2(cos(time) * 0.9, sin(time * 1.7) * 0.4);
    disc.radius = 0.35;
    Box box;
    box.center = float2(0, 0);
    box.size = float2(0.55, 0.3);

    float d = smoothUnion(disc.distance(p), box.distance(p), max(blend * 0.5, 0.001));
    float3 color = d < 0 ? float3(0.95, 0.55, 0.25) : float3(0.2, 0.45, 0.65);
    color *= 1 - exp(-6 * abs(d));
    color *= 0.85 + 0.15 * cos(120 * d);
    color = lerp(color, 1, 1 - smoothstep(0, 0.02, abs(d)));
    return float4(color, 1);
}
