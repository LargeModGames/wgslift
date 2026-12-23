//! # A parameter with a resource that names another one later. DXC rejects it.
//! compute 1
//! hlsl 2018
//! reference d3d11
//! buffer first: float[4] = 1 2 3 4
//! buffer second: float[4] = 5 6 7 8
//! output result: float[8] = 0
//! output numbers: uint[4] = 1 2 3 4
//! output others: uint[4] = 5 6 7 8
StructuredBuffer<float> first : register(t0);
StructuredBuffer<float> second : register(t1);
RWStructuredBuffer<float> result : register(u0);
RWByteAddressBuffer numbers : register(u1);
RWByteAddressBuffer others : register(u2);

float later(StructuredBuffer<float> a, StructuredBuffer<float> b)
{
    float before = a[0];
    a = b;
    return before + 10 * a[1];
}

float always(StructuredBuffer<float> a)
{
    a = second;
    return a[2];
}

uint size(StructuredBuffer<float> a)
{
    uint count, stride;
    a.GetDimensions(count, stride);
    return count * stride;
}

void store(RWByteAddressBuffer a, uint v)
{
    a.Store(0, v);
    a = others;
    a.Store(4, a.Load(0) + v);
}

uint add(RWByteAddressBuffer a, out uint old)
{
    a = others;
    old = a.Load(8);
    a.Store(8, old + 5);
    return 0;
}

[numthreads(1, 1, 1)]
void main()
{
    result[0] = later(first, second);
    result[1] = later(second, first);
    result[2] = always(first);
    StructuredBuffer<float> local = first;
    result[3] = size(local) + local[3];
    store(numbers, 5);
    uint old;
    result[4] = others.Load(8) + add(numbers, old);
}
