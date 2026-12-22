#include "common.hlsli"

#ifndef SKINNED
#define SKINNED 0
#endif
#ifndef INSTANCED
#define INSTANCED 0
#endif
#ifndef NORMAL_MAP
#define NORMAL_MAP 0
#endif

cbuffer Bones : register(b3)
{
    row_major float3x4 g_bones[MAX_BONES];
};

struct VertexIn
{
    float3 position : POSITION;
    float3 normal   : NORMAL;
    float4 tangent  : TANGENT;
    float2 uv       : TEXCOORD0;
#if SKINNED
    uint4  bones    : BLENDINDICES;
    float4 weights  : BLENDWEIGHT;
#endif
#if INSTANCED
    row_major float3x4 instance : INSTANCE;
    uint               index    : SV_InstanceID;
#endif

    float3x4 toWorld()
    {
#if SKINNED
        float3x4 skin = 0;
        for (int i = 0; i < 4; i++)
            skin += g_bones[bones[i]] * weights[i];
        return skin;
#elif INSTANCED
        return instance;
#else
        return g_world;
#endif
    }
};

struct Varyings
{
    float4 position : SV_Position;
    float3 world    : TEXCOORD0;
    float2 uv       : TEXCOORD1;
    float3 normal   : NORMAL;
    float4 tangent  : TANGENT;
    nointerpolation uint id : OBJECT_ID;
};

Varyings vsMain(VertexIn input)
{
    float3x4 world = input.toWorld();
    Varyings output;
    output.world = mul(world, float4(input.position, 1));
    output.position = mul(g_viewProj, float4(output.world, 1));
    output.uv = input.uv;
    output.normal = mul((float3x3)world, input.normal);
    output.tangent = float4(mul((float3x3)world, input.tangent.xyz), input.tangent.w);
    output.id = g_objectId;
#if INSTANCED
    output.id += input.index;
#endif
    return output;
}

float4 vsShadow(VertexIn input) : SV_Position
{
    float3 world = mul(input.toWorld(), float4(input.position, 1));
    return mul(g_sunViewProj, float4(world, 1));
}

cbuffer Material : register(b2)
{
    float3 g_tint      : packoffset(c0);
    float  g_roughness : packoffset(c0.w);
    float  g_metalness : packoffset(c1.x);
    bool   g_checker   : packoffset(c1.y);
    float2 g_uvScale   : packoffset(c1.z);
    uint   g_layer     : packoffset(c2);
};

Texture2DArray          g_albedo       : register(t0);
Texture2DArray          g_surface      : register(t1); // normal in xy, roughness, occlusion
TextureCube             g_sky          : register(t2);
Texture2D               g_shadowMap    : register(t3);
StructuredBuffer<Light> g_lights       : register(t4);
StructuredBuffer<uint>  g_tileLights   : register(t5);
SamplerState            g_linearWrap   : register(s0);
SamplerComparisonState  g_shadowSampler : register(s1);

struct Surface
{
    float3 diffuse;
    float3 f0;
    float3 normal;
    float3 view;
    float  alpha;
    float  nv;

    float3 fresnel(float cosine)
    {
        return f0 + (1 - f0) * pow(1 - cosine, 5);
    }

    // GGX with the height-correlated Smith visibility, times the cosine.
    float3 reflectance(float3 light)
    {
        float3 h = normalize(light + view);
        float nl = saturate(dot(normal, light));
        float nh = saturate(dot(normal, h));
        float a2 = alpha * alpha;
        float d = (nh * a2 - nh) * nh + 1;
        float distribution = a2 / (PI * d * d);
        float visibility = 0.5 / max(nl * sqrt(nv * nv * (1 - a2) + a2) + nv * sqrt(nl * nl * (1 - a2) + a2), 1e-4);
        float3 f = fresnel(saturate(dot(view, h)));
        return ((1 - f) * diffuse / PI + f * distribution * visibility) * nl;
    }
};

float sunVisibility(float3 world, float3 normal)
{
    if (!g_shadows)
        return 1;
    float3 p = mul(g_sunViewProj, float4(world + normal * 0.03, 1)).xyz;
    if (any(abs(p.xy) > 1))
        return 1;
    float2 size;
    g_shadowMap.GetDimensions(size.x, size.y);
    float2 uv = p.xy * float2(0.5, -0.5) + 0.5;
    float sum = 0;
    [unroll] for (int y = -1; y <= 1; y++)
        [unroll] for (int x = -1; x <= 1; x++)
            sum += g_shadowMap.SampleCmpLevelZero(g_shadowSampler, uv + float2(x, y) / size, min(p.z, 1));
    return sum / 9;
}

float3 ambient(float3 n)
{
    float3 weight = n * n;
    int3 side = n < 0;
    return weight.x * g_ambientCube[side.x] + weight.y * g_ambientCube[side.y + 2] + weight.z * g_ambientCube[side.z + 4];
}

struct PixelOut
{
    float4 color : SV_Target0;
    uint   id    : SV_Target1;
};

PixelOut psMain(Varyings input)
{
    float3 uv = float3(input.uv * g_uvScale, g_layer);
    float3 albedo = g_albedo.Sample(g_linearWrap, uv).rgb * g_tint;
    float4 detail = g_surface.Sample(g_linearWrap, uv);
    float3 normal = normalize(input.normal);
#if NORMAL_MAP
    float3 bump = float3(detail.xy * 2 - 1, 0);
    bump.z = sqrt(saturate(1 - dot(bump.xy, bump.xy)));
    float3 tangent = normalize(input.tangent.xyz - normal * dot(normal, input.tangent.xyz));
    float3x3 frame = float3x3(tangent, cross(normal, tangent) * input.tangent.w, normal);
    normal = normalize(mul(bump, frame));
#endif
    if (g_checker)
    {
        int2 cell = floor(input.world.xz);
        albedo *= (cell.x + cell.y) & 1 ? 0.6 : 1.0;
    }

    float roughness = clamp(g_roughness * detail.z, 0.05, 1);
    Surface surface;
    surface.diffuse = albedo * (1 - g_metalness);
    surface.f0 = lerp(0.04, albedo, g_metalness);
    surface.normal = normal;
    surface.view = normalize(g_eye - input.world);
    surface.alpha = roughness * roughness;
    surface.nv = saturate(dot(normal, surface.view)) + 1e-3;

    float3 color = surface.reflectance(g_sunDirection) * g_sunColor * sunVisibility(input.world, normal);

    uint2 tile = uint2(input.position.xy) / TILE_SIZE;
    uint first = (tile.y * g_tiles.x + tile.x) * LIGHT_WORDS;
    for (uint i = 0; i < g_lightCount; i++)
    {
        if (!(g_tileLights[first + i / 32] >> (i % 32) & 1))
            continue;
        Light light = g_lights[i];
        float3 toLight = light.center(g_time) - input.world;
        float distance = length(toLight);
        if (distance < light.radius)
            color += surface.reflectance(toLight / distance) * light.color * light.attenuation(distance);
    }

    uint2 skySize;
    uint skyLevels;
    g_sky.GetDimensions(0, skySize.x, skySize.y, skyLevels);
    float3 mirror = g_sky.SampleLevel(g_linearWrap, reflect(-surface.view, normal), roughness * (skyLevels - 1)).rgb;
    float3 bounce = ambient(normal) * surface.diffuse + mirror * surface.fresnel(surface.nv) * (1 - 0.7 * roughness);
    color += bounce * detail.w;

    PixelOut output;
    output.color = float4(color, 1);
    output.id = input.id;
    return output;
}
