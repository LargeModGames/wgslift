// A shadow map: the first pass draws the depth of the scene as the light sees it, and the
// second pass compares each point with it.
cbuffer Frame : register(b0)
{
    float4x4 viewProjection;
    float3   eye;
    float    time;
};

cbuffer Light : register(b1)
{
    float softness = 0.35;
    float height = 42;    // degrees
};

Texture2D<float> shadowMap : register(t0);
SamplerComparisonState shadowSampler : register(s0);

static const float Reach = 4.2;

// The rows of a turn that looks along the light.
float3x3 lightTurn()
{
    float2 angle = float2(0.35 * time + 0.6, radians(height));
    float3 ahead = -float3(cos(angle.x) * cos(angle.y), sin(angle.y), sin(angle.x) * cos(angle.y));
    float3 right = normalize(cross(float3(0, 1, 0), ahead));
    return float3x3(right, cross(ahead, right), ahead);
}

float3 toLight(float3 world)
{
    float3 p = mul(lightTurn(), world) / Reach;
    return float3(p.xy, 0.5 + 0.5 * p.z);
}

// Cube 0 is the ground. The others turn in a ring.
void place(uint cube, inout float3 position, inout float3 normal)
{
    if (cube == 0)
    {
        position = position * float3(60, 0.2, 60) - float3(0, 0.2, 0);
        normal = float3(0, 1, 0);
        return;
    }
    float phase = cube * 0.7853982 + 0.2 * time;
    float s, c;
    sincos(phase + 0.5 * time, s, c);
    float3x3 turn = mul(float3x3(c, 0, s, 0, 1, 0, -s, 0, c), float3x3(1, 0, 0, 0, 0.8, -0.6, 0, 0.6, 0.8));
    float size = cube == 9 ? 0.62 : 0.30;
    float3 middle = cube == 9 ? float3(0, 1.05, 0)
        : float3(1.75 * cos(phase), 0.75 + 0.3 * sin(time + cube * 2), 1.75 * sin(phase));
    position = mul(turn, position) * size + middle;
    normal = mul(turn, normal);
}

float4 Depth(float3 position : POSITION, float3 normal : NORMAL, uint cube : SV_InstanceID) : SV_Position
{
    place(cube, position, normal);
    return float4(toLight(position), 1);
}

struct Corner
{
    float4 position : SV_Position;
    float3 world    : TEXCOORD0;
    float3 normal   : TEXCOORD1;
    nointerpolation uint cube : TEXCOORD2;
};

Corner Vertex(float3 position : POSITION, float3 normal : NORMAL, uint cube : SV_InstanceID)
{
    Corner corner;
    place(cube, position, normal);
    corner.position = mul(viewProjection, float4(position, 1));
    corner.world = position;
    corner.normal = normal;
    corner.cube = cube;
    return corner;
}

// How much of the light arrives: the mean of 16 comparisons on a disc that turns from
// pixel to pixel.
float visibility(float3 world, float2 pixel)
{
    float3 p = toLight(world);
    float2 uv = p.xy * float2(0.5, -0.5) + 0.5;
    float turn = 6.2831853 * frac(52.9829189 * frac(dot(pixel, float2(0.06711056, 0.00583715))));
    float sum = 0;
    for (int i = 0; i < 16; i++)
    {
        float angle = 2.39996 * i + turn;
        float2 at = uv + 0.05 * softness * sqrt((i + 0.5) / 16) * float2(cos(angle), sin(angle));
        sum += shadowMap.SampleCmpLevelZero(shadowSampler, at, p.z - 0.004 - 0.012 * softness);
    }
    return any(abs(p.xy) > 0.98) || p.z > 1 ? 1 : sum / 16;
}

float4 Pixel(Corner corner) : SV_Target
{
    float3 sun = -lightTurn()[2], n = normalize(corner.normal), v = normalize(eye - corner.world);
    float light = saturate(dot(n, sun)) * visibility(corner.world + 0.02 * n, corner.position.xy);

    float2 tile = abs(frac(corner.world.xz) - 0.5);
    float3 color = lerp(float3(0.30, 0.31, 0.33), 0.40, smoothstep(0.49, 0.48, max(tile.x, tile.y)));
    if (corner.cube > 0)
        color = 0.45 + 0.45 * cos(corner.cube * 0.7853982 + float3(0, 2.1, 4.2));
    if (corner.cube == 9)
        color = float3(0.85, 0.82, 0.76);

    float near = corner.cube == 0 ? 1 - 0.5 * exp(-0.6 * dot(corner.world.xz, corner.world.xz)) : 0.75 + 0.25 * n.y;
    float3 lit = color * (light * float3(2.1, 1.85, 1.5) + near * float3(0.20, 0.25, 0.36));
    lit += light * pow(saturate(dot(n, normalize(v + sun))), 50) * 0.5 * (corner.cube > 0);
    lit = lerp(float3(0.045, 0.055, 0.080), lit, exp(-0.02 * dot(corner.world.xz, corner.world.xz)));
    return float4(pow(1 - exp(-1.2 * lit), 1 / 2.2), 1);
}
