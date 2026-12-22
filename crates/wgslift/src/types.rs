//! The types of translated programs: HLSL names in, WGSL spelling and layout out.

use std::fmt;

use crate::reflection::{StorageAccess, TextureFormat};

/// A scalar type. HLSL `half`, `double` and the `min16` types become `Float`:
/// WGSL has 32-bit floats only, without extensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scalar {
    /// `bool`
    Bool,
    /// `int`
    Int,
    /// `uint` or `dword`
    Uint,
    /// `float`, `half` or `double`
    Float,
}

impl Scalar {
    /// The WGSL name.
    pub fn wgsl(self) -> &'static str {
        match self {
            Scalar::Bool => "bool",
            Scalar::Int => "i32",
            Scalar::Uint => "u32",
            Scalar::Float => "f32",
        }
    }
}

/// The dimension of a sampler. A plain `sampler` gets its dimension from its use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum SamplerDim {
    /// `sampler1D`
    D1,
    /// `sampler2D`
    D2,
    /// `sampler3D`
    D3,
    /// `samplerCUBE`
    Cube,
    /// `sampler`: not known until a `tex*` call uses it.
    Any,
}

impl SamplerDim {
    pub(crate) fn name(self) -> &'static str {
        match self {
            SamplerDim::D1 => "sampler1D",
            SamplerDim::D2 => "sampler2D",
            SamplerDim::D3 => "sampler3D",
            SamplerDim::Cube => "samplerCUBE",
            SamplerDim::Any => "sampler",
        }
    }
}

/// The shape of a Direct3D 10 texture object, without its array and sample counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextureShape {
    /// `Texture1D`
    D1,
    /// `Texture2D`
    D2,
    /// `Texture3D`
    D3,
    /// `TextureCube`
    Cube,
}

/// How a shader uses a texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextureKind {
    /// It samples or loads: `texture_2d<f32>`.
    Sampled,
    /// It compares: `texture_depth_2d`. The lowering sets this.
    Depth,
    /// An `RWTexture`. The lowering sets its format and access.
    Storage(Option<(TextureFormat, StorageAccess)>),
}

/// A texture object such as `Texture2D<float4>` or `RWTexture3D<uint>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Texture {
    /// The shape of one layer.
    pub shape: TextureShape,
    /// It has layers.
    pub array: bool,
    /// It has samples: `Texture2DMS`.
    pub multisampled: bool,
    /// How the shader uses it.
    pub kind: TextureKind,
    /// The scalar or vector that one texel gives.
    pub texel: Type,
}

/// The kinds of buffer objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BufferKind {
    /// `StructuredBuffer<T>`
    Structured,
    /// `Buffer<T>`
    Typed,
    /// `ByteAddressBuffer`, read as 32-bit words.
    Bytes,
}

/// A Direct3D 10 and later resource object.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Resource {
    /// A texture.
    Texture(Texture),
    /// `SamplerState`, or `SamplerComparisonState`.
    Sampler {
        /// It is a `SamplerComparisonState`.
        comparison: bool,
    },
    /// A buffer of `element`s.
    Buffer {
        /// Its kind.
        kind: BufferKind,
        /// The type of one element.
        element: Type,
        /// An element is a matrix, or an array of them, by columns.
        column_major: bool,
        /// It is an `RW` buffer.
        writable: bool,
    },
}

/// A type. Vectors have 2 to 4 components: HLSL `float1` is the scalar `float`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Type {
    /// `void`
    Void,
    /// A scalar.
    Scalar(Scalar),
    /// A vector of 2, 3 or 4 components.
    Vector(Scalar, u8),
    /// An HLSL matrix such as `float3x4` or `int1x2`: `rows` rows of `cols`
    /// components. WGSL has float matrices of 2 to 4 rows and columns, where each
    /// HLSL row is one column: `matRxC`. The others are an array of rows.
    Matrix {
        /// The component type.
        scalar: Scalar,
        /// The number of HLSL rows, 1 to 4.
        rows: u8,
        /// The number of HLSL columns, 1 to 4.
        cols: u8,
    },
    /// A fixed-size array.
    Array(Box<Type>, u32),
    /// A struct, by its index in the module.
    Struct(usize),
    /// A texture and sampler pair.
    Sampler(SamplerDim),
    /// A Direct3D 10 resource object.
    Resource(Box<Resource>),
    /// An integer in memory that atomic operations use.
    Atomic(Scalar),
}

