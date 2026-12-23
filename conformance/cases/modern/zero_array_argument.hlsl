//! pixel 4x4
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// `(float[2])0` is a cast to an array.
float f(float v[2]) {
    return v[0] + v[1] + 1;
}
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    return float4(f((float[2])0), p.xyz);
}
