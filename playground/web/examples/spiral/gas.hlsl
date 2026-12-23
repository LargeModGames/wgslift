// The light that no single star shows: the core, the disk and the glowing gas. A ray goes
// through the disk step by step, and the dust on its way takes light away. This is soft, so
// it is drawn small and then enlarged.
#include "common.hlsli"

struct Matter
{
    float3 light;
    float  dust;

    static Matter at(float3 p)
    {
        float r = length(p.xz);
        float high = abs(p.y);
        Matter m;

        // Old stars: a round core, and a disk that is brightest inside.
        float core = length(p * float3(1, 1.5, 1));
        m.light = float3(1.0, 0.74, 0.46) * (8 * exp(-core / 0.030) + 1.6 * exp(-core / 0.090));
        m.light += float3(1.0, 0.68, 0.42) * 0.60 * exp(-r / 0.24 - high / 0.03);

        // Young stars live near the arms, because they do not live long enough to go away.
        float phase = phaseOf(p.xz, r);
        float arm = pow(0.5 + 0.5 * cos(phase), 3);
        float4 wide = threads(p.xz, r, float2(3, 1.7));
        float4 small = noises.SampleLevel(linearWrap, p.xz * 2.7 + 0.15 * wide.zw, 0);
        float clumps = pow(saturate(0.45 * wide.x + 0.85 * small.x), 5);
        float reach = exp(-1.55 * r) * smoothstep(0.08, 0.36, r) * smoothstep(1.7, 0.9, r);
        float flat = 4 * exp(-high / 0.0055);  // a very thin layer
        m.light += young * float3(0.30, 0.50, 1.0) * reach * flat * (0.05 + 0.25 * arm + 5.5 * arm * clumps);

        // Hydrogen glows red where they are born.
        float4 tiny = noises.SampleLevel(linearWrap, p.xz * 6.3 + 0.2 * small.xy, 0);
        float birth = smoothstep(0.60, 0.85, 0.5 * small.w + 0.6 * tiny.x) * smoothstep(0.42, 0.6, wide.w);
        m.light += young * float3(1.0, 0.16, 0.30) * 4.5 * birth * arm * arm * reach * flat;

        m.dust = dustAt(p.xz) * exp(-high / 0.004) / 0.008;
        return m;
    }
};

// Few and small stars far behind.
float3 behind(float3 d)
{
    float3 at = d * 90, cell = floor(at);
    float3 kind = frac(sin(float3(dot(cell, float3(127.1, 311.7, 74.7)), dot(cell, float3(269.5, 183.3, 246.1)),
        dot(cell, float3(113.5, 271.9, 124.6)))) * 43758.5453);
    float off = length(cross(d, normalize(cell + 0.25 + 0.5 * kind))) * 90;
    float bright = pow(kind.x, 40);
    return lerp(float3(1.0, 0.75, 0.5), float3(0.6, 0.75, 1.0), kind.y) * bright * smoothstep(0.16, 0.02, off) * 0.5;
}

float3 directionOf(float2 uv)
{
    float2 screen = (uv * 2 - 1) * float2(1, -resolution.y / resolution.x) * zoom;
    return normalize(mul(float3(screen, 1), camera));
}

// rgb is light, and a is what comes through.
float4 main(float4 position : SV_Position, float2 uv : TEXCOORD0) : SV_Target
{
    float3 d = directionOf(uv);
    float3 sum = 0, left = 1;

    // The part of the ray inside of a flat box around the galaxy.
    static const float3 Box = float3(1.75, 0.45, 1.75);
    float3 a = (-Box - eye) / d, b = (Box - eye) / d;
    float3 first = min(a, b), last = max(a, b);
    float near = max(max(first.x, first.y), max(first.z, 0)), far = min(last.x, min(last.y, last.z));
    if (near < far)
    {
        // Most steps are near the plane, where most of the matter is.
        float middle = clamp(-eye.y / d.y, near, far);
        float noise = frac(52.9829189 * frac(dot(position.xy, float2(0.06711056, 0.00583715))));
        static const int Steps = 48;
        float before = near;
        for (int i = 0; i < Steps; i++)
        {
            float at = (i + 1.0) / Steps * 2 - 1;
            float next = at < 0 ? lerp(middle, near, at * at) : lerp(middle, far, at * at);
            float step = next - before;
            Matter m = Matter::at(eye + d * (before + noise * step));
            before = next;
            // Dust takes more blue light than red light.
            float3 through = exp(-m.dust * step * float3(0.65, 1.0, 1.5));
            sum += left * m.light * step * (0.5 + 0.5 * through);
            left *= through;
        }
    }
    return float4(9 * sum, left.g);
}

Texture2D<float4> gas : register(t0);

float4 Enlarge(float4 position : SV_Position, float2 uv : TEXCOORD0) : SV_Target
{
    float4 here = gas.SampleLevel(linearClamp, uv, 0);
    return float4(here.rgb + here.a * behind(directionOf(uv)), 1);
}