/// Where an HLSL scalar type name came from, when it is not exact in WGSL. A struct
/// has the greatest one of its fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Precision {
    /// The type is exact.
    Exact,
    /// `half`, which has 32 bits by default in HLSL too.
    Raised,
    /// A minimum-precision type, which is 32-bit in WGSL. This is safe, but it does not
    /// share a register of a constant buffer with other types.
    Minimum,
    /// A 16-bit type, which is 32-bit in WGSL. Results that depend on its size, such as
    /// an overflow or `reversebits`, differ.
    Widened,
    /// A 64-bit type, which is 32-bit in WGSL. Precision is lost.
    Lowered,
}

impl Type {
    /// `float`
    pub const FLOAT: Type = Type::Scalar(Scalar::Float);
    /// `int`
    pub const INT: Type = Type::Scalar(Scalar::Int);
    /// `uint`
    pub const UINT: Type = Type::Scalar(Scalar::Uint);
    /// `bool`
    pub const BOOL: Type = Type::Scalar(Scalar::Bool);

    /// A vector, or the scalar for one component.
    pub fn vector(scalar: Scalar, size: u8) -> Type {
        if size <= 1 {
            Type::Scalar(scalar)
        } else {
            Type::Vector(scalar, size)
        }
    }

    /// A float matrix.
    pub fn matrix(rows: u8, cols: u8) -> Type {
        Type::Matrix {
            scalar: Scalar::Float,
            rows,
            cols,
        }
    }

    /// The type of one row of a matrix, one element of an array or one component
    /// of a vector. For a texture or a buffer, the type of one texel or element.
    pub fn element(&self) -> Option<Type> {
        match self {
            Type::Array(element, _) => Some((**element).clone()),
            Type::Resource(r) => match &**r {
                Resource::Texture(t) => Some(t.texel.clone()),
                Resource::Buffer {
                    kind: BufferKind::Bytes,
                    ..
                }
                | Resource::Sampler { .. } => None,
                Resource::Buffer { element, .. } => Some(element.clone()),
            },
            Type::Vector(s, _) => Some(Type::Scalar(*s)),
            Type::Matrix { scalar, cols, .. } => Some(Type::vector(*scalar, *cols)),
            _ => None,
        }
    }

    /// An array or a struct.
    pub fn is_aggregate(&self) -> bool {
        matches!(self, Type::Array(..) | Type::Struct(_))
    }

    /// A matrix that is a WGSL matrix, not an array of rows.
    pub fn is_wgsl_matrix(&self) -> bool {
        matches!(
            self,
            Type::Matrix { scalar: Scalar::Float, rows, cols } if *rows > 1 && *cols > 1
        )
    }

