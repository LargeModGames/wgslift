//! # Textures and samplers in structs, local variables and the results of functions.
//! pixel 16x16
//! texture color: 2d 16x16 rgba32f = noise(5)
//! texture other: 2d 8x8 rgba32f = noise(6)
//! sampler near: point clamp
//! sampler around: point wrap
//! input TEXCOORD0: u(0,1) v(0,1)
//! tolerance abs=1e-5
Texture2D<float4> color;
Texture2D<float4> other;
SamplerState near;
SamplerState around;
static const Texture2D<float4> second = other;

struct Pair { SamplerState s; Texture2D<float4> t; };
struct Layer {
    float weight;
    Pair pair;
    float2 offset;
    void init(Texture2D<float4> t, SamplerState s, float w) { pair.t = t; pair.s = s; weight = w; offset = 0; }
    float4 get(float2 uv) { return pair.t.SampleLevel(pair.s, uv + offset, 0) * weight; }
};

float4 read(Pair p, float2 uv) { return p.t.SampleLevel(p.s, uv, 0); }
float4 both(Pair a, Pair b, float2 uv) { return read(a, uv) - read(b, uv.yx); }

static float calls = 0;
Layer make(Texture2D<float4> t, float w) {
    calls += 1;
    Layer l;
    l.init(t, near, w);
    l.offset = w * 0.25;
    return l;
}

void swap(inout Texture2D<float4> a, inout Texture2D<float4> b) {
    Texture2D<float4> t = a;
    a = b;
    b = t;
}

void open(out Pair p, out float size) {
    p.t = second;
    p.s = around;
    size = 3;
}

float4 main(float4 p : SV_Position, float2 uv : TEXCOORD0) : SV_Target {
    Pair a = { near, color };
    Pair b = a;
    b.t = other;
    float4 o = both(a, b, uv) + both(b, a, uv * 0.5);

    Layer l = make(color, 0.5), m = make(other, 0.25);
    o += l.get(uv) + m.get(uv) * calls;
    m = l;
    m.weight = 2;
    o -= m.get(uv.yx) + l.get(uv);

    Texture2D<float4> x = color, y = other;
    swap(x, y);
    o += x.SampleLevel(near, uv, 0) * 0.5 + y.SampleLevel(near, uv, 0) * 0.125;
    x = y;
    o += x.SampleLevel(around, uv * 2, 0);

    Pair opened;
    float size;
    open(opened, size);
    o += read(opened, uv * size);

    for (int i = 0; i < 3; i++) {
        Pair inside;
        inside.s = near;
        inside.t = other;
        o += read(inside, uv + i * 0.1) * i;
        inside.t = color;
        o -= read(inside, uv - i * 0.1);
    }

    Texture2D<float4> list[2] = { color, other };
    list[0] = list[1];
    list[1] = color;
    o += list[0].SampleLevel(near, uv, 0) - list[1].SampleLevel(near, uv.yx, 0) * 2;
    return o;
}
