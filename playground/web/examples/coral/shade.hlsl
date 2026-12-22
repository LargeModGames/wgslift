// A wet relief in low light, seen through a macro lens.
#include "common.hlsli"

Texture2D<float2> relief  : register(t0);
Texture2D<float4> history : register(t1);
SamplerState linearRepeat : register(s0);

// The surface at a place, smooth between the cells: a cubic B-spline from four samples.
float2 surface(float2 place)
{
    float2 size;
    relief.GetDimensions(size.x, size.y);
    float2 at = toUv(place) * size - 0.5;
    float2 f = frac(at), cell = at - f + 0.5;
    float2 w0 = (1 - f) * (1 - f) * (1 - f) / 6;
    float2 w1 = (4 - 6 * f * f + 3 * f * f * f) / 6;
    float2 w3 = f * f * f / 6;
    float2 w2 = 1 - w0 - w1 - w3;
    float2 low = cell - 1 + w1 / (w0 + w1), high = cell + 1 + w3 / (w2 + w3);
    float2 part = w2 + w3;
    float2 top = lerp(relief.SampleLevel(linearRepeat, float2(low.x, low.y) / size, 0),
                      relief.SampleLevel(linearRepeat, float2(high.x, low.y) / size, 0), part.x);
    float2 bottom = lerp(relief.SampleLevel(linearRepeat, float2(low.x, high.y) / size, 0),
                         relief.SampleLevel(linearRepeat, float2(high.x, high.y) / size, 0), part.x);
    return lerp(top, bottom, part.y);
}

// The small cups of the polyps: the distance to the nearest point of an uneven grid.
float polyps(float2 place)
{
    float2 at = place * 58, cell = floor(at);
    float nearest = 1;
    [unroll] for (int i = 0; i < 9; i++)
    {
        float2 near = cell + float2(i % 3, i / 3) - 1;
        float2 way = frac(sin(float2(dot(near, float2(127.1, 311.7)), dot(near, float2(269.5, 183.3)))) * 43758.5453);
        nearest = min(nearest, distance(at, near + 0.2 + 0.6 * way));
    }
    return smoothstep(0.15, 0.62, nearest);
}

float heightAt(float2 place) { return height * relief.SampleLevel(linearRepeat, toUv(place), 0).x; }

float3 normalAt(float2 place, float rough)
{
    static const float Step = 0.004, Fine = 0.0012;
    float dx = surface(place + float2(Step, 0)).x - surface(place - float2(Step, 0)).x;
    float dz = surface(place + float2(0, Step)).x - surface(place - float2(0, Step)).x;
    float2 slope = float2(dx, dz) * height / (2 * Step);
    float here = polyps(place);
    slope += 0.0016 * rough * (float2(polyps(place + float2(Fine, 0)), polyps(place + float2(0, Fine))) - here) / Fine;
    return normalize(float3(-slope.x, 1, -slope.y));
}

// Where the ray meets the relief: long steps to find the wall, then halves.
float3 meet(float3 origin, float3 ray, float shuffle)
{
    static const int Steps = 40;
    float enter = (height - origin.y) / ray.y, leave = -origin.y / ray.y;
    float step = (leave - enter) / Steps;
    float t = enter + step * shuffle;
    [loop] for (int i = 0; i < Steps; i++, t += step)
    {
        float3 p = origin + ray * t;
        if (p.y < heightAt(p.xz))
            break;
    }
    [unroll] for (int k = 0; k < 6; k++)
    {
        step *= 0.5;
        float3 p = origin + ray * t;
        t += p.y < heightAt(p.xz) ? -step : step;
    }
    return origin + ray * t;
}

// The part of the sun that is not behind something.
float sunlight(float3 p, float3 toSun, float shuffle)
{
    static const int Steps = 14;
    float reach = (height - p.y) / toSun.y;
    float open = 1;
    [loop] for (int i = 0; i < Steps; i++)
    {
        float t = reach * (i + shuffle + 0.1) / Steps;
        float3 q = p + toSun * t;
        open = min(open, 1 - (heightAt(q.xz) - q.y) / (0.09 * t + 0.002));
    }
    return smoothstep(0, 1, open);
}