    /// The type of an HLSL built-in type name such as `float3`, `half2x2` or
    /// `sampler2D`. Struct names and `vector<...>` are not handled here.
    pub fn from_hlsl_name(name: &str) -> Option<(Type, Precision)> {
        let sampler = match name {
            "void" => return Some((Type::Void, Precision::Exact)),
            "sampler" | "texture" => Some(SamplerDim::Any),
            "sampler1D" | "texture1D" => Some(SamplerDim::D1),
            "sampler2D" | "texture2D" => Some(SamplerDim::D2),
            "sampler3D" | "texture3D" => Some(SamplerDim::D3),
            "samplerCUBE" | "textureCUBE" => Some(SamplerDim::Cube),
            _ => None,
        };
        if let Some(dim) = sampler {
            return Some((Type::Sampler(dim), Precision::Exact));
        }
        const SCALARS: [(&str, Scalar, Precision); 21] = [
            ("bool", Scalar::Bool, Precision::Exact),
            ("int", Scalar::Int, Precision::Exact),
            ("uint", Scalar::Uint, Precision::Exact),
            ("dword", Scalar::Uint, Precision::Exact),
            ("float", Scalar::Float, Precision::Exact),
            ("half", Scalar::Float, Precision::Raised),
            ("double", Scalar::Float, Precision::Lowered),
            ("float64_t", Scalar::Float, Precision::Lowered),
            ("min16float", Scalar::Float, Precision::Minimum),
            ("min10float", Scalar::Float, Precision::Minimum),
            ("min16int", Scalar::Int, Precision::Minimum),
            ("min16uint", Scalar::Uint, Precision::Minimum),
            ("min12int", Scalar::Int, Precision::Minimum),
            ("int16_t", Scalar::Int, Precision::Widened),
            ("uint16_t", Scalar::Uint, Precision::Widened),
            ("float16_t", Scalar::Float, Precision::Widened),
            ("int32_t", Scalar::Int, Precision::Exact),
            ("uint32_t", Scalar::Uint, Precision::Exact),
            ("float32_t", Scalar::Float, Precision::Exact),
            ("int64_t", Scalar::Int, Precision::Lowered),
            ("uint64_t", Scalar::Uint, Precision::Lowered),
        ];
        let dim = |c: u8| (b'1'..=b'4').contains(&c).then_some(c - b'0');
        SCALARS.iter().find_map(|&(prefix, scalar, precision)| {
            let rest = name.strip_prefix(prefix)?;
            let ty = match rest.as_bytes() {
                [] => Type::Scalar(scalar),
                [n] => Type::vector(scalar, dim(*n)?),
                [r, b'x', c] => Type::Matrix {
                    scalar,
                    rows: dim(*r)?,
                    cols: dim(*c)?,
                },
                _ => return None,
            };
            Some((ty, precision))
        })
    }

    /// The scalar type of the components, for scalars, vectors and matrices.
    pub fn scalar(&self) -> Option<Scalar> {
        match self {
            Type::Scalar(s) | Type::Vector(s, _) | Type::Matrix { scalar: s, .. } => Some(*s),
            _ => None,
        }
    }

    /// The number of components of a scalar (1) or a vector.
    pub fn size(&self) -> Option<u8> {
        match self {
            Type::Scalar(_) => Some(1),
            Type::Vector(_, n) => Some(*n),
            _ => None,
        }
    }

    /// The same shape with another component type.
    pub fn with_scalar(&self, scalar: Scalar) -> Type {
        match self {
            Type::Scalar(_) => Type::Scalar(scalar),
            Type::Vector(_, n) => Type::Vector(scalar, *n),
            Type::Matrix { rows, cols, .. } => Type::Matrix {
                scalar,
                rows: *rows,
                cols: *cols,
            },
            other => other.clone(),
        }
    }

    /// A scalar, vector or matrix.
    pub fn is_numeric(&self) -> bool {
        matches!(
            self,
            Type::Scalar(_) | Type::Vector(..) | Type::Matrix { .. }
        )
    }

    /// The type in WGSL. Structs need their names, so they come from `struct_name`.
    pub fn wgsl<'a>(&'a self, struct_name: &'a dyn Fn(usize) -> String) -> impl fmt::Display + 'a {
        WgslType {
            ty: self,
            struct_name,
        }
    }

    /// The resource object, for a type that is one.
    pub fn resource(&self) -> Option<&Resource> {
        match self {
            Type::Resource(r) => Some(r),
            _ => None,
        }
    }
}

/// `value` rounded up to a multiple of `align`.
pub fn round_up(value: u32, align: u32) -> u32 {
    value.div_ceil(align) * align
}

struct WgslType<'a> {
    ty: &'a Type,
    struct_name: &'a dyn Fn(usize) -> String,
}

