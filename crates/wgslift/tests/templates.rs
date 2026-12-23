//! Templates, and functions with the name of an intrinsic, against DXC (`ps_6_2`, HLSL
//! 2021), which folds each of these bodies to a constant.

mod interp;

use interp::{Machine, S, scalars};
use wgslift::{Dialect, Options, translate};

fn wgsl(globals: &str, body: &str) -> Result<String, String> {
    let source = format!("{globals}\nfloat4 main() : SV_Target {{ {body} }}");
    let options = Options {
        dialect: Dialect::modern(),
        ..Options::default()
    };
    let output = translate("test.hlsl", &source, options);
    output.map(|o| o.wgsl).map_err(|e| e.to_string())
}

/// The four components that `float4 main()` with this body returns.
fn run(globals: &str, body: &str) -> Vec<f32> {
    let wgsl = wgsl(globals, body).unwrap_or_else(|e| panic!("{globals}\n{body}\n{e}"));
    let module = naga::front::wgsl::parse_str(&wgsl)
        .unwrap_or_else(|e| panic!("{body}\n{}\n{wgsl}", e.emit_to_string(&wgsl)));
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default(),
    );
    if let Err(e) = validator.validate(&module) {
        panic!("{body}\n{}\n{wgsl}", e.emit_to_string(&wgsl));
    }
    let result = Machine::new(&module).run(Vec::new()).expect("a result");
    let float = |s| match s {
        S::F(f) => f,
        other => panic!("{other:?} is not a float"),
    };
    scalars(&result).into_iter().map(float).collect()
}

