//! Runs the examples and the Rust code in the guides. `crates/wgslift-cli/tests/docs.rs`
//! checks that the guides show the code in this file.

#[path = "../examples/permutations.rs"]
mod permutations;
#[path = "../examples/quickstart.rs"]
mod quickstart;
#[path = "../examples/uniforms.rs"]
mod uniforms;

mod migration {
    mod layout {
        use wgslift::reflection::BindingKind;

        pub fn entries(reflection: &wgslift::Reflection) -> Vec<String> {
            let mut entries = Vec::new();
            for binding in &reflection.bindings {
                let kind = match &binding.kind {
                    BindingKind::UniformBuffer { size, .. } => {
                        format!("uniform buffer, {size} bytes")
                    }
                    BindingKind::Texture { dimension, .. } => format!("texture {dimension:?}"),
                    BindingKind::Sampler { .. } => "sampler".to_string(),
                    other => panic!("the host does not support {other:?}"),
                };
                entries.push(format!("{}: {kind}", binding.binding));
            }
            entries
        }
    }

    mod slots {
        use wgslift::reflection::{Binding, BindingKind};

        pub fn slots(reflection: &wgslift::Reflection, name: &str) -> Option<(u32, u32)> {
            let find = |kind: fn(&BindingKind) -> bool| {
                let mut bindings = reflection.bindings.iter();
                bindings.find(|b: &&Binding| b.name == name && kind(&b.kind))
            };
            let texture = find(|k| matches!(k, BindingKind::Texture { .. }))?;
            let sampler = find(|k| matches!(k, BindingKind::Sampler { .. }))?;
            Some((texture.binding, sampler.binding))
        }
    }

    mod uniforms {
        use wgslift::reflection::{LayoutType, Member, ScalarType};

        pub fn write(member: &Member, values: &[f32], buffer: &mut [u8]) {
            let count = match &member.layout.ty {
                LayoutType::Vector {
                    scalar: ScalarType::Float,
                    components,
                } => *components as usize,
                other => panic!("the host does not support {other:?}"),
            };
            for (i, value) in values[..count].iter().enumerate() {
                let start = member.offset as usize + i * 4;
                buffer[start..start + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
    }

    mod options {
        use wgslift::syntax::IncludeResolver;
        use wgslift::{Failed, Options, Output};

        pub fn compile<'a>(
            text: &str,
            includes: &'a mut dyn IncludeResolver,
            options: Options<'a>,
        ) -> Result<Output, Failed> {
            let includes = Some(includes);
            wgslift::translate(
                "main.hlsl",
                text,
                Options {
                    includes,
                    ..options
                },
            )
        }

        pub fn dialect_of_0_2() -> wgslift::Dialect {
            let mut dialect = wgslift::Dialect::modern();
            dialect.short_circuit = false;
            dialect.constant_buffers = false;
            dialect.column_major = false;
            dialect
        }
    }

    use wgslift::reflection::BindingKind;
    use wgslift::syntax::NoIncludes;
    use wgslift::{Dialect, Options};

    #[test]
    fn a_direct3d_9_host_finds_its_uniforms_and_samplers() {
        let source = "float2 scale; sampler2D tex : register(s0);
            float4 main(float2 uv : TEXCOORD0) : COLOR0 { return tex2D(tex, uv * scale); }";
        let options = Options {
            dialect: Dialect::d3d9_legacy(),
            ..Default::default()
        };
        let reflection = options::compile(source, &mut NoIncludes, options)
            .unwrap()
            .reflection;
        assert_eq!(
            layout::entries(&reflection),
            ["0: uniform buffer, 16 bytes", "1: texture D2", "2: sampler"]
        );
        assert_eq!(slots::slots(&reflection, "tex"), Some((1, 2)));
        let BindingKind::UniformBuffer { size, members } = &reflection.bindings[0].kind else {
            panic!("{reflection:?}");
        };
        let mut bytes = vec![0; *size as usize];
        uniforms::write(&members[0], &[2.0, 3.0], &mut bytes);
        assert_eq!(
            bytes[..8],
            [2.0_f32.to_le_bytes(), 3.0_f32.to_le_bytes()].concat()
        );
    }

    #[test]
    fn the_uniforms_of_0_2_share_a_buffer() {
        let source = "cbuffer A { float a; }; cbuffer B { float b; };
            float4 main() : SV_Target { return a + b; }";
        let options = Options {
            dialect: options::dialect_of_0_2(),
            ..Default::default()
        };
        let output = options::compile(source, &mut NoIncludes, options).unwrap();
        assert_eq!(output.reflection.bindings.len(), 1);
    }
}

#[test]
fn a_dialect_can_change_one_rule() {
    let mut dialect = wgslift::Dialect::d3d11();
    dialect.short_circuit = true;
    let options = wgslift::Options {
        dialect,
        ..Default::default()
    };
    let source = "float4 main() : SV_Target { return 1; }";
    wgslift::translate("a.hlsl", source, options).unwrap();
}
