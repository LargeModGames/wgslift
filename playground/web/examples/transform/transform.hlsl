// Three stages: a compute shader places the cubes, a vertex shader moves their corners to
// the screen, and a pixel shader lights them.
struct Cube
{
    row_major float3x4 world;
    float3 color;
    float  glow;
};

cbuffer Frame : register(b0)
{
    float4x4 viewProjection;  // column_major, as every matrix without a word before it
    float3   eye;
    float    time;
};

cbuffer Look : register(b1)
{
    float height = 0.5;
    float ripples = 1.4;
    float size = 0.115;
};

RWStructuredBuffer<Cube> placed : register(u0);
StructuredBuffer<Cube>   cubes  : register(t0);

// Neighbours in the seeds of a sunflower are one golden angle apart.
[numthreads(64, 1, 1)]
void Place(uint3 id : SV_DispatchThreadID)
{
    static const float GoldenAngle = 2.39996323;
    float far = 0.105 * sqrt(id.x + 0.5), angle = GoldenAngle * id.x;
    float wave = sin(far * 4 * ripples - time * 1.6) * exp(-0.35 * far);

    float s, c;
    sincos(angle + 0.8 * wave, s, c);
    float tall = size * (1 + 5 * height * (0.5 + 0.5 * wave));

    Cube cube;
    cube.world = float3x4(
        size * c, 0,    -size * s, far * cos(angle),
        0,        tall, 0,         tall,
        size * s, 0,    size * c,  far * sin(angle));
    float3 cold = float3(0.02, 0.16, 0.30), warm = float3(0.95, 0.30, 0.07);
    cube.color = lerp(cold, warm, smoothstep(-0.7, 0.8, wave));
    cube.glow = smoothstep(0.55, 1, wave);
    placed[id.x] = cube;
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
    corner.world = mul(cubes[cube].world, float4(position, 1));
    corner.position = mul(viewProjection, float4(corner.world, 1));
    // A normal of a stretched cube: divide by the square of each length.
    float3x3 turn = (float3x3)cubes[cube].world;
    float3 squares = float3(dot(turn._11_21_31, turn._11_21_31), turn._22 * turn._22, dot(turn._13_23_33, turn._13_23_33));
    corner.normal = mul(turn, normal / squares);
    corner.cube = cube;
    return corner;
}

float4 Pixel(Corner corner) : SV_Target
{
    static const float3 Sun = normalize(float3(-0.5, 0.75, -0.45));
    Cube cube = cubes[corner.cube];
    float3 n = normalize(corner.normal), v = normalize(eye - corner.world);

    float open = lerp(0.25, 1, smoothstep(0, 0.6, corner.world.y));  // less light between the cubes
    float3 light = 2.4 * saturate(dot(n, Sun)) * float3(1, 0.93, 0.82) + open * lerp(float3(0.10, 0.09, 0.12), float3(0.35, 0.45, 0.6), 0.5 + 0.5 * n.y);
    float shine = pow(saturate(dot(n, normalize(v + Sun))), 60);
    float rim = pow(1 - saturate(dot(n, v)), 4);
    float3 color = cube.color * (light + 1.2 * cube.glow) + 0.35 * shine + rim * float3(0.10, 0.14, 0.20);
    color = lerp(float3(0.012, 0.015, 0.022), color, exp(-0.10 * dot(corner.world.xz, corner.world.xz)));
    return float4(pow(1 - exp(-1.3 * color), 1 / 2.2), 1);
}