const RESULTS: &[(&str, &str, [f32; 4])] = &[
    (
        "template<typename T> T sq(T a){return a*a;}",
        "return float4(sq(3), sq(1.5), sq(float2(2,3)));",
        [9., 2.25, 4., 9.],
    ),
    (
        "template<typename T> T f(T a,T b){return a+b;}",
        "return f<float>(1, 2.5);",
        [3.5, 3.5, 3.5, 3.5],
    ),
    (
        "template<typename T,int N> float f(T a[N]){return N;}",
        "float x[5]=(float[5])0; return f(x);",
        [5., 5., 5., 5.],
    ),
    (
        "template<typename T,int R,int C> float f(matrix<T,R,C> a){return R*10+C;}",
        "float2x3 x=0; return f(x);",
        [23., 23., 23., 23.],
    ),
    (
        "template<int N> float f(){return N;}",
        "return float4(f<3>(), f<-2>(), f<1+2>(), 0);",
        [3., -2., 3., 0.],
    ),
    (
        "template<uint N> float f(){return N/2*2;}",
        "return f<5>();",
        [4., 4., 4., 4.],
    ),
    (
        "template<bool B> float f(){if(B) return 1; return 2;}",
        "return float4(f<true>(), f<false>(), f<3>(), 0);",
        [1., 2., 1., 0.],
    ),
    (
        "template<bool B=true> float f(){if(B) return 1; return 2;}",
        "return float4(f<>(), f(), f<false>(), 0);",
        [1., 1., 2., 0.],
    ),
    (
        "template<typename T,typename U=T> U f(T a){return (U)a;}",
        "return float4(f(1.5), f<float,int>(1.5), 0, 0);",
        [1.5, 1., 0., 0.],
    ),
    (
        "template<typename R,typename T> R f(T a){return (R)a;}",
        "return f<int>(2.5);",
        [2., 2., 2., 2.],
    ),
    (
        "template<typename T> struct S{T a; T g(){return a*2;} void s(T v){a=v;} static T k(){return 7;}};",
        "S<float> x; x.s(3); S<int2> y; y.a=int2(1,2); return float4(x.g(), y.g(), S<float>::k());",
        [6., 2., 4., 7.],
    ),
    (
        "template<typename T,int N=2> struct S{T a[N]; static const int M=N*2;};",
        "S<float> x; x.a[1]=5; S<float,3> y; y.a[2]=6; return float4(x.a[1], y.a[2], S<int,4>::M, 0);",
        [5., 6., 8., 0.],
    ),
    (
        "template<typename T> struct S{T a;}; template<> struct S<int>{float a; float b;};",
        "S<int> x; x.b=2; x.a=1.5; return float4(x.a,x.b,0,0);",
        [1.5, 2., 0., 0.],
    ),
    (
        "template<typename T> struct S{T a;}; template<typename T> struct S<vector<T,2> >{T c;};",
        "S<float2> x; x.c=2; return x.c;",
        [2., 2., 2., 2.],
    ),
    (
        "template<typename T> float f(T a){return 1;} template<> float f<int>(int a){return 2;}",
        "return float4(f(1), f(1.0), 0, 0);",
        [2., 1., 0., 0.],
    ),
    (
        "template<typename T> float f(T a){return 1;} template<> float f(int a){return 2;}",
        "return float4(f(1), f(1.0), 0, 0);",
        [2., 1., 0., 0.],
    ),
    (
        "template<typename T> struct S{T a; T g();}; template<typename T> T S<T>::g(){return a+1;}",
        "S<float> x; x.a=1; return x.g();",
        [2., 2., 2., 2.],
    ),
    (
        "template<typename T> struct S{T a; template<typename U> U g(){return (U)a;}};",
        "S<float> x; x.a=1.5; return x.g<int>();",
        [1., 1., 1., 1.],
    ),
    (
        "template<typename T> using V=vector<T,3>;",
        "V<float> x=float3(1,2,3); return x.xyzz;",
        [1., 2., 3., 3.],
    ),
    (
        "template<typename T> void f(inout T a){a+=1;}",
        "float x=1; f(x); float3 y=0; f(y.x); f(y); return float4(x,y);",
        [2., 2., 1., 1.],
    ),
    (
        "template<typename T> void f(inout T a){a+=1;}",
        "float3 y=0; f(y.xy); return float4(y,0);",
        [1., 1., 0., 0.],
    ),
    (
        "template<typename T> T f(T a){return a;}",
        "return f<float3>(1).xyzz;",
        [1., 1., 1., 1.],
    ),
    (
        "template<int N> float f(){return N+f<N-1>();} template<> float f<0>(){return 0;}",
        "return f<5>();",
        [15., 15., 15., 15.],
    ),
    (
        "template<typename T> struct P{T a; T b;}; template<typename T> T h(P<T> p){return p.a+p.b;}",
        "P<float> p; p.a=1; p.b=2; return h(p);",
        [3., 3., 3., 3.],
    ),
    (
        "float g(int a){return 9;} template<typename T> float f(T a){return g(a);} float g(float a){return a+1;}",
        "return f(1.5);",
        [9., 9., 9., 9.],
    ),
    (
        "struct A{float v;}; template<typename T> float f(T a){return g(a);} float g(A a){return a.v;}",
        "A a; a.v=4; return f(a);",
        [4., 4., 4., 4.],
    ),
    (
        "template<typename T> float f(T a, float b=2){return b;}",
        "return float4(f(1), f(1,3), 0, 0);",
        [2., 3., 0., 0.],
    ),
    (
        "template<typename T, int N> struct S{T a[N];}; template<typename T,int N> float f(S<T,N> s){return N;}",
        "S<float,4> s; return f(s);",
        [4., 4., 4., 4.],
    ),
    (
        "template<typename T> T f(T a){return a;}",
        "int i=3; return f(i)/2;",
        [1., 1., 1., 1.],
    ),
    (
        "template<typename T> float f(T a, T b){return 1;} float f(float a, int b){return 2;}",
        "return f(1.0, 1);",
        [2., 2., 2., 2.],
    ),
    (
        "template<typename T> float f(T a){return 1;} template<typename T> float f(T a, T b){return 2;}",
        "return float4(f(1), f(1,2), 0, 0);",
        [1., 2., 0., 0.],
    ),
    (
        "template<typename T> struct S{T a;};",
        "S<float> s=(S<float>)3; S<float2> t={1,2}; return float4(s.a,t.a,0);",
        [3., 1., 2., 0.],
    ),
    (
        "template<typename T> float f(T a){ T b = a; b.x = 9; return b.x; }",
        "return f(float3(1,2,3));",
        [9., 9., 9., 9.],
    ),
    (
        "template<typename T> struct S{ T a; float g(S o){return o.a;} };",
        "S<float> s; s.a=4; return s.g(s);",
        [4., 4., 4., 4.],
    ),
    (
        "template<typename T> T f(){ return (T)0; }",
        "return f<float4>();",
        [0., 0., 0., 0.],
    ),
    (
        "template<typename T> float f(T a){return 1;} float f(float a){return 2;}",
        "float v=1; int i=1; half h=1; return f(1);",
        [1., 1., 1., 1.],
    ),
    (
        "template<typename T> float f(T a){return 1;} float f(float a){return 2;}",
        "float v=1; int i=1; half h=1; return f(true);",
        [1., 1., 1., 1.],
    ),
    (
        "template<typename T> float f(T a){return 1;} template<typename T,int N> float f(vector<T,N> a){return 2+N;}",
        "float v=1; return f(1.0);",
        [1., 1., 1., 1.],
    ),
    (
        "template<typename T> float f(T a){return 1;} template<typename T,int N> float f(vector<T,N> a){return 2+N;}",
        "float v=1; return f(v);",
        [1., 1., 1., 1.],
    ),
    (
        "template<typename T> float f(T a){return 1;} template<typename T> float f(vector<T,3> a){return 2;}",
        "return f(1.0);",
        [1., 1., 1., 1.],
    ),
    (
        "template<typename T> float f(T a){return 1;} template<typename T> float f(vector<T,3> a){return 2;}",
        "return f(float2(1,2));",
        [1., 1., 1., 1.],
    ),
    (
        "template<typename T> float f(T a){return 1;} float f(float3 a){return 2;}",
        "return f(1.0);",
        [1., 1., 1., 1.],
    ),
    (
        "template<typename T> float f(T a){return 1;} float f(float3 a){return 2;}",
        "return f(int3(1,2,3));",
        [1., 1., 1., 1.],
    ),
    (
        "template<typename T> float f(T a, float2 b){return 1;} template<typename T> float f(T a, half2 b){return 2;}",
        "return f(1.0, float2(1,2));",
        [1., 1., 1., 1.],
    ),
    (
        "template<typename T> float f(T a, float2 b){return 1;} template<typename T> float f(T a, half2 b){return 2;}",
        "return f(1.0, half2(1,2));",
        [2., 2., 2., 2.],
    ),
    (
        "struct P{float x;}; template<typename T> float f(T a){return 1;} float f(P a){return 2;}",
        "return f(1.0);",
        [1., 1., 1., 1.],
    ),
    (
        "template<typename T> float f(T a){return 1;} template<typename T, int N> float f(T a[N]){return 2;}",
        "return f(1);",
        [1., 1., 1., 1.],
    ),
    (
        "template<typename T> float saturate(T a){return 5;}",
        "return saturate(0.5);",
        [0.5, 0.5, 0.5, 0.5],
    ),
    (
        "template<typename T> float sqr(T a){return 5;} float sqr(float a){return 6;}",
        "return float4(sqr<float>(1.0),sqr<>(1.0),0,0);",
        [5., 5., 0., 0.],
    ),
    (
        "template<typename T> float f(T a, int b){return 1;} float f(float a, float b){return 2;}",
        "return f(1.0, 1);",
        [1., 1., 1., 1.],
    ),
    (
        "template<typename T> float f(T a){return T(1.5)+a;}",
        "return float4(f(1),f(1.0),f(1u),f(true));",
        [2., 2.5, 2., 2.],
    ),
    (
        "template<typename T> T f(T a, T b){return a*b;}",
        "return f(1, 2) / 4;",
        [0., 0., 0., 0.],
    ),
    (
        "template<uint N> float f(){return N;}",
        "return f<-1>();",
        [4294967296., 4294967296., 4294967296., 4294967296.],
    ),
    (
        "enum E{A,B}; template<E N> float f(){return N;}",
        "return f<B>();",
        [1., 1., 1., 1.],
    ),
    (
        "template<typename T=float> struct S{T a;};",
        "S s; s.a=1; return s.a;",
        [1., 1., 1., 1.],
    ),
    (
        "template<typename T=float> struct S{T a;};",
        "S<> s; s.a=1; return s.a;",
        [1., 1., 1., 1.],
    ),
    (
        "template<typename T> struct S{T a; void set(T v){a=v;} void twice(){set(a*2);} T get(){return a;}};",
        "S<float> s; s.a=2; s.twice(); s.twice(); return s.get();",
        [8., 8., 8., 8.],
    ),
    (
        "template<typename T> struct S{T a; template<typename U> void add(U v){a+=(T)v;} void two(){add(1.5); add<int>(2.7);}};",
        "S<float> s; s.a=1; s.two(); return s.a;",
        [4.5, 4.5, 4.5, 4.5],
    ),
    (
        "template<typename T, int N> struct A{T v[N]; T sum(){T s=(T)0; for(int i=0;i<N;i++) s+=v[i]; return s;}};",
        "A<float,3> a={1,2,3}; A<int2,2> b={1,2,3,4}; return float4(a.sum(), b.sum(), 0);",
        [6., 4., 6., 0.],
    ),
    (
        "template<typename T> void sw(inout T a, inout T b){T t=a; a=b; b=t;}",
        "float2 a=float2(1,2), b=float2(3,4); sw(a,b); sw(a.x,b.y); return float4(a,b);",
        [2., 4., 1., 3.],
    ),
    (
        "template<typename T> T mn(T a,T b){return a<b?a:b;}",
        "return float4(mn(1,2), mn(2.5,1.5), mn(3u,2u), 0);",
        [1., 1.5, 2., 0.],
    ),
    (
        "template<typename T> T pw(T x, uint n){T r=(T)1; for(uint i=0;i<n;i++) r*=x; return r;}",
        "return float4(pw(2,3), pw(float3(1,2,3),2).yz, 0);",
        [8., 4., 9., 0.],
    ),
    (
        "namespace N{ template<typename T> T f(T a){return a+1;} struct P{float x;}; template<typename T> struct Q{T p;}; }",
        "N::Q<N::P> q; q.p.x=2; return float4(N::f(1.0), N::f<int>(2.7), q.p.x, 0);",
        [2., 3., 2., 0.],
    ),
    (
        "template<int N> struct F{static const int V=N*F<N-1>::V;}; template<> struct F<0>{static const int V=1;};",
        "return F<5>::V;",
        [120., 120., 120., 120.],
    ),
    (
        "template<typename T, int R, int C> T tr(matrix<T,R,C> m){return m[0][0]+m[1][1];}",
        "return float4(tr(float2x2(1,2,3,4)), tr(int3x3(1,2,3,4,5,6,7,8,9)), 0, 0);",
        [5., 6., 0., 0.],
    ),
    (
        "template<uint N, typename T> T at(T a[N], uint i){return a[min(i,N-1)];}",
        "float x[3]={1,2,3}; return float4(at(x,1), at(x,9), at<3>(x,0), 0);",
        [2., 3., 1., 0.],
    ),
    (
        "template<typename T> T f(T a); float g(){return f(2.0);} template<typename T> T f(T a){return a*3;}",
        "return g();",
        [6., 6., 6., 6.],
    ),
    (
        "template<typename T> struct S{T a; T b(){return c();} T c(){return a+1;}};",
        "S<float> s; s.a=1; return s.b();",
        [2., 2., 2., 2.],
    ),
    (
        "template<typename T> struct S{struct I{T x;}; I i; enum E{K=3}; float g(){return i.x+K;}};",
        "S<float> s; s.i.x=2; return s.g();",
        [5., 5., 5., 5.],
    ),
    (
        "template<typename T> struct S{T a;}; typedef S<float2> SF; static const SF k={5,6};",
        "return float4(k.a, 0, 0);",
        [5., 6., 0., 0.],
    ),
    (
        "template<typename T> bool any_neg(T v){return any(v<0);}",
        "return float4(any_neg(float3(1,-1,2)), any_neg(2.0), any_neg(int2(-1,1)), 0);",
        [1., 0., 1., 0.],
    ),
    (
        "template<typename T> T lerp3(T a,T b,T c,float2 w){return a+w.x*(b-a)+w.y*(c-a);}",
        "return float4(lerp3(1.0f,2.0f,3.0f,float2(0.5,0.25)), lerp3(float2(1,2),float2(3,4),float2(5,6),float2(0.5,0.5)), 0);",
        [2., 4., 5., 0.],
    ),
    (
        "template<bool A, bool B> int h(){ if(A&&B) return 3; if(A) return 1; if(B) return 2; return 0; }",
        "return float4(h<true,true>(), h<true,false>(), h<false,true>(), h<false,false>());",
        [3., 1., 2., 0.],
    ),
    (
        "template<typename T> struct S{ T a; }; float f(S<float> s){return 1;} float f(S<int> s){return 2;}",
        "S<int> s; s.a=1; return f(s);",
        [2., 2., 2., 2.],
    ),
    (
        "template<typename T> struct S{ T a; }; S<int> mk(int v){S<int> s; s.a=v; return s;}",
        "return mk(4).a;",
        [4., 4., 4., 4.],
    ),
    (
        "template<typename T> T r(T a, int n){ if(n<=0) return a; return a; }",
        "return r(1.0,3);",
        [1., 1., 1., 1.],
    ),
    (
        "template<class T> float len(T v){return length(v);}",
        "return float4(len(float2(3,4)), len(-2.0), 0, 0);",
        [5., 2., 0., 0.],
    ),
    (
        "template<typename T> T dflt(T a = (T)4){return a;}",
        "return float4(dflt<float>(), dflt<int>(), dflt(2.0), 0);",
        [4., 4., 2., 0.],
    ),
    (
        "template<int A, int B=A+1, int C=A*B> int q(){return C;}",
        "return float4(q<2>(), q<2,5>(), q<1,1,1>(), 0);",
        [6., 10., 1., 0.],
    ),
    (
        "template<typename T> int k(){return 1;} template<int N> int k(){return 2;}",
        "return float4(k<float>(), k<3>(), k<int>(), k<true>());",
        [1., 2., 1., 2.],
    ),
    (
        "template<int N> float f(){return N;}",
        "static const int k=2; return float4(f<k>(), f<3u>(), f<true>(), f<k*2+1>());",
        [2., 3., 1., 5.],
    ),
    (
        "static int counter = 0; template<typename T> struct S{T a; void f(){counter++;}};",
        "S<int> s; s.a=1; s.f(); s.f(); return counter;",
        [2., 2., 2., 2.],
    ),
    (
        "static int counter = 0; template<typename T> struct S{T a; void f();}; template<typename T> void S<T>::f(){counter+=2;}",
        "S<int> s; s.a=1; s.f(); s.f(); return counter;",
        [4., 4., 4., 4.],
    ),
    (
        "static int counter = 0; template<typename T> void f(T a){counter+=(int)a;}",
        "f(1); f(2.0); return counter;",
        [3., 3., 3., 3.],
    ),
    (
        "static int counter = 0; void inc(inout int a){a++;} template<typename T> struct S{T a; void f(){inc(counter);}};",
        "S<int> s; s.a=1; s.f(); s.f(); return counter;",
        [2., 2., 2., 2.],
    ),
    (
        "static int counter = 0; template<typename T> struct S{T a; struct I{int b; void g(){counter=7;}}; I i;};",
        "S<int> s; s.a=1; s.i.b=1; s.i.g(); return counter;",
        [7., 7., 7., 7.],
    ),
    (
        "static int counter = 0; template<typename T> struct S{T a; template<typename U> void f(U u){counter+=(int)u;}};",
        "S<int> s; s.a=1; s.f(2); s.f(1.5); return counter;",
        [3., 3., 3., 3.],
    ),
    (
        "static int counter = 0; template<typename T> struct S{T a;}; template<> struct S<int>{int a; void f(){counter=9;}};",
        "S<int> s; s.a=1; s.f(); return counter;",
        [9., 9., 9., 9.],
    ),
    (
        "static int counter = 0; template<typename T> void f(T a){counter+=1;} template<> void f<int>(int a){counter=9;}",
        "f(1); return counter;",
        [9., 9., 9., 9.],
    ),
    (
        "struct P{int v; void inc(){v++;} template<typename T> void add(T a){v+=(int)a;}};",
        "P p; p.v=1; p.inc(); p.add(2.5); p.add(3); return p.v;",
        [7., 7., 7., 7.],
    ),
    (
        "struct P{int v; void twice(){add(v);} template<typename T> void add(T a){v+=(int)a;}};",
        "P p; p.v=3; p.twice(); return p.v;",
        [6., 6., 6., 6.],
    ),
    (
        "struct P{int v; template<typename T> T get(T a){return v+a;}}; cbuffer C{int c;}; static P g={5};",
        "P p=g; return float4(p.get(1), g.get(2.5), 0, 0);",
        [6., 7.5, 0., 0.],
    ),
    (
        "template<typename T> struct S{T a; T g(){a+=1; return a;}}; template<typename T> T h(S<T> s){return s.g()+s.g();}",
        "S<int> s; s.a=1; return float4(h(s), s.a, 0, 0);",
        [5., 1., 0., 0.],
    ),
    (
        "template<typename T> struct S{T a; T g(){a+=1; return a;}}; template<typename T> T h(inout S<T> s){return s.g()+s.g();}",
        "S<int> s; s.a=1; int r=h(s); return float4(r, s.a, 0, 0);",
        [5., 3., 0., 0.],
    ),
    (
        "template<typename T> void set(out T a){a=(T)4;}",
        "float4 v=0; set(v.y); int i; set(i); return v+i;",
        [4., 8., 4., 4.],
    ),
    (
        "template<typename T> void bump(inout T a){a+=1;} static float g=1;",
        "bump(g); bump(g); return g;",
        [3., 3., 3., 3.],
    ),
    (
        "template<typename T,int N> void fill(out T a[N], T v){for(int i=0;i<N;i++) a[i]=v;}",
        "float a[3]; fill(a,(float)2); return a[0]+a[1]+a[2];",
        [6., 6., 6., 6.],
    ),
    (
        "template<typename T> void set(out T a){a=(T)4;} struct P{int v; void g(){set(v);} void h(){g();}};",
        "P p; p.v=1; p.h(); return p.v;",
        [4., 4., 4., 4.],
    ),
    (
        "template<typename T> struct S{static const T k=(T)2.5; static T n; static T next(){n+=k; return n;}}; template<typename T> float g(T a){return S<T>::k+a;}",
        "return float4(g(1), g(1.0), S<float>::k, S<uint>::k);",
        [3., 3.5, 2.5, 2.],
    ),
    (
        "template<typename T> struct P{T a,b;void grow(){a*=2;}};
         template<typename T> struct M:P<T>{void go(){P<T>::grow();P<T>::b=P<T>::a+1;}};",
        "M<float> m;m.a=3;m.b=0;m.go();return float4(m.a,m.b,0,0);",
        [6., 7., 0., 0.],
    ),
    (
        "struct I{float v;void twice(){v*=2;}}; void add(inout float x){x+=3;}
         template<typename T> struct P{T a;T l[2];};
         template<typename T> struct M:P<T>{void go(){float a=9;P<T>::a.twice();P<T>::l[1].twice();add(P<T>::a.v);}};",
        "M<I> m;m.a.v=1;m.l[0].v=2;m.l[1].v=3;m.go();return float4(m.a.v,m.l[0].v,m.l[1].v,0);",
        [5., 2., 6., 0.],
    ),
    (
        "struct B{float a;float l[2];void grow(){a*=2;}}; struct C:B{};
         struct D:C{float c;void go(float a){B::a=a;D::c=C::a+1;B::l[1]=a*10;B::grow();}};",
        "D d;d.a=0;d.c=0;d.l[0]=1;d.l[1]=2;d.go(4);return float4(d.a,d.c,d.l[0],d.l[1]);",
        [8., 5., 1., 40.],
    ),
];

