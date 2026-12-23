// The sea: a grid without a vertex buffer, and the light on it.
#include "common.hlsli"
#include "sky.hlsli"

Texture2DArray<float4> shape : register(t0);
Texture2DArray<float4> slope : register(t1);
Texture2D<float4>      sky   : register(t2);
SamplerState seaSampler : register(s3);

// The grid is a fan in front of the eye, with a number of cells ahead and across. Far
// cells are larger, so that all have about the same size in the picture.
static const float2 Cells = float2(420, 460);
static const float Near = 2, Far = 30000;

struct Vertex
{
    float4 position : SV_Position;
    float3 world    : WORLD;
    float2 place    : PLACE;    // on the flat sea, before the waves move it
};

Vertex Grid(uint corner : SV_VertexID, uint row : SV_InstanceID)
{
    float2 at = float2(corner / 2, row + (corner & 1)) / Cells;
    float2 ahead = normalize(camera[2].xz);
    float angle = (2 * at.x - 1) * (1.2 * atan(zoom) + 0.15);
    float2 way = ahead * cos(angle) + float2(ahead.y, -ahead.x) * sin(angle);
    float distance = Near * pow(Far / Near, at.y);

    Vertex v;
    v.place = eye.xz + way * distance;
    v.world = float3(v.place.x, 0, v.place.y);
    float cell = distance * log(Far / Near) / Cells.y;
    [unroll] for (uint i = 0; i < PIECES; i++)
        v.world += shape.SampleLevel(linearWrap, float3(v.place / Side[i], i), log2(max(1, cell * SIZE / Side[i]))).xyz;

    float3 seen = mul(camera, v.world - eye);
    v.position = float4(seen.x / zoom, seen.y / zoom * resolution.x / resolution.y, seen.z - 0.3, seen.z);
    return v;
}

struct Surface
{
    float2 slope;
    float  rough;    // the mean square of the slopes that are too small to see
    float  foam;

    static Surface at(float2 place)
    {
        Surface s;
        s.slope = 0;
        s.rough = 0.0012;
        s.foam = 0;
        [unroll] for (uint i = 0; i < PIECES; i++)
        {
            float4 here = slope.Sample(seaSampler, float3(place / Side[i], i));
            s.slope += here.xy;
            s.rough += max(0, here.z - dot(here.xy, here.xy));
            s.foam += here.w;
        }
        return s;
    }
};

// The part of the sun that the small waves throw to the eye: how many of them have the
// right slope, and how many of these no other wave hides.
float glitter(float3 n, float3 v, float3 l, float rough)
{
    float3 h = normalize(v + l);
    float nh = max(dot(n, h), 1e-3), nv = max(dot(n, v), 1e-3), nl = max(dot(n, l), 1e-3);
    float c2 = nh * nh;
    float right = exp((c2 - 1) / (c2 * rough)) / (Pi * rough * c2 * c2);
    float2 cosines = float2(nl, nv);
    float2 hidden = cosines.yx * sqrt(rough + (1 - rough) * cosines * cosines);
    return right * 0.5 / max(hidden.x + hidden.y, 1e-3) * nl;
}

float4 Shade(Vertex v) : SV_Target
{
    float3 toEye = eye - v.world;
    float far = length(toEye);
    toEye /= far;
    Surface s = Surface::at(v.place);
    float3 n = normalize(float3(-s.slope.x, 1, -s.slope.y));
    // The eye sees no wave from behind.
    n = normalize(n + toEye * max(0, 0.03 - dot(n, toEye)));
    float facing = saturate(dot(n, toEye));

    float3 sun = sunDirection();
    float3 sunColor = sunlight(0.01, sun.y);
    float3 around = sky.SampleLevel(linearSky, float2(0.5, 0.6), 6).rgb;

    // The mirror. Between rough waves, the light comes from a wider and higher part of the sky.
    float spread = sqrt(s.rough);
    float3 mirrored = reflect(-toEye, n);
    mirrored.y = abs(mirrored.y) + 0.35 * spread;
    float3 reflected = sky.SampleLevel(linearSky, skyUv(normalize(mirrored)), log2(1 + 60 * spread)).rgb;
    float bounce = 0.02 + 0.98 * pow(1 - facing, 5 * exp(-2.69 * spread)) / (1 + 22.7 * pow(spread, 1.5));

    // The water: dark, and green where the low sun shines through a crest.
    float3 water = float3(0.006, 0.024, 0.030) * Pi * around;
    float crest = saturate(0.25 + 0.45 * v.world.y);
    float through = pow(saturate(dot(-toEye.xz, normalize(sun.xz))), 3) * pow(saturate(0.5 - 0.5 * dot(n, sun)), 2);
    water += sunColor * float3(0.010, 0.050, 0.038) * crest * crest * through;

    float3 color = lerp(water, reflected, bounce);
    float mirror = 0.02 + 0.98 * pow(1 - saturate(dot(toEye, normalize(toEye + sun))), 5);
    color += sunColor * mirror * glitter(n, toEye, sun, s.rough);

    // Foam, with holes.
    float holes = noises.Sample(linearWrap, v.place / 5.3).x * 0.6 + noises.Sample(linearWrap, v.place / 1.4).y * 0.4;
    float foam = smoothstep(0.35, 0.75, saturate(s.foam) * 0.75 + holes - 0.35);
    float3 white = 0.75 * (sunColor / Pi * saturate(dot(n, sun) + 0.1) + around);
    color = lerp(color, white, foam);

    // The air between.
    float3 horizon = clear.SampleLevel(linearSky, skyUv(normalize(float3(-toEye.x, 0.004, -toEye.z))), 0).rgb;
    return float4(lerp(horizon, color, exp(-far / (1000 * haze))), 1);
}
