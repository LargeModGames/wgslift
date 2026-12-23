//! pixel 4x4
//! hlsl 2018
//! input TEXCOORD0: u(0,4) v(0,4) u(-2,2) v(1,-1)
// The object of a method is a reference, so the write in the argument stays.
struct S {
    int a;
    int b;
    int f(int v) {
        b += 1;
        return a + v;
    }
};
static S s = { 1, 1 };
float4 main(float4 pos : SV_Position, float4 p : TEXCOORD0) : SV_Target {
    int r = s.f((s.a = 5, 100));
    return float4(r, s.a, s.b, 0);
}