impl fmt::Display for WgslType<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.ty {
            Type::Void => f.write_str("void"),
            Type::Scalar(s) => f.write_str(s.wgsl()),
            Type::Vector(s, n) => write!(f, "vec{n}<{}>", s.wgsl()),
            Type::Matrix { rows, cols, .. } if self.ty.is_wgsl_matrix() => {
                write!(f, "mat{rows}x{cols}<f32>")
            }
            Type::Matrix { scalar, rows, cols } => {
                let row = Type::vector(*scalar, *cols);
                write!(f, "array<{}, {rows}>", row.wgsl(self.struct_name))
            }
            Type::Array(element, len) => {
                write!(f, "array<{}, {len}>", element.wgsl(self.struct_name))
            }
            Type::Struct(index) => f.write_str(&(self.struct_name)(*index)),
            Type::Sampler(_) => f.write_str("sampler"),
            Type::Atomic(s) => write!(f, "atomic<{}>", s.wgsl()),
            Type::Resource(r) => match &**r {
                Resource::Sampler { comparison: false } => f.write_str("sampler"),
                Resource::Sampler { comparison: true } => f.write_str("sampler_comparison"),
                Resource::Buffer { element, .. } => {
                    write!(f, "array<{}>", element.wgsl(self.struct_name))
                }
                Resource::Texture(t) => {
                    let shape = match t.shape {
                        TextureShape::D1 if !t.array => "1d",
                        TextureShape::D1 | TextureShape::D2 => "2d",
                        TextureShape::D3 => "3d",
                        TextureShape::Cube => "cube",
                    };
                    let array = if t.array { "_array" } else { "" };
                    let scalar = t.texel.scalar().unwrap_or(Scalar::Float).wgsl();
                    let samples = if t.multisampled { "_multisampled" } else { "" };
                    match t.kind {
                        TextureKind::Depth => write!(f, "texture_depth{samples}_{shape}{array}"),
                        TextureKind::Storage(Some((format, access))) => {
                            let (format, access) = (format.name(), access.name());
                            write!(f, "texture_storage_{shape}{array}<{format}, {access}>")
                        }
                        _ => write!(f, "texture{samples}_{shape}{array}<{scalar}>"),
                    }
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &str) -> Option<Type> {
        Type::from_hlsl_name(text).map(|(t, _)| t)
    }

    #[test]
    fn hlsl_names_map_to_types() {
        assert_eq!(name("float"), Some(Type::FLOAT));
        assert_eq!(name("float1"), Some(Type::FLOAT));
        assert_eq!(name("half3"), Some(Type::Vector(Scalar::Float, 3)));
        assert_eq!(name("int2"), Some(Type::Vector(Scalar::Int, 2)));
        assert_eq!(name("dword"), Some(Type::Scalar(Scalar::Uint)));
        assert_eq!(name("bool3"), Some(Type::Vector(Scalar::Bool, 3)));
        assert_eq!(name("float2x3"), Some(Type::matrix(2, 3)));
        assert_eq!(name("float1x3"), Some(Type::matrix(1, 3)));
        let int2x2 = Type::matrix(2, 2).with_scalar(Scalar::Int);
        assert_eq!(name("int2x2"), Some(int2x2));
        assert_eq!(name("sampler"), Some(Type::Sampler(SamplerDim::Any)));
        assert_eq!(name("samplerCUBE"), Some(Type::Sampler(SamplerDim::Cube)));
        for bad in ["float5", "float2x", "int2x5", "floaty", "Light"] {
            assert_eq!(name(bad), None, "{bad}");
        }
        assert_eq!(
            Type::from_hlsl_name("double3").unwrap().1,
            Precision::Lowered
        );
        assert_eq!(Type::from_hlsl_name("half").unwrap().1, Precision::Raised);
    }

    #[test]
    fn wgsl_spelling() {
        let none = |_: usize| String::new();
        let show = |t: Type| t.wgsl(&none).to_string();
        assert_eq!(show(Type::FLOAT), "f32");
        assert_eq!(show(Type::Vector(Scalar::Int, 3)), "vec3<i32>");
        assert_eq!(show(Type::matrix(2, 3)), "mat2x3<f32>");
        assert_eq!(show(Type::matrix(1, 3)), "array<vec3<f32>, 1>");
        let int3x2 = Type::matrix(3, 2).with_scalar(Scalar::Int);
        assert_eq!(show(int3x2), "array<vec2<i32>, 3>");
        assert_eq!(
            show(Type::Array(Box::new(Type::Vector(Scalar::Float, 2)), 4)),
            "array<vec2<f32>, 4>"
        );
    }
}