#[test]
fn the_results_are_those_of_dxc() {
    for (globals, body, expected) in RESULTS {
        assert_eq!(run(globals, body), expected, "{globals}\n{body}");
    }
}

const NAMED_AS_AN_INTRINSIC: &[(&str, &str, [f32; 4])] = &[
    (
        "float saturate(float a){return 5;}",
        "float x=0.5; return saturate(x);",
        [0.5, 0.5, 0.5, 0.5],
    ),
    (
        "float3 saturate(float4 a){return 5;}",
        "return float4(saturate(float4(0.5,1,2,3)));",
        [0.5, 1., 1., 1.],
    ),
    (
        "int saturate(int a){return 5;}",
        "int x=3; return saturate(x);",
        [1., 1., 1., 1.],
    ),
    (
        "int saturate(int a){return 5;}",
        "float x=3; return saturate(x);",
        [1., 1., 1., 1.],
    ),
    (
        "float saturate(float a){return 5;}",
        "int x=3; return saturate(x);",
        [1., 1., 1., 1.],
    ),
    (
        "int abs(int a){return 5;}",
        "int x=-3; return abs(x);",
        [3., 3., 3., 3.],
    ),
    (
        "bool abs(bool a){return true;}",
        "bool x=true; return abs(x);",
        [1., 1., 1., 1.],
    ),
    (
        "float dot(float a, float b){return 5;}",
        "return dot(2.0,3.0);",
        [6., 6., 6., 6.],
    ),
    (
        "float dot(float2 a, float3 b){return 5;}",
        "return dot(float2(1,2),float3(1,2,3));",
        [5., 5., 5., 5.],
    ),
    (
        "float dot(float3x3 a, float3x3 b){return 5;}",
        "float3x3 m=(float3x3)1; return dot(m,m);",
        [5., 5., 5., 5.],
    ),
    (
        "float length(float3x3 a){return 5;}",
        "float3x3 m=(float3x3)1; return length(m);",
        [5., 5., 5., 5.],
    ),
    (
        "float3 cross(float3 a, float3 b){return 5;}",
        "return cross(float3(1,0,0),float3(0,1,0)).zzzz;",
        [1., 1., 1., 1.],
    ),
    (
        "float3 cross(float4 a, float4 b){return 5;}",
        "return cross(float4(1,0,0,0),float4(0,1,0,0)).zzzz;",
        [1., 1., 1., 1.],
    ),
    (
        "float3 cross(float2 a, float2 b){return 5;}",
        "return cross(float2(1,0),float2(0,1)).zzzz;",
        [5., 5., 5., 5.],
    ),
    (
        "float3x3 mul(float3x3 a, float3x3 b){return 5;}",
        "float3x3 m=(float3x3)1; return mul(m,m)[0][0];",
        [3., 3., 3., 3.],
    ),
    (
        "float max3(float a){return 5;} float min(float a, float b){return 7;}",
        "return min(2.0,3.0);",
        [2., 2., 2., 2.],
    ),
    (
        "float min(float a, float b){return 7;}",
        "return min(2.0,3);",
        [2., 2., 2., 2.],
    ),
    (
        "float min(int a, float b){return 7;}",
        "int i=2; float f=3; return min(i,f);",
        [2., 2., 2., 2.],
    ),
    (
        "float min(float2 a, float3 b){return 7;}",
        "return min(float2(2,3),float3(1,2,3)).x;",
        [1., 1., 1., 1.],
    ),
    (
        "struct P{float x;}; float min(P a, P b){return 7;}",
        "P p; p.x=1; return min(p,p);",
        [7., 7., 7., 7.],
    ),
    (
        "struct P{float x;}; float min(P a, P b){return 7;} float min(float a, float b){return 8;}",
        "P p; p.x=1; return float4(min(p,p),min(1.0,2.0),0,0);",
        [7., 1., 0., 0.],
    ),
    (
        "float asfloat(float a){return 5;}",
        "return asfloat(2.0);",
        [2., 2., 2., 2.],
    ),
    (
        "uint firstbithigh(float a){return 5;}",
        "return firstbithigh(2.0);",
        [1., 1., 1., 1.],
    ),
    (
        "void sincos(float a, out float b, out float c){b=5;c=6;}",
        "float s,c; sincos(0.0,s,c); return float4(s,c,0,0);",
        [0., 1., 0., 0.],
    ),
    (
        "float lerp(float a, float b, bool c){return 5;}",
        "bool c=true; return lerp(1.0,2.0,c);",
        [2., 2., 2., 2.],
    ),
    (
        "float3 reflect(float3 a, float3 b, float c){return 5;}",
        "return reflect(float3(1,2,3),float3(1,0,0),1).x;",
        [5., 5., 5., 5.],
    ),
    (
        "float tex2D(float a, float2 b){return 5;}",
        "return tex2D(1.0,float2(1,2));",
        [5., 5., 5., 5.],
    ),
    (
        "float isnan(float a){return 5;}",
        "return isnan(2.0);",
        [0., 0., 0., 0.],
    ),
    (
        "template<typename T> float saturate(T a){return 5;}",
        "int x=3; return saturate(x);",
        [1., 1., 1., 1.],
    ),
    (
        "template<typename T> float cross(T a, T b){return 5;}",
        "return cross(float2(1,0),float2(0,1));",
        [5., 5., 5., 5.],
    ),
    (
        "template<typename T> T mad(T a, T b, T c){return 5;}",
        "return mad(1.0,2.0,4.0);",
        [6., 6., 6., 6.],
    ),
    (
        "template<typename T> float saturate(T a){return 5;}",
        "return saturate<float>(0.5);",
        [0.5, 0.5, 0.5, 0.5],
    ),
    (
        "struct P{float x;}; template<typename T> float length(T a){return 5;}",
        "P p; p.x=1; return float4(length(p),length(float2(3,4)),0,0);",
        [5., 5., 0., 0.],
    ),
    (
        "namespace N{ float saturate(float a){return 5;} float g(){return saturate(0.5);} }",
        "return float4(N::g(),N::saturate(0.5),0,0);",
        [0.5, 5., 0., 0.],
    ),
    (
        "struct Q{ float x; float saturate(float a){return 5;} float g(){return saturate(0.5);} };",
        "Q q; q.x=1; return float4(q.g(),q.saturate(0.5),0,0);",
        [5., 5., 0., 0.],
    ),
];

