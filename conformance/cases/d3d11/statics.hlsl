//! # FXC sets every `static` variable when the shader starts, also a local one, and runs
//! # both sides of `?:` and `&&`.
//! compute 1
//! hlsl 2018
//! reference d3d11
//! buffer start: int[2] = 1 2
//! output result: int[8] = 0
//! output log: int[4] = 0
StructuredBuffer<int> start : register(t0);
RWStructuredBuffer<int> result : register(u0);
RWStructuredBuffer<int> log : register(u1);
static int calls = 0;
int next() { log[calls] = calls + 1; return ++calls; }
int set(inout int x) { x += 10; return 2; }
static int a = start[0] > 0 ? 7 : next();
static int b = (true ? 5 : next()) + calls * 10;
static bool c = start[0] > 5 && next();
static int d = set(calls) + calls++;

int count(int by)
{
    static int total = calls * 100;
    static const int first = calls + 1000;
    total += by;
    return total + first;
}

[numthreads(1, 1, 1)]
void main()
{
    calls = 3 * start[1];
    result[0] = a;
    result[1] = b;
    result[2] = c;
    result[3] = d;
    result[4] = count(1);
    calls += 1;
    result[5] = count(2);
    if (start[0] > 5) {
        static int e = set(calls);
        result[6] = e;
    }
    result[7] = calls;
}
