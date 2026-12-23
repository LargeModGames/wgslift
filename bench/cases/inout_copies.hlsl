//! # An inout argument is copied in and copied back
//! # https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/dx-graphics-hlsl-function-parameters
//! compute 1
//! output result: int[8] = 0
RWStructuredBuffer<int> result : register(u0);
void swap(inout int a, inout int b) { int t = a; a = b; b = t; }
int count(out int half, int n) { half = n / 2; return n * 10; }
[numthreads(1, 1, 1)]
void main() {
    int3 v = int3(1, 2, 3);
    swap(v.x, v.z);
    result[0] = v.x; result[1] = v.y; result[2] = v.z;
    int values[3] = { 4, 5, 6 };
    int i = 1;
    swap(values[i], values[2]);
    result[3] = values[1]; result[4] = values[2];
    int half;
    result[5] = count(half, 9);
    result[6] = half;
    result[7] = i;
}
