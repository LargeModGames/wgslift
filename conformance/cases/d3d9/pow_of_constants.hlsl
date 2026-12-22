//! # FXC computes `pow` of two constants with the sign of the base, and a constant 0 to
//! # any power is 0.
//! dialect d3d9
//! pixel 9x9
//! input TEXCOORD0: u(-4.5,4.5) v(-4.5,4.5)
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    p = round(p);
    return float4(pow(0, p.y), pow(1, p.y), pow(-2, 9) + p.x, pow(-1.75, 17) + pow(0.0, 0.0));
}
