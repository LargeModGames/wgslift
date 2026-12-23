//! # Templates, methods and overloaded operators of HLSL 2021
//! # https://github.com/microsoft/DirectXShaderCompiler/wiki/HLSL-2021
//! # FXC does not have them, so only Direct3D 12 with DXC is the reference.
//! compute 1
//! reference d3d12
//! output result: float[4] = 0
RWStructuredBuffer<float> result : register(u0);
struct Complex {
    float re;
    float im;
    Complex operator*(Complex o) {
        Complex r;
        r.re = re * o.re - im * o.im;
        r.im = re * o.im + im * o.re;
        return r;
    }
    float norm() { return re * re + im * im; }
};
template <typename T> T twice(T value) { return value + value; }
[numthreads(1, 1, 1)]
void main() {
    Complex a = { 1, 2 };
    Complex b = { 3, 4 };
    Complex c = a * b;
    result[0] = c.re;
    result[1] = c.im;
    result[2] = c.norm();
    result[3] = twice<float>(1.5) + twice<int>(2);
}
