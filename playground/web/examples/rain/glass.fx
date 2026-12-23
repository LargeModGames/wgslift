// Every drop is a small lens that turns the street upside
// down. Between the drops is mist.
#include "common.fxh"

sampler2D city : register(s0) = sampler_state
{
    MinFilter = Linear; MagFilter = Linear;
    MipFilter = Linear;
    AddressU = Clamp; AddressV = Clamp;
};
sampler2D water : register(s1) = sampler_state
{
    MinFilter = Linear; MagFilter = Linear;
    AddressU = Clamp; AddressV = Clamp;
};

float bend;
float mist;
float exposure;

half3 toScreen(half3 x)
{
    // Bright lamps get paler, but they keep their color.
    half most = max(x.r, max(x.g, x.b));
    x = lerp(x, most, 0.35 * smoothstep(1.5, 8, most));
    return pow(1 - exp(-x), 0.56);
}

// The street through the mist: a wide and soft disc from a
// small copy of the picture.
half3 milky(float2 uv)
{
    half3 sum = 0;
    for (int i = 0; i < 24; i++)
    {
        float angle = 2.39996 * i,
            far = 0.065 * sqrt((i + 0.5) / 24);
        sum += tex2Dlod(city, float4(uv + far
            * float2(cos(angle) * 0.5625, sin(angle)),
            0, 3.5)).rgb;
    }
    return sum / 24;
}

float4 main(float2 uv : TEXCOORD0, float2 pixel : VPOS)
    : COLOR0
{
    float2 texel = resolution.zw;
    float4 here = tex2D(water, uv);
    float2 slope;
    slope.x = tex2D(water, uv + float2(texel.x, 0)).r
            - tex2D(water, uv - float2(texel.x, 0)).r;
    slope.y = tex2D(water, uv + float2(0, texel.y)).r
            - tex2D(water, uv - float2(0, texel.y)).r;
    // The height is stored 20 times too large.
    slope *= resolution.y / 40;

    // The glass: sharp where it is clear, and milky under
    // the mist.
    half clear = smoothstep(0.1, 0.8, here.g);
    half fog = mist * (1 - clear);
    half3 color = lerp(tex2Dlod(city, float4(uv, 0, 0.6)).rgb,
        milky(uv) * 0.9 + half3(0.002, 0.004, 0.008), fog);

    // The water: the picture behind it, upside down and small.
    half wet = smoothstep(0.0, 0.03, here.r);
    float steep = length(slope);
    float2 away = -slope * min(1, 2.2 / max(steep, 1e-3)) * bend;
    half3 seen = tex2Dlod(city, float4(uv + away * float2(0.17, 0.27), 0, 1.5)).rgb;
    seen *= 1.7 * lerp(1, 0.12, smoothstep(1.0, 3.2, steep));       // its edge is dark
    seen += 0.05 * smoothstep(0.2, 1.4, slope.y) * half3(0.5, 0.6, 0.8);   // and lit from the sky
    half3 toLamp = normalize(half3(-0.45, -0.65, 0.62));
    half3 normal = normalize(half3(-slope, 1));
    seen += pow(saturate(dot(normal, toLamp)), 90) * half3(1.0, 0.9, 0.75) * 0.9;
    color = lerp(color, seen, wet);

    float2 corner = uv - 0.5;
    color *= exposure * 2.6 * (1 - 1.1 * dot(corner, corner));
    float noise = frac(52.9829189 * frac(dot(pixel, float2(0.06711056, 0.00583715))));
    return float4(toScreen(color) + (noise - 0.5) / 255, 1);
}
