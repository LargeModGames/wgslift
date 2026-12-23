//! dialect d3d9
//! # FXC compiles round for shader model 3 to floor(x + 0.5), not to the even
//! # number: 0.5 gives 1 and 2.5 gives 3.
//! pixel 32x1
//! input TEXCOORD0: u(-7.75,8.25)
//! tolerance ulp=0
float4 main(float p : TEXCOORD0) : COLOR0 {
    return round(p);
}
