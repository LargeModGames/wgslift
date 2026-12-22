//! compute 2
//! buffer a: float4[64] = random(1,-10,10)
//! buffer b: float4[64] = random(2,-10,10)
//! output result: float4[64] = 0
//! uniform scale: float = 0.5
//! tolerance ulp=1 abs=1e-5
StructuredBuffer<float4> a;
StructuredBuffer<float4> b;
RWStructuredBuffer<float4> result;
cbuffer Settings { float scale; };
[numthreads(32, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint i = id.x;
    result[i] = float4(a[i].xy * b[i].yx, dot(a[i], b[i]) * scale, a[i].z - b[i].w);
}
