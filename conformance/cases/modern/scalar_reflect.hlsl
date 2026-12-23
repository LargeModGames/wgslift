//! pixel 4x4
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
//! tolerance ulp=8
// The functions for normals take scalars too.
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    return float4(reflect(p.x, p.y), refract(p.z, p.w, 0.5), faceforward(p.x, p.z, p.w), 1);
}
