//! dialect d3d9
//! pixel 32x32
//! input TEXCOORD0: u(-1,1) v(-1,1) 0.75
//! tolerance ulp=8 abs=1e-6
float4 main(float3 p : TEXCOORD0) : COLOR0 {
    float3 n = normalize(p);
    float3 r = reflect(p, n.yzx);
    float3 c = cross(p, n.zxy);
    return float4(length(p) + distance(p, c), dot(r, c), refract(n, n.yzx, 0.8).x, r.z);
}
