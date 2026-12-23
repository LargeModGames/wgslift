//! # Templates of functions, structs and aliases, operators, and base structs that depend on a type. HLSL 2021 only.
//! reference d3d12
//! compute 4
//! buffer source: float4[64] = random(5,-8,8)
//! output result: float4[64] = 0
//! output sums: float3[64] = 0
//! output counts: uint4[64] = 0
//! tolerance ulp=4 abs=1e-5
StructuredBuffer<float4> source : register(t0);
RWStructuredBuffer<float4> result : register(u0);
RWStructuredBuffer<float3> sums : register(u1);
RWStructuredBuffer<uint4> counts : register(u2);

template <typename T, int N = 2>
struct Stack {
    T items[N];
    uint count;
    void push(T item) {
        items[count % N] = item;
        count++;
    }
    T sum() {
        T total = (T)0;
        for (int i = 0; i < N; i++) total += items[i];
        return total;
    }
};

template <typename T>
struct Pair {
    T first, second;
    Pair<T> operator+(Pair<T> other) {
        Pair<T> r = { first + other.first, second + other.second };
        return r;
    }
    Pair<T> operator*(float scale) {
        Pair<T> r = { (T)(first * scale), (T)(second * scale) };
        return r;
    }
};

template <typename T>
struct Swapped : Pair<T> {
    T difference() { return Pair<T>::second - this.first; }
};

template <typename T> T larger(T a, T b) { return select(a > b, a, b); }
template <> int larger<int>(int a, int b) { return a > b ? a * 10 : b * 10; }
template <typename T, int N> uint size(T items[N]) { return N * sizeof(T); }
template <typename T> using Three = vector<T, 3>;

[numthreads(16, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    float4 v = source[id.x];
    Stack<float3, 4> stack = (Stack<float3, 4>)0;
    for (uint i = 0; i < 6; i++) stack.push(v.xyz * float(i));
    sums[id.x] = stack.sum();

    Pair<float2> a = { v.xy, v.zw };
    Pair<float2> b = a + a * 0.5;
    result[id.x] = float4(b.first, larger(b.second, v.yx));

    Swapped<int> s;
    s.first = int(v.x * 4);
    s.second = int(v.y * 4);
    Three<uint> three = Three<uint>(1, 2, 3);
    float2 pairs[5] = (float2[5])0;
    counts[id.x] = uint4(uint(s.difference()), uint(larger(s.first, s.second)), size(pairs) + three.z, stack.count);
}
