//! # HLSL 2021 syntax that FXC does not have.
//! pixel 16x16
//! reference d3d12
namespace tools { float twice(float x) { return x * 2; } }
enum class Mode : uint { Off, On = 5 };
struct Base { float k; float scaled(float x) { return x * k; } };
struct Derived : Base { float add(float x) { k += 1; return scaled(x) + k; } };
float4 main(float4 pos : SV_Position) : SV_Target {
    Derived d;
    d.k = pos.y;
    float a = d.add(pos.x);
    return float4(tools::twice(pos.x), (uint)Mode::On, a, d.k);
}
