//! The constant table that FXC puts into Direct3D 9 bytecode, as the D3DX headers
//! describe it (`D3DXSHADER_CONSTANTTABLE`).

use crate::case::{Dim, Scalar};
use crate::layout::Leaf;

/// Where each uniform and sampler is. Offsets count from register 0 of its set.
#[derive(Debug, Default)]
pub struct Constants {
    /// `c` registers of 16 bytes.
    pub floats: Vec<Leaf>,
    /// `i` registers of 16 bytes.
    pub ints: Vec<Leaf>,
    /// `b` registers, 4 bytes for each.
    pub bools: Vec<Leaf>,
    pub samplers: Vec<(String, u32, Dim)>,
}

const COMMENT: u32 = 0xfffe;
const END: u32 = 0xffff;

/// The table inside a token stream. Its offsets count from its first byte.
struct Table<'a>(&'a [u8]);

impl Table<'_> {
    fn word(&self, at: usize) -> Result<u32, String> {
        let bytes = self.0.get(at..at + 2).ok_or("a short constant table")?;
        Ok(u32::from(u16::from_le_bytes([bytes[0], bytes[1]])))
    }

    fn dword(&self, at: usize) -> Result<usize, String> {
        Ok((self.word(at)? | self.word(at + 2)? << 16) as usize)
    }

    fn text(&self, at: usize) -> Result<String, String> {
        let rest = self.0.get(at..).ok_or("a short constant table")?;
        let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
        Ok(String::from_utf8_lossy(&rest[..end]).into_owned())
    }

    /// Adds the leaves of the type at `ty` from register `register` on. Returns the
    /// number of registers.
    fn flatten(
        &self,
        ty: usize,
        path: &str,
        register: u32,
        bools: bool,
        leaves: &mut Vec<Leaf>,
    ) -> Result<u32, String> {
        let (class, scalar) = (self.word(ty)?, self.word(ty + 2)?);
        let (rows, columns) = (self.word(ty + 4)?, self.word(ty + 6)?);
        let (count, members) = (self.word(ty + 8)?.max(1), self.word(ty + 10)?);
        if class == 5 {
            let info = self.dword(ty + 12)?;
            let mut next = register;
            for i in 0..count {
                let path = if count == 1 {
                    path.to_string()
                } else {
                    format!("{path}[{i}]")
                };
                for m in 0..members as usize {
                    let name = self.text(self.dword(info + m * 8)?)?;
                    let ty = self.dword(info + m * 8 + 4)?;
                    next += self.flatten(ty, &format!("{path}.{name}"), next, bools, leaves)?;
                }
            }
            return Ok(next - register);
        }
        let column_major = class == 3;
        let vectors = if column_major { columns } else { rows };
        let (unit, per_vector) = if bools { (4, columns) } else { (16, 1) };
        let registers = vectors * per_vector;
        leaves.push(Leaf {
            path: path.to_string(),
            offset: register * unit,
            scalar: match scalar {
                1 => Scalar::Bool,
                2 => Scalar::I32,
                _ => Scalar::F32,
            },
            rows,
            columns,
            count,
            array_stride: registers * unit,
            vector_stride: per_vector * unit,
            column_major,
            used: true,
            end: u32::MAX,
        });
        Ok(registers * count)
    }
}

