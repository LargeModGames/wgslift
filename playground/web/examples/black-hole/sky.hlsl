// Puts the stars behind the gas, and takes the mean of the last frames.
#include "common.hlsli"

Texture2D<float4> light    : register(t0);
Texture2D<float4> escape   : register(t1);
Texture2D<float4> history  : register(t2);
Texture2D<float4> spectrum : register(t3);
Texture2D<float4> clouds   : register(t4);
SamplerState linearClamp   : register(s0);
SamplerState linearWrap    : register(s1);
RWTexture2D<float4> result : register(u0);

float3 random(uint3 v)
{
    v = v * 1664525u + 1013904223u;
    v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
    v ^= v >> 16;
    v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
    return (v >> 8) * exp2(-24);
}

// The part of the sky that one pixel sees: a direction, and how far it moves from this
// pixel to the next ones. Near the hole that is far, because the light paths spread.
struct Footprint
{
    float3 direction;
    float3 dx;
    float3 dy;

    float area() { return max(length(cross(dx, dy)), 1e-10); }

    // The pixels from here to a star: the inverse of the map from pixels to directions.
    float2 pixelsTo(float3 star)
    {
        float3 away = star - direction;
        float3 g = float3(dot(dx, dx), dot(dx, dy), dot(dy, dy));
        float2 b = float2(dot(dx, away), dot(dy, away));
        return float2(g.z * b.x - g.y * b.y, g.x * b.y - g.y * b.x) / (area() * area());
    }

    // How much larger than without the hole a star is here.
    float magnification()
    {
        float pixel = 2 * zoom / resolution.x;
        return pixel * pixel / area();
    }

    // The axes in another order, so that x points to the nearest side of a cube.
    Footprint facing(uint axis)
    {
        Footprint f = this;
        if (axis == 1) { f.direction = direction.yzx; f.dx = dx.yzx; f.dy = dy.yzx; }
        if (axis == 2) { f.direction = direction.zxy; f.dx = dx.zxy; f.dy = dy.zxy; }
        return f;
    }
};

// One star in each cell of a grid on the sides of a cube. A star is a point: however the
// hole bends the sky, it stays one pixel wide and only its brightness changes.
float3 stars(Footprint pixel, float cells, float brightness)
{
    float3 a = abs(pixel.direction);
    uint axis = a.x > a.y && a.x > a.z ? 0 : a.y > a.z ? 1 : 2;
    Footprint f = pixel.facing(axis);
    float side = sign(f.direction.x);

    float2 at = (f.direction.yz / abs(f.direction.x) * 0.5 + 0.5) * cells;
    uint2 cell = (uint2)at;
    float3 place = random(uint3(cell, axis * 2 + (side > 0) + 16 * (uint)cells));
    float3 kind = random(uint3(cell, axis * 2 + (side > 0) + 16 * (uint)cells + 8));

    float2 q = (cell + 0.2 + 0.6 * place.xy) / cells * 2 - 1;
    float2 pixels = f.pixelsTo(normalize(float3(side, q)));
    float shape = exp(-1.3 * dot(pixels, pixels)) * min(f.magnification(), 5);
    float3 color = blackbody(spectrum, linearClamp, lerp(3400, 12000, kind.x * kind.x));
    return color * shape * brightness * pow(kind.y, 9);
}

// A faint band of far stars, with dust in front of it.
float3 band(float3 d)
{
    static const float3 Pole = normalize(float3(0.42, 0.80, -0.43));
    static const float3 Side = normalize(cross(Pole, float3(0, 0, 1)));
    float height = dot(d, Pole);
    float turn = atan2(dot(d, Side), dot(d, cross(Pole, Side))) / Tau;
    float4 wide = clouds.SampleLevel(linearWrap, float2(turn * 2, height * 1.1), 0);
    float4 fine = clouds.SampleLevel(linearWrap, float2(turn * 7, height * 3.1) + 0.06 * wide.xy, 0);

    float glow = exp(-9 * height * height) * pow(0.5 * wide.x + 0.5 * fine.x, 2) * 2.2;
    float lane = height + 0.22 * (wide.y - 0.5);
    float dust = exp(-90 * lane * lane) * smoothstep(0.30, 0.62, 0.45 * wide.z + 0.55 * fine.z);
    float3 color = lerp(float3(0.16, 0.30, 0.78), float3(0.62, 0.46, 0.52), saturate(1.6 * wide.w * fine.w + 0.5 * exp(-40 * lane * lane)));
    return color * glow * (1 - 0.85 * dust);
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= (uint2)resolution))
        return;
    int2 p = id.xy;
    float4 gas = light[p];
    float3 color = gas.rgb;

    float4 here = escape[p];
    float4 right = escape[p + int2(1, 0)], left = escape[p - int2(1, 0)];
    float4 down = escape[p + int2(0, 1)], up = escape[p - int2(0, 1)];
    if (gas.a > 0 && max(left.w, right.w) > 0 && max(up.w, down.w) > 0)
    {
        Footprint pixel;
        pixel.direction = here.xyz;
        pixel.dx = right.w > 0 ? right.xyz - here.xyz : here.xyz - left.xyz;
        pixel.dy = down.w > 0 ? down.xyz - here.xyz : here.xyz - up.xyz;
        float3 sky = 0.13 * band(here.xyz);
        sky += stars(pixel, 8, 60);
        sky += stars(pixel, 21, 7);
        sky += stars(pixel, 57, 1.1);
        sky += stars(pixel, 120, 0.3);
        color += gas.a * sky;
    }

    // A moving picture forgets old frames. A paused one takes the mean of all of them.
    float newest = max(1.0 / (framesStill + 1), delta > 0 ? 0.1 : 0);
    result[p] = float4(lerp(history[p].rgb, color, newest), 1);
}