struct Material
{
    float3 color;
    float  roughness;

    // The usual microfacets: GGX, Smith and Schlick.
    float shine(float3 n, float3 toEye, float3 toLight)
    {
        float3 h = normalize(toEye + toLight);
        float nh = saturate(dot(n, h)), nl = saturate(dot(n, toLight)), nv = saturate(dot(n, toEye)) + 1e-4;
        float a = roughness * roughness, a2 = a * a;
        float d = a2 / (Pi * pow(nh * nh * (a2 - 1) + 1, 2));
        float k = a / 2;
        float g = 1 / ((nl * (1 - k) + k) * (nv * (1 - k) + k));
        float f = 0.04 + 0.96 * pow(1 - saturate(dot(h, toEye)), 5);
        return d * g * f * nl / 4;
    }
};

float3 sky(float3 direction)
{
    return lerp(float3(0.020, 0.045, 0.045), float3(0.20, 0.34, 0.42), saturate(direction.y));
}

float4 main(float4 position : SV_Position) : SV_Target
{
    uint n = frame & 1023;
    float2 offset = frac(0.5 + n * float2(0.7548777, 0.5698403)) - 0.5;
    float shuffle = frac(52.9829189 * frac(dot(position.xy, float2(0.06711056, 0.00583715))) + n * 0.6180340);
    float3 ray = through((position.xy + offset) / resolution);

    float3 color = float3(0.004, 0.006, 0.007);
    float blur = 1;
    if (ray.y < -0.02)
    {
        float3 p = meet(eye, ray, shuffle);
        float2 body = surface(p.xz);
        float2 mean = relief.SampleLevel(linearRepeat, toUv(p.xz), 3.5);
        float age = mean.y / max(mean.x, 0.01);
        float coral = smoothstep(0.05, 0.4, body.x);
        float3 normal = normalAt(p.xz, coral);

        // Gaps see less of the sky: compare the height with the mean around it.
        float2 uv = toUv(p.xz);
        float deep = 0;
        [unroll] for (int mip = 2; mip <= 5; mip++)
            deep += max(0, relief.SampleLevel(linearRepeat, uv, mip).x - body.x);
        float open = exp(-2.2 * deep);

        static const float3 Bone = float3(0.80, 0.70, 0.54);
        static const float3 Rust = float3(0.44, 0.085, 0.030);
        static const float3 Deep = float3(0.010, 0.042, 0.036);
        Material material;
        material.color = lerp(Bone, Rust, smoothstep(0.08, 0.68, age));
        material.color = lerp(material.color, Bone, 0.55 * smoothstep(0.86, 1, body.x) * (1 - 0.6 * age));
        material.color = lerp(Deep, material.color, coral);
        material.roughness = lerp(0.24, 0.31, coral);

        float2 way;
        sincos(radians(sun), way.y, way.x);
        float3 toSun = float3(way.x * -0.78, way.y, way.x * 0.6257);
        float light = sunlight(p, toSun, shuffle);
        static const float3 SunColor = float3(3.6, 2.75, 1.9);

        // Some light goes through the thin edges and comes out red.
        float facing = dot(normal, toSun);
        float3 soft = saturate((facing + float3(0.35, 0.12, 0.05) * coral) / (1 + float3(0.35, 0.12, 0.05)));
        color = material.color * (SunColor * soft * lerp(0.12 * coral, 1, light) + sky(normal) * open
            + SunColor * 0.10 * open * (1 - normal.y) * material.color);  // light from the other branches
        color += SunColor * light * material.shine(normal, -ray, toSun);
        float3 mirrored = reflect(ray, normal);
        color += sky(mirrored) * open * (0.03 + 0.6 * pow(1 - saturate(dot(normal, -ray)), 5));

        float far = distance(p, eye);
        float sharp = length(eye);
        blur = abs(far - sharp) / far;
        color *= exp(-0.9 * max(0, far - sharp - 0.35));
    }

    float newest = max(1.0 / (framesStill + 1), delta > 0 ? 0.12 : 0);
    float4 old = history[(uint2)position.xy];
    return lerp(old, float4(color, blur), newest);
}
