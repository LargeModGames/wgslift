// 300,000 stars. A compute shader moves them, and each is a
// small square that adds its light to the picture.
#include "common.hlsli"

struct Star
{
    float3 place;
    float  light;
    uint   color;   // 8 bits each for red, green and blue
};

RWStructuredBuffer<Star> moved : register(u0);
StructuredBuffer<Star>   stars : register(t0);

float4 random(uint4 v)
{
    v = v * 1664525u + 1013904223u;
    v += v.yzxy * v.wxyz;
    v ^= v >> 16;
    v += v.yzxy * v.wxyz;
    return ((v >> 8) + 0.5) * exp2(-24);
}

uint pack(float3 color)
{
    uint3 bytes = (uint3)(saturate(color) * 255 + 0.5);
    return bytes.x | bytes.y << 8 | bytes.z << 16;
}

float3 unpack(uint color)
{
    return (uint3(color, color >> 8, color >> 16) & 255)
        / 255.0;
}

[numthreads(64, 1, 1)]
void Move(uint3 id : SV_DispatchThreadID)
{
    float4 a = random(uint4(id.x, 1, 2, 3)),
        b = random(uint4(id.x, 5, 6, 7));

    // More stars inside than outside. All have the same
    // speed, so the inner ones turn faster.
    float r = 0.05 - 0.36 * log(a.x * a.y);
    float angle = Tau * a.z
        - 0.16 * turning * time / (r + 0.12);
    float2 place = r * float2(cos(angle), sin(angle));

    // The wave pushes them together in the arms.
    float phase = phaseOf(place, r);
    float pushed = 0.75 * smoothstep(0.1, 0.4, r) / arms;
    angle -= pushed * sin(phase);
    place = r * float2(cos(angle), sin(angle));
    float arm = 0.5 + 0.5 * cos(phaseOf(place, r));

    Star star;
    star.place = float3(place.x, (b.x - b.y) * (0.03 + 0.05 * exp(-r / 0.12)), place.y);

    // Few are bright, and the bright ones are blue and near the arms.
    float bright = pow(b.z, 45) * lerp(0.2, 1, arm * arm);
    float3 old = lerp(float3(1.0, 0.62, 0.36), float3(1.0, 0.86, 0.70), a.w);
    float3 color = lerp(old, float3(0.52, 0.70, 1.0), saturate(young * arm * smoothstep(0.12, 0.4, r) * (0.35 + 1.5 * b.w)));
    star.light = (0.035 + 0.12 * pow(b.z, 6) + 3.5 * bright) * smoothstep(1.75, 1.2, r);
    star.color = pack(color);

    // Dust hides a part of those behind it.
    star.light *= exp(-(star.place.y * eye.y > 0 ? 0.35 : 1.6) * dustAt(place));
    moved[id.x] = star;
}

struct Corner
{
    float4 position : SV_Position;
    float2 at       : AT;
    nointerpolation float3 light : LIGHT;
};

Corner Quad(uint corner : SV_VertexID, uint index : SV_InstanceID)
{
    Star star = stars[index];
    float3 seen = mul(camera, star.place - eye);
    float pixel = 2 * zoom * seen.z / resolution.x;  // the size of a pixel there

    // A bright star is a little larger. No star is smaller than a pixel, and it gets less
    // light then.
    float want = 0.0009 * (1 + saturate(star.light));
    float size = max(want, 1.1 * pixel);
    float2 at = float2(corner & 1, corner >> 1) * 2 - 1;

    Corner c;
    c.position = float4((seen.xy + at * size * 1.8) / zoom * float2(1, resolution.x / resolution.y), 0, seen.z);
    c.at = at * 1.8;
    c.light = unpack(star.color) * star.light * pow(want / size, 2) * 1.6 * (seen.z > 0.05);
    return c;
}

float4 Point(Corner c) : SV_Target
{
    return float4(c.light * exp(-2 * dot(c.at, c.at)), 0);
}