#[test]
fn an_intrinsic_that_takes_the_arguments_hides_a_function() {
    for (globals, body, expected) in NAMED_AS_AN_INTRINSIC {
        assert_eq!(run(globals, body), expected, "{globals}\n{body}");
    }
}

/// What DXC rejects too, and the limits of wgslift.
const ERRORS: &[(&str, &str, &str)] = &[
    (
        "template<typename T> T f(T a, T b) { return a + b; }",
        "return f(1, 2.5);",
        "no `f` takes arguments of these types",
    ),
    (
        "template<typename T> T f(T a, T b) { return a + b; }",
        "float x = 1; return f(x, 2.5);",
        "no `f` takes arguments of these types",
    ),
    (
        "template<typename T> float f(T a) { return 1; } float f(float a) { return 2; }",
        "return f(1.0);",
        "the call to `f` is ambiguous",
    ),
    (
        "template<typename T> float f(T a) { return 1; }
        template<typename T> float f(vector<T, 3> a) { return 2; }",
        "return f(float3(1, 2, 3));",
        "the call to `f` is ambiguous",
    ),
    (
        "template<typename T> T f(T a) { return g(a); } float g(float a) { return a; }",
        "return f(1.0);",
        "unknown function `g` with 1 arguments, which is declared after this place, in `f<float>`",
    ),
    (
        "template<typename T> struct S { T a; };",
        "S s; return 0;",
        "these are not the arguments that `S` takes",
    ),
    (
        "template<typename T, int N> struct S { T a; };",
        "S<int, float> s; return 0;",
        "these are not the arguments that `S` takes",
    ),
    (
        "template<typename T, int N> struct S { T a; };",
        "S<int, 1.5> s; return 0;",
        "expected a constant integer",
    ),
    (
        "template<typename T> struct S { S<T> a; };",
        "S<int> s; return 0;",
        "`S<int>` contains itself",
    ),
    (
        "template<int N> struct S { S<N + 1> a; };",
        "S<0> s; return 0;",
        "`S` needs too many other templates",
    ),
    (
        "template<int N> float f() { return f<N + 1>(); }",
        "return f<0>();",
        "`f` needs too many other templates",
    ),
    (
        "template<> float f<int>(int a) { return a; }",
        "return f<int>(1);",
        "unknown name `f`",
    ),
    (
        "template<typename T> float S<T>::f() { return 1; }",
        "return 0;",
        "`S` does not declare the template `f`",
    ),
];

#[test]
fn what_does_not_fit_is_an_error() {
    for (globals, body, message) in ERRORS {
        let error = wgsl(globals, body).unwrap_err();
        assert!(error.contains(message), "{globals}\n{body}\n{error}");
    }
}

#[test]
fn a_template_that_nothing_uses_is_not_checked() {
    let globals = "template<typename T> T f(T a) { return a.nothing; }
        template<typename T> struct S { T a; T bad() { return a.nothing; } T good() { return a; } };";
    assert_eq!(
        run(globals, "S<float> s = { 3 }; return s.good();"),
        [3.; 4]
    );
    let error = wgsl(globals, "S<float> s = { 3 }; return s.bad();").unwrap_err();
    assert!(error.contains(", in `S<float>`"), "{error}");
}

#[test]
fn a_struct_can_have_a_template_as_its_base() {
    let globals = "template<typename T> struct B { T a; }; struct S : B<float> { float b; };";
    assert_eq!(
        run(
            globals,
            "S s = (S)0; s.a = 2; s.b = 3; return float4(s.a, s.b, 0, 1);"
        ),
        [2., 3., 0., 1.]
    );
}
