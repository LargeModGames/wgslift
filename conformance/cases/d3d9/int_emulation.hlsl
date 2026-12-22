//! dialect d3d9
//! # Integers are floats in shader model 3: division and conversion truncate.
//! pixel 32x32
//! input TEXCOORD0: u(-16,16) v(-9,9)
//! uniform k: int = 3
int k;
float4 main(float2 p : TEXCOORD0) : COLOR0 {
    int a = p.x;
    int b = p.y;
    int c = a * k + b;
    return float4(a, b, c, a / k);
}
