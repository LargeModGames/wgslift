#ifndef COMMON_HLSLI
#define COMMON_HLSLI

#define PI 3.14159265
#define TILE_SIZE 16
#define MAX_LIGHTS 64
#define LIGHT_WORDS (MAX_LIGHTS / 32)
#define MAX_BONES 16

cbuffer PerFrame : register(b0)
{
    float4x4 g_viewProj;
    float4x4 g_invViewProj;
    float4x4 g_sunViewProj;
    float3   g_eye;
    float    g_time;
    float3   g_sunDirection;
    bool     g_shadows;
    float3   g_sunColor;
    uint     g_lightCount;
    uint2    g_tiles;
    float2   g_viewport;
    float3   g_ambientCube[6]; // +x, -x, +y, -y, +z, -z
};

cbuffer PerObject : register(b1)
{
    row_major float3x4 g_world;
    uint               g_objectId;
};

struct Light
{
    float3 position;
    float  radius;
    float3 color;
    float  speed;

    float3 center(float time)
    {
        float2 turn;
        sincos(time * speed, turn.y, turn.x);
        return float3(position.x * turn.x - position.z * turn.y, position.y,
                      position.x * turn.y + position.z * turn.x);
    }

    // Reaches 0 at the radius.
    float attenuation(float distance)
    {
        float edge = saturate(1.0 - pow(distance / radius, 4));
        return edge * edge / (distance * distance + 0.01);
    }
};

float luminance(float3 color)
{
    return dot(color, float3(0.2126, 0.7152, 0.0722));
}

// One triangle that covers the target.
float4 fullscreenTriangle(uint vertex, float depth)
{
    float2 corner = float2((vertex << 1) & 2, vertex & 2);
    return float4(corner * float2(2, -2) + float2(-1, 1), depth, 1);
}

#endif
