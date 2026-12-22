//! pixel 32x32
//! input TEXCOORD0: u(-1,1) v(-1,1) 0.75
//! tolerance ulp=8 abs=2e-6
float4 main(float4 pos : SV_Position, float3 p : TEXCOORD0) : SV_Target {
    float3 n = normalize(p);
    float3 r = reflect(p, n.yzx);
    float3 c = cross(p, n.zxy);
    float4 l = lit(p.x, p.y, 4);
    return float4(length(p) + distance(p, c), dot(r, c), refract(n, n.yzx, 0.8).x + l.y, faceforward(r, n, p).z + l.z);
}
