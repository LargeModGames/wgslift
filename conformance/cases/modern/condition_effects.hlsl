//! # A condition changes a variable that the values of `?:` read.
//! compute 16
//! reference d3d12
//! output result: float4[16] = 0
RWStructuredBuffer<float4> result : register(u0);
static uint seed;
static int n = 1;

float random()
{
    seed = seed * 747796405u + 2891336453u;
    return (seed >> 8) / 16777216.0;
}

int next(int a) { return n = n * 3 + a; }

[numthreads(1, 1, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    seed = id.x * 7919;
    uint picked = random() < 0.5 ? 0u : seed;
    uint other = random() < 0.5 ? seed : 1u;
    float2 v = random() < 0.5 ? float2(random(), 0) : random();
    int m = next(id.x) < 5 ? n : next(2) < 40 ? -n : n * 2;
    result[id.x] = float4(picked & 0xffff, other & 0xffff, v.x + v.y * 2, m);
}
