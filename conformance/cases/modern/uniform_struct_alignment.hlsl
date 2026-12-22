//! pixel 4x4
//! uniform k: float = 1
//! uniform s.a: int[2] = 2 3
//! uniform s.b: float = 4
//! uniform t.a: float = 5
//! uniform t.b.a: int[2] = 6 7
//! uniform t.b.b: float = 8
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// A struct in a constant buffer starts at a register.
struct S {
    int a[2];
    float b;
};
struct T {
    float a;
    S b;
};
cbuffer C {
    float k;
    S s;
    T t;
};
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    return float4(k + s.a[0], s.a[1] + s.b, t.a + t.b.a[1], t.b.b);
}
