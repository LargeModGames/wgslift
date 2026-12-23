//! # In FXC the variable of a `for` lives on after the loop, and a later loop can use it.
//! compute 1
//! hlsl 2018
//! reference d3d11
//! buffer count: int[1] = 5
//! output result: int[8] = 0
StructuredBuffer<int> count : register(t0);
RWStructuredBuffer<int> result : register(u0);

[numthreads(1, 1, 1)]
void main()
{
    int n = count[0];
    for (int i = 0; i < n && i < 8; i++)
        result[0] += i;
    result[1] = i;
    [loop] for (i = 7; i > n; i--)
        result[2]++;
    result[3] = i;
    [unroll] for (int k = 0; k < 4; k += 3)
        result[4] = result[4] * 10 + k;
    result[5] = k;
    int left = 3;
    do
    {
        left--;
        if (left == 1) continue;
        result[6] += 10 + left;
    } while (left > 0);
    if (n > 4) { int i = 50; result[7] = i; }
    result[7] += i;
}