/// Finds and reads the constant table of a shader.
pub fn read(code: &[u8]) -> Result<Constants, String> {
    let token = |i: usize| -> Result<u32, String> {
        let bytes = code.get(i * 4..i * 4 + 4).ok_or("no constant table")?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    };
    let mut at = 1;
    let table = loop {
        let value = token(at)?;
        if value & 0xffff != COMMENT || value == END {
            // A shader without uniforms can have no table.
            return Ok(Constants::default());
        }
        let len = (value >> 16) as usize & 0x7fff;
        if token(at + 1)?.to_le_bytes() == *b"CTAB" {
            let bytes = code.get((at + 2) * 4..(at + 1 + len) * 4);
            break Table(bytes.ok_or("a short constant table")?);
        }
        at += 1 + len;
    };
    let mut result = Constants::default();
    let (count, info) = (table.dword(12)?, table.dword(16)?);
    for i in 0..count {
        let at = info + i * 20;
        let name = table.text(table.dword(at)?)?;
        // FXC puts a `$` before the name of a uniform parameter of the entry point.
        let path = name.trim_start_matches('$');
        let (set, register) = (table.word(at + 4)?, table.word(at + 6)?);
        let end = register + table.word(at + 8)?;
        let ty = table.dword(at + 12)?;
        let mut leaves = Vec::new();
        if set == 3 {
            let dim = match table.word(ty + 2)? {
                11 => Dim::D1,
                13 => Dim::D3,
                14 => Dim::Cube,
                _ => Dim::D2,
            };
            result.samplers.push((path.to_string(), register, dim));
            continue;
        }
        table.flatten(ty, path, register, set == 0, &mut leaves)?;
        // An integer uniform in a `c` register is a float there.
        for leaf in &mut leaves {
            leaf.scalar = match set {
                0 => Scalar::Bool,
                1 => Scalar::I32,
                _ => Scalar::F32,
            };
            leaf.end = end * if set == 0 { 4 } else { 16 };
        }
        match set {
            0 => result.bools.extend(leaves),
            1 => result.ints.extend(leaves),
            _ => result.floats.extend(leaves),
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::super::compile::fxc;
    use super::*;
    use crate::case::Uniform;
    use crate::layout;

    fn constants(source: &str) -> Constants {
        let code = fxc(source, "main", "ps_3_0", &[], 0).expect("the shader compiles");
        read(&code).expect("a constant table")
    }

    #[test]
    fn uniforms_have_registers_and_shapes() {
        let table = constants(
            "float4 a : register(c7); float2x3 m; row_major float2x3 r; int k;
             struct S { float3 d; float w; }; S s[2]; samplerCUBE cube : register(s3);
             float4 main(float3 p : TEXCOORD0) : COLOR0 {
                 return a + mul(m, p).xyxy + mul(r, p).xyxy + k + s[1].w + s[0].d.x
                     + texCUBE(cube, p);
             }",
        );
        let find = |path: &str| {
            let leaf = table.floats.iter().find(|l| l.path == path);
            leaf.unwrap_or_else(|| panic!("no {path} in {table:?}"))
        };
        assert_eq!(find("a").offset, 7 * 16);
        assert!(find("m").column_major && !find("r").column_major);
        assert_eq!((find("m").rows, find("m").columns), (2, 3));
        assert_eq!(find("k").scalar, Scalar::F32);
        assert_eq!(find("s[1].w").offset - find("s[0].w").offset, 32);
        assert_eq!(table.samplers, [("cube".to_string(), 3, Dim::Cube)]);
    }

    /// FXC gives `m` two registers, because the shader reads two columns, and `k` the
    /// next one.
    #[test]
    fn a_matrix_does_not_write_into_the_next_uniform() {
        let table = constants(
            "bool k; float3x3 m; float4 main() : COLOR0 { return float4(k, 1, 0, m._22); }",
        );
        let uniform = |name: &str, scalar, words| Uniform {
            name: name.to_string(),
            scalar,
            words,
        };
        let ones = vec![1.0_f32.to_bits(); 9];
        let uniforms = [
            uniform("k", Scalar::Bool, vec![0]),
            uniform("m", Scalar::F32, ones),
        ];
        let bytes = layout::write(64, &table.floats, &uniforms).expect("every value");
        let k = table.floats.iter().find(|l| l.path == "k").expect("`k`");
        assert_eq!(bytes[k.offset as usize..][..4], [0; 4]);
    }

    #[test]
    fn a_shader_without_uniforms_has_an_empty_table() {
        let table = constants("float4 main(float2 p : TEXCOORD0) : COLOR0 { return p.xyxy; }");
        assert!(table.floats.is_empty() && table.samplers.is_empty());
    }
}
