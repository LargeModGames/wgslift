//! compute 1
//! buffer source: float4[32] = random(16,-2,2)
//! output result: float4[32] = 0
//! tolerance abs=1e-5 ulp=2
struct Ray {
    float3 origin;
    float3 direction;
    float3 at(float t) { return origin + direction * t; }
};
StructuredBuffer<float4> source;
RWStructuredBuffer<float4> result;
Ray make_ray(float4 v) {
    Ray r = (Ray)0;
    r.origin = v.xyz;
    r.direction = float3(v.w, 1, 0);
    return r;
}
[numthreads(32, 1, 1)]
void main(uint i : SV_DispatchThreadID) {
    Ray r = make_ray(source[i]);
    float3 p = r.at(i * 0.25);
    result[i] = float4(p, any(p > 1) ? 1 : 0);
}
