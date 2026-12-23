//! dialect d3d9
//! # Shader model 3 computes % with a rounded reciprocal, so -14 % 5 is -3 there and
//! # -4 in WGSL. The divisors here are powers of two, which have exact reciprocals.
//! pixel 32x32
//! input TEXCOORD0: u(-16,16) v(-16,16)
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    int a = p.x;
    int b = p.y;
    return float4(a % 4, b % 8, a / 2, (a + b) % 2);
}
